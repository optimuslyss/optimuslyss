//! `work_taint`: what in an agent's `work/` may hold outside content (A-01, D-8).

use std::path::Path;

use rusqlite::Connection;

/// Marks `path` (relative to `work/`; `""` is the whole folder). For good: a
/// later clean write could race with a tainted one of another conversation.
pub fn mark(conn: &Connection, agent_id: &str, path: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO work_taint (agent_id, path) VALUES (?1, ?2)",
        [agent_id, path],
    )
    .map(|_| ())
}

/// The same mark in a project session's folder.
pub fn mark_workspace(conn: &Connection, workspace: &str, path: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO workspace_taint (workspace_id, path) VALUES (?1, ?2)",
        [workspace, path],
    )
    .map(|_| ())
}

/// The owner trusts the project (again): what its folders hold now is clean.
pub fn clear_project(conn: &Connection, project_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM workspace_taint WHERE workspace_id IN
             (SELECT id FROM workspaces WHERE project_id = ?1)",
        [project_id],
    )
    .map(|_| ())
}

/// Whether `path`, or anything below it, is marked.
pub fn covers(conn: &Connection, agent_id: &str, path: &str) -> rusqlite::Result<bool> {
    covered(
        conn,
        "SELECT path FROM work_taint WHERE agent_id = ?1",
        agent_id,
        path,
    )
}

pub fn covers_workspace(conn: &Connection, id: &str, path: &str) -> rusqlite::Result<bool> {
    covered(
        conn,
        "SELECT path FROM workspace_taint WHERE workspace_id = ?1",
        id,
        path,
    )
}

fn covered(conn: &Connection, sql: &str, owner: &str, path: &str) -> rusqlite::Result<bool> {
    let marks = conn
        .prepare_cached(sql)?
        .query_map([owner], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(marks
        .iter()
        .any(|m| m.is_empty() || Path::new(m).starts_with(path)))
}
