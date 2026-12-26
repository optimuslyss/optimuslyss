//! `agents` (EST-01, EST-02). M1 had only the invisible default agent (D1); M2
//! makes it "Assistente" once (`migrate_default`, plan §3.1) and adds agents.

use oly_domain::policy::ApprovalPolicy;
use oly_domain::{ModelRef, ReasoningEffort};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{from_json, from_text, to_text};

pub const DEFAULT_ID: &str = "agt_default";
/// `instance_meta` key set when the default agent was migrated to M2.
const MIGRATED_KEY: &str = "agent_default_migrated";

#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub description: Option<String>,
    /// `AgentIcon` as JSON, as the core saved it; `None` on an M1 row.
    pub icon_json: Option<String>,
    /// Canonical `…/agents/<folder>/work`; `AGENTS.md` is `workdir/../AGENTS.md`.
    pub workdir: String,
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
    pub memory_budget_tokens: u32,
    pub exec_enabled: bool,
    /// `agents.approval_policy`; the M1 `'{}'` reads as "ask for everything".
    pub confirm: ApprovalPolicy,
    pub archived_at: Option<String>,
    /// Hash of the confirmed `AGENTS.md` (the text: [`confirmed_instructions`]).
    pub instructions_sha256: Option<String>,
    pub pending_approvals: u32,
    pub created_at: String,
    pub updated_at: String,
    /// Answers for a project's sessions with no bot; never listed.
    pub direct: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewAgent {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub description: Option<String>,
    pub icon_json: String,
    pub workdir: String,
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
}

/// The Profile tab (`agent.update`).
#[derive(Debug, Clone, PartialEq)]
pub struct AgentProfile {
    pub name: String,
    pub role: Option<String>,
    pub description: Option<String>,
    pub icon_json: String,
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
    pub memory_budget_tokens: u32,
}

/// What the M2 migration of the default agent sets (C-1).
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultAgent {
    pub name: String,
    pub role: Option<String>,
    pub icon_json: String,
    pub workdir: String,
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveRefused {
    NotFound,
    /// `agent_last_active`: at least one agent stays active.
    LastActive,
}

const COLUMNS: &str =
    "SELECT a.id, a.name, a.role, a.description, a.icon, a.workdir, a.provider_id, a.model_id,
        a.reasoning, a.memory_budget_tokens, a.exec_enabled, a.approval_policy, a.archived_at,
        a.instructions_sha256,
        (SELECT count(*) FROM approvals p WHERE p.status = 'pending' AND p.agent_id = a.id),
        a.created_at, a.updated_at, a.kind = 'direct'
 FROM agents a";

fn row(r: &Row) -> rusqlite::Result<AgentRow> {
    let provider: Option<String> = r.get(6)?;
    let model: Option<String> = r.get(7)?;
    Ok(AgentRow {
        id: r.get(0)?,
        name: r.get(1)?,
        role: r.get(2)?,
        description: r.get(3)?,
        icon_json: r.get(4)?,
        workdir: r.get(5)?,
        model: provider.zip(model).map(|(provider_id, model_id)| ModelRef {
            provider_id,
            model_id,
        }),
        reasoning: r
            .get::<_, Option<String>>(8)?
            .map(|s| from_text(8, s))
            .transpose()?,
        memory_budget_tokens: r.get(9)?,
        exec_enabled: r.get(10)?,
        confirm: from_json(11, &r.get::<_, String>(11)?)?,
        archived_at: r.get(12)?,
        instructions_sha256: r.get(13)?,
        pending_approvals: r.get(14)?,
        created_at: r.get(15)?,
        updated_at: r.get(16)?,
        direct: r.get(17)?,
    })
}

/// Creates the default agent once; returns its id.
pub fn ensure_default(conn: &Connection, workdir: &str) -> rusqlite::Result<String> {
    conn.execute(
        concat!(
            "INSERT OR IGNORE INTO agents (id, name, workdir, created_at, updated_at)
             VALUES (?1, 'Optimuslyss', ?2, ",
            now!(),
            ", ",
            now!(),
            ")"
        ),
        [DEFAULT_ID, workdir],
    )?;
    Ok(DEFAULT_ID.to_owned())
}

/// Oldest first.
pub fn list(conn: &Connection, include_archived: bool) -> rusqlite::Result<Vec<AgentRow>> {
    conn.prepare_cached(
        &[
            COLUMNS,
            " WHERE a.kind = 'bot' AND (?1 OR a.archived_at IS NULL) ORDER BY a.created_at, a.id",
        ]
        .concat(),
    )?
    .query_map([include_archived], row)?
    .collect()
}

pub fn get(conn: &Connection, id: &str) -> rusqlite::Result<Option<AgentRow>> {
    conn.prepare_cached(&[COLUMNS, " WHERE a.id = ?1"].concat())?
        .query_row([id], row)
        .optional()
}

fn must_get(conn: &Connection, id: &str) -> rusqlite::Result<AgentRow> {
    get(conn, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// A new agent and its default grant: read and write on `workdir` (SRS §11.3).
/// Exec off, every confirmation on, no MCP, no instructions.
pub fn create(conn: &Connection, a: &NewAgent) -> rusqlite::Result<AgentRow> {
    conn.execute(
        concat!(
            "INSERT INTO agents (id, name, role, description, icon, workdir, provider_id, model_id,
                                 reasoning, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ",
            now!(),
            ", ",
            now!(),
            ")"
        ),
        params![
            a.id,
            a.name,
            a.role,
            a.description,
            a.icon_json,
            a.workdir,
            a.model.as_ref().map(|m| &m.provider_id),
            a.model.as_ref().map(|m| &m.model_id),
            a.reasoning.as_ref().map(to_text),
        ],
    )?;
    default_grant(conn, &a.id, &a.workdir)?;
    must_get(conn, &a.id)
}

/// The whole profile. `None` if the id does not exist.
pub fn update(conn: &Connection, id: &str, p: &AgentProfile) -> rusqlite::Result<Option<AgentRow>> {
    let n = conn.execute(
        concat!(
            "UPDATE agents SET name = ?2, role = ?3, description = ?4, icon = ?5, provider_id = ?6,
                 model_id = ?7, reasoning = ?8, memory_budget_tokens = ?9, updated_at = ",
            now!(),
            " WHERE id = ?1"
        ),
        params![
            id,
            p.name,
            p.role,
            p.description,
            p.icon_json,
            p.model.as_ref().map(|m| &m.provider_id),
            p.model.as_ref().map(|m| &m.model_id),
            p.reasoning.as_ref().map(to_text),
            p.memory_budget_tokens,
        ],
    )?;
    if n == 0 {
        return Ok(None);
    }
    get(conn, id)
}

/// The default model alone.
pub fn set_model(conn: &Connection, id: &str, m: &ModelRef) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE agents SET provider_id = ?2, model_id = ?3 WHERE id = ?1",
        [id, &m.provider_id, &m.model_id],
    )
    .map(|_| ())
}

/// Archives or unarchives; archiving the last active agent is refused.
pub fn set_archived(
    conn: &Connection,
    id: &str,
    archived: bool,
) -> rusqlite::Result<Result<AgentRow, ArchiveRefused>> {
    let Some(a) = get(conn, id)? else {
        return Ok(Err(ArchiveRefused::NotFound));
    };
    if archived && a.archived_at.is_none() {
        let others: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM agents WHERE archived_at IS NULL AND id <> ?1 AND kind = 'bot')",
            [id],
            |r| r.get(0),
        )?;
        if !others {
            return Ok(Err(ArchiveRefused::LastActive));
        }
    }
    conn.execute(
        concat!(
            "UPDATE agents SET archived_at = CASE WHEN ?2 THEN COALESCE(archived_at, ",
            now!(),
            ") END, updated_at = ",
            now!(),
            " WHERE id = ?1"
        ),
        params![id, archived],
    )?;
    must_get(conn, id).map(Ok)
}

