//! `tasks` (ADR-11). M1 tasks are chat turns started from the interface.

use oly_domain::events::TaskStatus;
use rusqlite::{Connection, OptionalExtension, params};

use super::{to_json, to_text};

#[derive(Debug, Clone, PartialEq)]
pub struct NewTask {
    pub id: String,
    pub agent_id: String,
    pub thread_id: Option<String>,
    pub title: String,
    pub input: serde_json::Value,
    pub status: TaskStatus,
}

/// Root task (`depth` 0) owned by the user, triggered from the interface.
pub fn insert(conn: &Connection, t: &NewTask) -> rusqlite::Result<()> {
    conn.execute(
        concat!(
            "INSERT INTO tasks (id, root_id, depth, agent_id, thread_id, principal, \"trigger\", title, input, status, created_at, started_at)
             VALUES (?1, ?1, 0, ?2, ?3, 'owner', 'ui', ?4, ?5, ?6, ",
            now!(),
            ", CASE ?6 WHEN 'running' THEN ",
            now!(),
            " END)"
        ),
        params![
            t.id,
            t.agent_id,
            t.thread_id,
            t.title,
            to_json(&t.input)?,
            to_text(&t.status)
        ],
    )?;
    Ok(())
}

/// Sets the status; stamps `started_at` on the first `running` and `finished_at`
/// on `done`, `failed` or `cancelled`. `error_detail` must already be redacted.
pub fn set_status(
    conn: &Connection,
    id: &str,
    status: TaskStatus,
    error_code: Option<&str>,
    error_detail: Option<&str>,
) -> rusqlite::Result<bool> {
    let n = conn.execute(
        concat!(
            "UPDATE tasks SET status = ?2, error_code = ?3, error_detail = ?4,
               started_at = COALESCE(started_at, CASE ?2 WHEN 'running' THEN ",
            now!(),
            " END),
               finished_at = CASE WHEN ?2 IN ('done', 'failed', 'cancelled') THEN ",
            now!(),
            " END
             WHERE id = ?1"
        ),
        params![id, to_text(&status), error_code, error_detail],
    )?;
    Ok(n == 1)
}

/// At startup no turn is alive: `queued`, `running` and waiting tasks become `failed`
/// with `interrupted`. Returns how many.
///
/// Call it right after [`crate::Store::open`] and **before** the core accepts any
/// command: it also fails `queued`, so a turn queued by this run would be lost.
pub fn fail_running_at_start(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        concat!(
            "UPDATE tasks SET status = 'failed', error_code = 'interrupted', finished_at = ",
            now!(),
            " WHERE status IN ('queued', 'running', 'waiting_slot', 'waiting_quota')"
        ),
        [],
    )
}

/// `None` if the id does not exist.
pub fn status(conn: &Connection, id: &str) -> rusqlite::Result<Option<TaskStatus>> {
    conn.query_row("SELECT status FROM tasks WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .map(|s| super::from_text(0, s))
        .transpose()
}
