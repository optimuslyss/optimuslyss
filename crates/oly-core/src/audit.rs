//! Audit log in the core (A-21, plan §7): the HMAC key from the master key, the
//! owner's records, `audit.query/verify/export`, the daily retention and the
//! head kept in the OS vault. Tool calls append in their own transaction
//! (`tool_host`): if the record fails, the action does not run.

use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use oly_domain::ApiError;
use oly_secrets::Redactor;
use oly_store::repo::Page;
use oly_store::repo::audit::{self, NewAuditRow};
pub use oly_store::repo::audit::{AuditFilter, AuditRow, Integrity};
use rusqlite::Connection;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::{Core, iso, store_err};

/// First retention run after start, then every day.
const PRUNE_FIRST: Duration = Duration::from_secs(60);
const PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const EXPORT_PAGE: u32 = 200;

fn invalid(field: &str) -> ApiError {
    ApiError::new("invalid_params").with_param("field", field)
}

/// A record of something the owner did (grants, archive, instructions...).
pub(crate) fn owner(
    agent_id: Option<&str>,
    action: &str,
    kind: &str,
    resource: &str,
    detail: Option<serde_json::Value>,
) -> NewAuditRow {
    NewAuditRow {
        actor: "owner".into(),
        agent_id: agent_id.map(str::to_owned),
        action: action.into(),
        kind: kind.into(),
        resource: resource.into(),
        decision: "allow".into(),
        detail,
        ..NewAuditRow::default()
    }
}

/// The only way the core writes a record: the chain's key comes with the
/// redactor, so nothing reaches the log in clear (A-21).
#[derive(Clone)]
pub(crate) struct AuditLog {
    key: Zeroizing<[u8; 32]>,
    redactor: Redactor,
}

impl AuditLog {
    pub(crate) fn append(&self, conn: &Connection, row: &NewAuditRow) -> rusqlite::Result<()> {
        let mut row = row.clone();
        row.resource = self.redactor.redact(&row.resource);
        row.reason = row.reason.map(|r| self.redactor.redact(&r));
        if let Some(d) = &mut row.detail {
            redact_value(&self.redactor, d);
        }
        audit::append(conn, &self.key, &row).map(|_| ())
    }
}

/// Every text inside `v`; the keys are ours.
fn redact_value(redactor: &Redactor, v: &mut Value) {
    match v {
        Value::String(s) => *s = redactor.redact(s),
        Value::Array(a) => a.iter_mut().for_each(|v| redact_value(redactor, v)),
        Value::Object(o) => o.values_mut().for_each(|v| redact_value(redactor, v)),
        _ => {}
    }
}

impl Core {
    /// With the vault locked there is no audit, so no action (`vault_locked`, plan §7).
    pub(crate) fn audit_log(&self) -> Result<AuditLog, ApiError> {
        Ok(AuditLog {
            key: self.audit_key()?,
            redactor: self.redactor.clone(),
        })
    }

    fn audit_key(&self) -> Result<Zeroizing<[u8; 32]>, ApiError> {
        let keys = self.vault.keys()?;
        Ok(oly_secrets::audit_key(&keys.master))
    }

    /// Newest first, with the retention in days.
    pub async fn audit_query(
        &self,
        filter: AuditFilter,
        cursor: Option<String>,
        limit: Option<u32>,
    ) -> Result<(Page<AuditRow>, u32), ApiError> {
        if filter
            .text
            .as_deref()
            .is_some_and(|t| t.chars().count() < 3)
        {
            return Err(invalid("text"));
        }
        let limit = limit.unwrap_or(100).min(200);
        let page = self
            .store
            .read(move |c| audit::query(c, &filter, cursor.as_deref(), limit))
            .await
            .map_err(store_err)?;
        let retention = self.settings_get().await?.audit_retention_days;
        Ok((page, retention))
    }

    /// Walks the chain against the head kept in the OS vault; a good chain
    /// moves that head forward.
    pub async fn audit_verify(&self) -> Result<Integrity, ApiError> {
        let key = self.audit_key()?;
        let anchor = self.vault.audit_anchor().await;
        let integrity = self
            .store
            .read(move |c| audit::verify(c, &key, anchor.as_ref().map(|(s, h)| (*s, h.as_str()))))
            .await
            .map_err(store_err)?;
        if integrity.ok
            && let (Some(seq), Some(hash)) = (integrity.head_seq, &integrity.head_hash)
        {
            self.vault.set_audit_anchor(seq, hash).await;
        }
        Ok(integrity)
    }