/// `false` if the id does not exist.
pub fn set_icon(conn: &Connection, id: &str, icon_json: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        concat!(
            "UPDATE agents SET icon = ?2, updated_at = ",
            now!(),
            " WHERE id = ?1"
        ),
        [id, icon_json],
    )? == 1)
}

/// The `AGENTS.md` text the agent uses and its SHA-256 (A-04); `None` until
/// the user confirms one.
pub fn confirmed_instructions(
    conn: &Connection,
    id: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row(
        "SELECT instructions, instructions_sha256 FROM agents
         WHERE id = ?1 AND instructions IS NOT NULL AND instructions_sha256 IS NOT NULL",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

/// At most 64 KiB (checked by the database too). `false` if the id does not exist.
pub fn confirm_instructions(
    conn: &Connection,
    id: &str,
    text: &str,
    sha256: &str,
) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        concat!(
            "UPDATE agents SET instructions = ?2, instructions_sha256 = ?3, updated_at = ",
            now!(),
            " WHERE id = ?1"
        ),
        [id, text, sha256],
    )? == 1)
}

/// Turns the M1 default agent into the M2 "Assistente" with its default grant,
/// once (marked in `instance_meta`). `false` if it was already done.
pub fn migrate_default(conn: &Connection, d: &DefaultAgent) -> rusqlite::Result<bool> {
    if super::instance::meta_get(conn, MIGRATED_KEY)?.is_some() {
        return Ok(false);
    }
    ensure_default(conn, &d.workdir)?;
    conn.execute(
        concat!(
            "UPDATE agents SET name = ?2, role = ?3, icon = ?4, workdir = ?5, provider_id = ?6,
                 model_id = ?7, reasoning = ?8, updated_at = ",
            now!(),
            " WHERE id = ?1"
        ),
        params![
            DEFAULT_ID,
            d.name,
            d.role,
            d.icon_json,
            d.workdir,
            d.model.as_ref().map(|m| &m.provider_id),
            d.model.as_ref().map(|m| &m.model_id),
            d.reasoning.as_ref().map(to_text),
        ],
    )?;
    default_grant(conn, DEFAULT_ID, &d.workdir)?;
    conn.execute(
        concat!(
            "INSERT INTO instance_meta (key, value) VALUES (?1, ",
            now!(),
            ")"
        ),
        [MIGRATED_KEY],
    )?;
    Ok(true)
}

/// The work folder grant, read and write; replaces a default grant on another folder.
fn default_grant(conn: &Connection, agent_id: &str, workdir: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM grants WHERE agent_id = ?1 AND origin = 'default' AND target <> ?2",
        [agent_id, workdir],
    )?;
    conn.execute(
        concat!(
            "INSERT INTO grants (id, agent_id, scope, target, can_read, can_write, can_exec, origin, created_at)
             VALUES ('grt_' || lower(hex(randomblob(16))), ?1, 'path', ?2, 1, 1, 0, 'default', ",
            now!(),
            ")
             ON CONFLICT (agent_id, scope, target) DO UPDATE SET can_read = 1, can_write = 1, origin = 'default'"
        ),
        [agent_id, workdir],
    )?;
    Ok(())
}
