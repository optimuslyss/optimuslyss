//! The owner's side of an agent's memories (EST-03, plan §3.3, A-02, A-20):
//! list, create, edit, delete and search. The agent's own tools go through
//! `tool_host`. Deleting is for good: the FTS index and the WAL included.

use oly_domain::ApiError;
use oly_domain::events::{ChangeKind, EventData, MemoryChange};
use oly_store::repo::Page;
use oly_store::repo::memory::{self, MemoryEdit, MemoryRefused, NewMemory};
pub use oly_store::repo::memory::{Author, Hit, MemoryRow, MemoryStats, Tier};

use crate::{Core, new_id, now_iso, store_err};

pub(crate) fn refused(r: MemoryRefused) -> ApiError {
    ApiError::new(match r {
        MemoryRefused::NotFound => "memory_not_found",
        MemoryRefused::Locked => "memory_locked",
        MemoryRefused::TooLong => "memory_too_long",
        MemoryRefused::InvalidText => "memory_invalid_text",
        MemoryRefused::Limit => "memory_limit",
    })
}

/// The owner's record of a memory written: its size, never its text (A-21).
fn saved(agent_id: &str, action: &str, m: &MemoryRow) -> oly_store::repo::audit::NewAuditRow {
    let detail = serde_json::json!({"bytes": m.body.len(), "locked": m.user_locked});
    crate::audit::owner(Some(agent_id), action, "memory", &m.id, Some(detail))
}

impl Core {
    pub(crate) fn memory_changed(&self, agent_id: &str, memory_id: &str, change: ChangeKind) {
        self.hub.publish(
            "memory.changed",
            now_iso(),
            EventData::MemoryChanged(MemoryChange {
                agent_id: agent_id.to_owned(),
                memory_id: memory_id.to_owned(),
                change,
            }),
        );
    }

    /// The agent a memory belongs to; `memory_not_found` otherwise.
    async fn memory_owner(&self, memory_id: &str) -> Result<String, ApiError> {
        let id = memory_id.to_owned();
        self.store
            .read(move |c| memory::agent_of(c, &id))
            .await
            .map_err(store_err)?
            .ok_or_else(|| refused(MemoryRefused::NotFound))
    }

    pub async fn memory_list(
        &self,
        agent_id: &str,
        tier: Tier,
        cursor: Option<String>,
        limit: Option<u32>,
    ) -> Result<(Page<MemoryRow>, MemoryStats), ApiError> {
        self.agent_row(agent_id).await?;
        let id = agent_id.to_owned();
        self.store
            .read(move |c| {
                let page = memory::list(c, &id, tier, cursor.as_deref(), limit.unwrap_or(50))?;
                Ok((page, memory::stats(c, &id)?))
            })
            .await
            .map_err(store_err)
    }

    /// Written by the user: trusted, never tainted.
    pub async fn memory_create(
        &self,
        agent_id: &str,
        body: &str,
        tier: Tier,
    ) -> Result<MemoryRow, ApiError> {
        self.agent_row(agent_id).await?;
        let new = NewMemory {
            id: new_id("mem"),
            body: body.to_owned(),
            tier,
            author: Author::User,
            user_locked: false,
            tainted: false,
            source_task_id: None,
        };
        let log = self.audit_log()?;
        let id = agent_id.to_owned();
        let row = self
            .store
            .write(move |tx| {
                let r = memory::insert(tx, &id, &new)?;
                if let Ok(m) = &r {
                    log.append(tx, &saved(&id, "memory.save", m))?;
                }
                Ok(r)
            })
            .await
            .map_err(store_err)?
            .map_err(refused)?;
        self.memory_changed(agent_id, &row.id, ChangeKind::Added);
        Ok(row)
    }

    pub async fn memory_update(
        &self,
        memory_id: &str,
        body: &str,
        tier: Tier,
        user_locked: bool,
    ) -> Result<MemoryRow, ApiError> {
        let agent_id = self.memory_owner(memory_id).await?;
        let edit = MemoryEdit {
            body: body.to_owned(),
            tier,
            user_locked,
            by: Author::User,
            tainted: false,
        };
        let log = self.audit_log()?;
        let (a, m) = (agent_id.clone(), memory_id.to_owned());
        let row = self
            .store
            .write(move |tx| {
                let r = memory::update(tx, &a, &m, &edit)?;
                if let Ok(m) = &r {
                    log.append(tx, &saved(&a, "memory.fix", m))?;
                }
                Ok(r)
            })
            .await
            .map_err(store_err)?
            .map_err(refused)?;
        self.memory_changed(&agent_id, memory_id, ChangeKind::Changed);
        Ok(row)
    }

