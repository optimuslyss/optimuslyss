//! `grants`, `approval_rules` and the permission columns of `agents` (EST-04,
//! plan §4.2). Only the owner's commands call these: no agent tool changes
//! them (A-01).

use oly_domain::policy::{ApprovalAction, ApprovalPolicy};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{from_json, from_text, to_json, to_text};

#[derive(Debug, Clone, PartialEq)]
pub struct FolderRow {
    /// Canonical absolute path.
    pub path: String,
    pub read: bool,
    pub write: bool,
    /// `default`, `project` or `user`.
    pub origin: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuleRow {
    pub id: String,
    pub action: ApprovalAction,
    pub scope: String,
    pub created_at: String,
}

/// The Permissions tab as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct GrantsRow {
    /// The default grant first, then by path.
    pub folders: Vec<FolderRow>,
    pub exec_enabled: bool,
    /// "Rodar sem perguntar" `argv` prefixes.
    pub exec_allow: Vec<String>,
    pub confirm: ApprovalPolicy,
    pub rules: Vec<RuleRow>,
}

/// `None` if the agent does not exist.
pub fn get(conn: &Connection, agent_id: &str) -> rusqlite::Result<Option<GrantsRow>> {
    let Some((exec_enabled, confirm)) = conn
        .query_row(
            "SELECT exec_enabled, approval_policy FROM agents WHERE id = ?1",
            [agent_id],
            |r| Ok((r.get(0)?, from_json(1, &r.get::<_, String>(1)?)?)),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let folders = conn
        .prepare_cached(
            "SELECT target, can_read, can_write, origin FROM grants
             WHERE agent_id = ?1 AND scope = 'path'
             ORDER BY origin <> 'default', target",
        )?
        .query_map([agent_id], |r| {
            Ok(FolderRow {
                path: r.get(0)?,
                read: r.get(1)?,
                write: r.get(2)?,
                origin: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let exec_allow = conn
        .prepare_cached(
            "SELECT target FROM grants WHERE agent_id = ?1 AND scope = 'command' ORDER BY target",
        )?
        .query_map([agent_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let rules = conn
        .prepare_cached(
            "SELECT id, action, scope, created_at FROM approval_rules
             WHERE agent_id = ?1 ORDER BY created_at, id",
        )?
        .query_map([agent_id], rule)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(GrantsRow {
        folders,
        exec_enabled,
        exec_allow,
        confirm,
        rules,
    }))
}

fn rule(r: &Row) -> rusqlite::Result<RuleRow> {
    Ok(RuleRow {
        id: r.get(0)?,
        action: from_text(1, r.get(1)?)?,
        scope: r.get(2)?,
        created_at: r.get(3)?,
    })
}

/// "Pode rodar comandos" alone. `false` if the agent does not exist.
pub fn set_exec(conn: &Connection, agent_id: &str, on: bool) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE agents SET exec_enabled = ?2 WHERE id = ?1",
        params![agent_id, on],
    )? == 1)
}

/// Replaces the tab: every folder and command grant except the default one,
/// `exec_enabled`, `confirm`, and keeps only the rules listed in `g.rules`
/// (by id). Folders with origin `default`, or on the default folder, are
/// ignored: the default grant cannot be removed or narrowed. `false` if the
/// agent does not exist.
pub fn put(conn: &Connection, agent_id: &str, g: &GrantsRow) -> rusqlite::Result<bool> {
    let n = conn.execute(
        concat!(
            "UPDATE agents SET exec_enabled = ?2, approval_policy = ?3, updated_at = ",
            now!(),
            " WHERE id = ?1"
        ),
        params![agent_id, g.exec_enabled, to_json(&g.confirm)?],
    )?;
    if n == 0 {
        return Ok(false);
    }
    conn.execute(
        "DELETE FROM grants WHERE agent_id = ?1 AND origin <> 'default'",
        [agent_id],
    )?;
    let mut ins = conn.prepare_cached(concat!(
        "INSERT INTO grants (id, agent_id, scope, target, can_read, can_write, can_exec, origin, created_at)
         VALUES ('grt_' || lower(hex(randomblob(16))), ?1, ?2, ?3, ?4, ?5, ?6, ?7, ",
        now!(),
        ") ON CONFLICT (agent_id, scope, target) DO NOTHING"
    ))?;
    for f in g.folders.iter().filter(|f| f.origin != "default") {
        // Write implies read (FolderGrant.write).
        ins.execute(params![
            agent_id,
            "path",
            f.path,
            f.read || f.write,
            f.write,
            false,
            f.origin
        ])?;
    }
    for prefix in &g.exec_allow {
        ins.execute(params![
            agent_id, "command", prefix, false, false, true, "user"
        ])?;
    }
    let keep: Vec<&str> = g.rules.iter().map(|r| r.id.as_str()).collect();
    conn.execute(
        "DELETE FROM approval_rules
         WHERE agent_id = ?1 AND id NOT IN (SELECT value FROM json_each(?2))",
        params![agent_id, to_json(&keep)?],
    )?;
    Ok(true)
}

/// Saves a "Sempre" rule (A-12); the existing one if the same rule exists.
pub fn add_rule(
    conn: &Connection,
    id: &str,
    agent_id: &str,
    action: ApprovalAction,
    scope: &str,
) -> rusqlite::Result<RuleRow> {
    conn.execute(
        concat!(
            "INSERT INTO approval_rules (id, agent_id, action, scope, created_at) VALUES (?1, ?2, ?3, ?4, ",
            now!(),
            ") ON CONFLICT (agent_id, action, scope) DO NOTHING"
        ),
        params![id, agent_id, to_text(&action), scope],
    )?;
    conn.query_row(
        "SELECT id, action, scope, created_at FROM approval_rules
         WHERE agent_id = ?1 AND action = ?2 AND scope = ?3",
        params![agent_id, to_text(&action), scope],
        rule,
    )
}
