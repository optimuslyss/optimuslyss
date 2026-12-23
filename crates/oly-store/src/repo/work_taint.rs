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

/// Whether `path`, or anything below it, is marked.
pub fn covers(conn: &Connection, agent_id: &str, path: &str) -> rusqlite::Result<bool> {
    let marks = conn
        .prepare_cached("SELECT path FROM work_taint WHERE agent_id = ?1")?
        .query_map([agent_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(marks
        .iter()
        .any(|m| m.is_empty() || Path::new(m).starts_with(path)))
}