    /// Deletes for good and audits it; then the WAL is truncated so the text
    /// leaves the disk too (A-20).
    pub async fn memory_delete(&self, memory_id: &str) -> Result<(), ApiError> {
        let agent_id = self.memory_owner(memory_id).await?;
        let log = self.audit_log()?;
        let (a, m) = (agent_id.clone(), memory_id.to_owned());
        self.store
            .write(move |tx| {
                let r = memory::delete(tx, &a, &m, Author::User)?;
                if r.is_ok() {
                    let row = crate::audit::owner(Some(&a), "memory.delete", "memory", &m, None);
                    log.append(tx, &row)?;
                }
                Ok(r)
            })
            .await
            .map_err(store_err)?
            .map_err(refused)?;
        let _ = self.store.checkpoint().await;
        self.memory_changed(&agent_id, memory_id, ChangeKind::Removed);
        Ok(())
    }

    /// The agent's search: plain terms, never FTS5 syntax (A-19).
    pub async fn memory_search(
        &self,
        agent_id: &str,
        query: &str,
        cursor: Option<String>,
        limit: Option<u32>,
    ) -> Result<Page<Hit>, ApiError> {
        if query.trim().chars().count() < 2 {
            return Err(ApiError::new("invalid_params").with_param("field", "query"));
        }
        self.agent_row(agent_id).await?;
        let (id, q) = (agent_id.to_owned(), query.to_owned());
        let limit = limit.unwrap_or(50).min(200);
        self.store
            .read(move |c| memory::search(c, &id, &q, cursor.as_deref(), limit))
            .await
            .map_err(store_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::TestCore;

    #[tokio::test]
    async fn owner_memories_round_trip() {
        let t = TestCore::start().await;
        let c = &t.core;
        c.hello(Some("pt-BR")).await;
        let a = oly_store::repo::agents::DEFAULT_ID;
        let m = c
            .memory_create(a, "Prefere respostas curtas, sem rodeios.", Tier::Core)
            .await
            .unwrap();
        assert_eq!((m.author, m.tainted), (Author::User, false));
        assert_eq!(
            c.memory_create(a, "x\u{202E}y", Tier::Recall)
                .await
                .unwrap_err()
                .code,
            "memory_invalid_text"
        );
        let (page, stats) = c.memory_list(a, Tier::Core, None, None).await.unwrap();
        assert_eq!(page.items.len(), 1);
        assert!(stats.core_tokens > 0);
        let m = c
            .memory_update(&m.id, "Prefere respostas curtas.", Tier::Core, true)
            .await
            .unwrap();
        assert!(m.user_locked);
        let (log, _) = c.audit_query(Default::default(), None, None).await.unwrap();
        for action in ["memory.save", "memory.fix"] {
            let r = log.items.iter().find(|r| r.action == action);
            let r = r.unwrap_or_else(|| panic!("{action} is audited"));
            assert_eq!((r.actor.as_str(), &r.resource), ("owner", &m.id));
            assert!(!r.detail.as_deref().unwrap_or("").contains("Prefere"));
        }
        let hits = c.memory_search(a, "curtas", None, None).await.unwrap();
        assert_eq!(hits.items.len(), 1);
        assert!(!hits.items[0].1.is_empty(), "matched ranges");
        assert!(c.memory_search(a, "c", None, None).await.is_err());
        c.memory_delete(&m.id).await.unwrap();
        assert_eq!(
            c.memory_delete(&m.id).await.unwrap_err().code,
            "memory_not_found"
        );
        let (log, _) = c.audit_query(Default::default(), None, None).await.unwrap();
        assert!(
            log.items
                .iter()
                .any(|r| r.action == "memory.delete" && r.resource == m.id)
        );
        assert!(
            c.memory_search(a, "curtas", None, None)
                .await
                .unwrap()
                .items
                .is_empty()
        );
    }
}
