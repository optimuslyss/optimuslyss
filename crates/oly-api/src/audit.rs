//! Local audit log (RNF-SEG-05, A-21; M2 plan §7) and instance settings of M2.

use oly_domain::ModelRef;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ApiError, CallContext, Empty};

#[cfg(test)]
pub(crate) const PENDING: &[&str] = &["audit.query", "audit.verify", "audit.export"];

/// SRS §5 `audit_log.decision`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum AuditDecision {
    Allow,
    /// Refused by a rule.
    Deny,
    /// Approved by the owner in the native dialog.
    Approved,
    /// Refused by the owner, or the approval expired.
    DeniedByUser,
    Error,
}

/// Filter groups of the audit screen (design 5.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum AuditKind {
    File,
    Command,
    Mcp,
    Memory,
    Permissions,
    Agent,
    Approval,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AuditEntry {
    pub seq: u32,
    pub at: String,
    /// `agent:<id>`, `owner` or `app`.
    pub actor: String,
    pub agent_id: Option<String>,
    /// Stable dotted name: `fs.read`, `fs.write`, `fs.delete`, `exec`, `mcp.call`,
    /// `mcp.start`, `memory.save`, `memory.delete`, `grants.widen`, `grants.narrow`,
    /// `agent.archive`, `approval.request`, `approval.decide`... The interface
    /// shows unknown ones as the raw name.
    pub action: String,
    pub kind: AuditKind,
    /// Path, command line, `mcp:<server>/<tool>` or memory id; never file
    /// content, memory body or tool output (A-21).
    pub resource: String,
    pub decision: AuditDecision,
    /// Stable code: `outside_grants`, `forbidden_path`, `taint`, `protected_path`...
    pub reason: Option<String>,
    pub task_id: Option<String>,
    pub thread_id: Option<String>,
    /// Redacted JSON: sizes, hashes, exit code, isolation level, duration.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct AuditFilter {
    pub agent_id: Option<String>,
    /// UTC ISO-8601, inclusive.
    pub from: Option<String>,
    /// UTC ISO-8601, exclusive.
    pub to: Option<String>,
    /// Empty: every decision.
    pub decisions: Vec<AuditDecision>,
    pub kind: Option<AuditKind>,
    /// Substring of the resource, at least 3 characters.
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AuditQueryParams {
    pub filter: AuditFilter,
    /// Opaque; newest first.
    pub cursor: Option<String>,
    /// Default 100, max 200.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AuditPage {
    pub entries: Vec<AuditEntry>,
    pub next_cursor: Option<String>,
    pub retention_days: u32,
}

/// The chain is an HMAC-SHA-256 keyed from the master key (A-21): rewriting a
/// row and recomputing plain hashes is caught.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AuditIntegrity {
    pub ok: bool,
    pub checked: u32,
    /// First record whose MAC does not match; the ones after it are not trustworthy.
    pub first_bad_seq: Option<u32>,
    /// Records before this one were removed by the retention (checkpoint record).
    pub pruned_before: Option<u32>,
}

/// JSON Lines with the filter, written where the user picks in the native save
/// dialog (cancel: `confirmation_cancelled`). Redacted like the screen.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AuditExportParams {
    pub filter: AuditFilter,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AuditExported {
    pub count: u32,
}

/// Instance settings that the core needs (C-25, C-26). Display preferences
/// stay in the interface (M1 D15).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Settings {
    /// Summarises long conversations; API or local providers only (SRS §8.1).
    /// `None`: no compaction, a full window ends the turn with a notice.
    pub utility_model: Option<ModelRef>,
    /// 30 to 365 days; default 180 (SRS §5).
    pub audit_retention_days: u32,
    /// Agents running at once on one subscription, 1 to 8; default 2 (HUB-06).
    pub cli_slots: u32,
}

/// `audit.query`.
pub async fn audit_query(ctx: &CallContext, p: AuditQueryParams) -> Result<AuditPage, ApiError> {
    let (page, retention_days) = ctx
        .core
        .audit_query(store_filter(p.filter), p.cursor, p.limit)
        .await?;
    Ok(AuditPage {
        entries: page.items.into_iter().filter_map(entry).collect(),
        next_cursor: page.next_cursor,
        retention_days,
    })
}

/// `audit.verify`: reads the whole chain; on demand, not on every open.
pub async fn audit_verify(ctx: &CallContext, _p: Empty) -> Result<AuditIntegrity, ApiError> {
    let i = ctx.core.audit_verify().await?;
    Ok(AuditIntegrity {
        ok: i.ok,
        checked: i.checked,
        first_bad_seq: i.first_bad_seq,
        pruned_before: i.pruned_before,
    })
}

/// `audit.export`.
pub async fn audit_export(
    ctx: &CallContext,
    p: AuditExportParams,
) -> Result<AuditExported, ApiError> {
    let count = ctx.core.audit_export(store_filter(p.filter)).await?;
    Ok(AuditExported { count })
}

fn name<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn store_filter(f: AuditFilter) -> oly_core::audit::AuditFilter {
    oly_core::audit::AuditFilter {
        agent_id: f.agent_id,
        from: f.from,
        to: f.to,
        decisions: f.decisions.iter().map(name).collect(),
        kind: f.kind.as_ref().map(name),
        text: f.text,
    }
}

/// `None` for records the screen does not list (retention checkpoints).
fn entry(r: oly_core::audit::AuditRow) -> Option<AuditEntry> {
    let kind: AuditKind = serde_json::from_value(serde_json::Value::String(r.kind)).ok()?;
    let decision = serde_json::from_value(serde_json::Value::String(r.decision))
        .unwrap_or(AuditDecision::Error);
    Some(AuditEntry {
        seq: r.seq,
        at: r.at,
        actor: r.actor,
        agent_id: r.agent_id,
        action: r.action,
        kind,
        resource: r.resource,
        decision,
        reason: r.reason,
        task_id: r.task_id,
        thread_id: r.thread_id,
        detail: r.detail,
    })
}

/// `settings.get`.
pub async fn settings_get(ctx: &CallContext, _p: Empty) -> Result<Settings, ApiError> {
    let s = ctx.core.settings_get().await?;
    Ok(Settings {
        utility_model: s.utility_model,
        audit_retention_days: s.audit_retention_days,
        cli_slots: s.cli_slots,
    })
}

/// `settings.update`: the whole object. `invalid_params` for a CLI provider or
/// a retention out of range.
pub async fn settings_update(ctx: &CallContext, p: Settings) -> Result<Settings, ApiError> {
    let s = ctx
        .core
        .settings_update(oly_core::app::AppSettings {
            utility_model: p.utility_model,
            audit_retention_days: p.audit_retention_days,
            cli_slots: p.cli_slots,
        })
        .await?;
    Ok(Settings {
        utility_model: s.utility_model,
        audit_retention_days: s.audit_retention_days,
        cli_slots: s.cli_slots,
    })
}