    /// JSON Lines of the filter, where the user picks in the native save dialog.
    pub async fn audit_export(&self, filter: AuditFilter) -> Result<u32, ApiError> {
        let Some(path) = self
            .host
            .pick_save_file("optimuslyss-auditoria.jsonl".into())
            .await?
        else {
            return Err(ApiError::new("confirmation_cancelled"));
        };
        let mut out = String::new();
        let mut count = 0u32;
        let mut cursor = None;
        loop {
            let (page, _) = self
                .audit_query(filter.clone(), cursor, Some(EXPORT_PAGE))
                .await?;
            for r in &page.items {
                let line = json!({
                    "seq": r.seq, "at": r.at, "actor": r.actor, "agent_id": r.agent_id,
                    "action": r.action, "kind": r.kind, "resource": r.resource,
                    "decision": r.decision, "reason": r.reason, "task_id": r.task_id,
                    "thread_id": r.thread_id, "detail": r.detail,
                });
                out.push_str(&self.redactor.redact(&line.to_string()));
                out.push('\n');
                count += 1;
            }
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        crate::agents::write_atomic(&path, out.as_bytes()).map_err(|e| {
            tracing::warn!(error = %e, "audit export not written");
            ApiError::new("export_failed")
        })?;
        Ok(count)
    }

    /// Removes records older than the retention (a checkpoint record keeps the
    /// chain verifiable) and refreshes the vault head. Skipped while locked.
    pub(crate) async fn audit_prune(&self) -> Result<u32, ApiError> {
        let key = self.audit_key()?;
        let days = self.settings_get().await?.audit_retention_days;
        let older_than = iso(SystemTime::now() - Duration::from_secs(u64::from(days) * 86_400));
        let removed = self
            .store
            .write(move |tx| audit::prune(tx, &key, &older_than))
            .await
            .map_err(store_err)?;
        if removed > 0 {
            let _ = self.store.checkpoint().await;
            self.audit_verify().await?;
        }
        Ok(removed)
    }
}

/// Runs the retention once a day while the core lives.
pub(crate) fn spawn_prune(core: &Arc<Core>) {
    let weak: Weak<Core> = Arc::downgrade(core);
    tokio::spawn(async move {
        tokio::time::sleep(PRUNE_FIRST).await;
        loop {
            let Some(core) = weak.upgrade() else { return };
            match core.audit_prune().await {
                Ok(n) if n > 0 => tracing::info!(removed = n, "audit retention"),
                Ok(_) => {}
                Err(e) => tracing::debug!(code = %e.code, "audit retention skipped"),
            }
            drop(core);
            tokio::time::sleep(PRUNE_EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::TestCore;

    async fn append(c: &Core, rows: Vec<NewAuditRow>) {
        let key = c.audit_key().expect("unlocked");
        c.store
            .write(move |tx| {
                for r in &rows {
                    audit::append(tx, &key, r)?;
                }
                Ok(())
            })
            .await
            .expect("append");
    }

    fn row(i: u32) -> NewAuditRow {
        owner(
            Some("agt_x"),
            "fs.read",
            "file",
            &format!("/tmp/file-{i}"),
            None,
        )
    }

    #[tokio::test]
    async fn append_query_and_verify_with_the_vault_anchor() {
        let t = TestCore::start().await;
        let c = &t.core;
        append(c, (0..5).map(row).collect()).await;
        let (page, retention) = c
            .audit_query(AuditFilter::default(), None, Some(2))
            .await
            .unwrap();
        assert_eq!(retention, 180);
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].resource, "/tmp/file-4");
        let next = c.audit_query(AuditFilter::default(), page.next_cursor, Some(10));
        assert_eq!(next.await.unwrap().0.items.len(), 3);
        let short = AuditFilter {
            text: Some("fi".into()),
            ..AuditFilter::default()
        };
        assert!(c.audit_query(short, None, None).await.is_err());

        let first = c.audit_verify().await.unwrap();
        assert!(first.ok && first.checked >= 5);
        assert!(
            c.vault.audit_anchor().await.is_some(),
            "head saved in the OS vault"
        );

        // Dropping the newest rows and the database head is caught by the vault anchor.
        c.store
            .write(|tx| {
                tx.execute(
                    "DELETE FROM audit_log WHERE seq = (SELECT max(seq) FROM audit_log)",
                    [],
                )?;
                tx.execute("DELETE FROM instance_meta WHERE key = 'audit_head'", [])?;
                Ok(())
            })
            .await
            .unwrap();
        assert!(!c.audit_verify().await.unwrap().ok);
    }

    #[tokio::test]
    async fn export_goes_where_the_user_picks() {
        let t = TestCore::start().await;
        let c = &t.core;
        append(c, (0..3).map(row).collect()).await;
        // The fake host has no save dialog.
        assert_eq!(
            c.audit_export(AuditFilter::default())
                .await
                .unwrap_err()
                .code,
            "dialog_unavailable"
        );
    }
}
