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

/// Where a task comes from (M3): its project, its place in a delegation
/// tree (the principal is the root's, SRS §10.2) and what started it.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskOrigin {
    pub project_id: Option<String>,
    /// `None`: a root task.
    pub parent_id: Option<String>,
    /// The root of the tree; `None` for a root task (its own id).
    pub root_id: Option<String>,
    pub depth: u32,
    pub principal: String,
    /// `ui` or `delegation` in M3.
    pub trigger: String,
    /// The request was written by a turn that had read outside content (A-28).
    pub tainted: bool,
}

impl Default for TaskOrigin {
    fn default() -> Self {
        TaskOrigin {
            project_id: None,
            parent_id: None,
            root_id: None,
            depth: 0,
            principal: "owner".into(),
            trigger: "ui".into(),
            tainted: false,
        }
    }
}

/// A task as the project screen lists it (PRJ-02, PRJ-03), with its usage summed.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskRow {
    pub id: String,
    pub project_id: Option<String>,
    pub root_id: String,
    pub parent_id: Option<String>,
    pub depth: u32,
    pub agent_id: String,
    pub thread_id: Option<String>,
    pub title: String,
    pub status: TaskStatus,
    pub error_code: Option<String>,
    pub result: Option<String>,
    pub input: serde_json::Value,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// `None` when no usage had a price (subscription, local, unpriced model).
    pub cost_musd: Option<u64>,
}

const ROW: &str =
    "SELECT t.id, t.project_id, t.root_id, t.parent_id, t.depth, t.agent_id, t.thread_id, t.title,
        t.status, t.error_code, t.result, t.input, t.created_at, t.finished_at,
        COALESCE((SELECT SUM(u.input_tokens) FROM usage_events u WHERE u.task_id = t.id), 0),
        COALESCE((SELECT SUM(u.output_tokens) FROM usage_events u WHERE u.task_id = t.id), 0),
        (SELECT SUM(u.est_cost_musd) FROM usage_events u WHERE u.task_id = t.id)
     FROM tasks t";

fn task_row(r: &rusqlite::Row) -> rusqlite::Result<TaskRow> {
    Ok(TaskRow {
        id: r.get(0)?,
        project_id: r.get(1)?,
        root_id: r.get(2)?,
        parent_id: r.get(3)?,
        depth: r.get(4)?,
        agent_id: r.get(5)?,
        thread_id: r.get(6)?,
        title: r.get(7)?,
        status: super::from_text(8, r.get(8)?)?,
        error_code: r.get(9)?,
        result: r.get(10)?,
        input: super::from_json(11, &r.get::<_, String>(11)?)?,
        created_at: r.get(12)?,
        finished_at: r.get(13)?,
        input_tokens: r.get::<_, i64>(14)? as u64,
        output_tokens: r.get::<_, i64>(15)? as u64,
        cost_musd: r.get::<_, Option<i64>>(16)?.map(|c| c as u64),
    })
}

pub fn get(conn: &Connection, id: &str) -> rusqlite::Result<Option<TaskRow>> {
    conn.query_row(&format!("{ROW} WHERE t.id = ?1"), [id], task_row)
        .optional()
}

/// The newest `limit` tasks of a project, newest first.
pub fn list_for_project(
    conn: &Connection,
    project_id: &str,
    limit: u32,
) -> rusqlite::Result<Vec<TaskRow>> {
    let mut st = conn.prepare(&format!(
        "{ROW} WHERE t.project_id = ?1 ORDER BY t.created_at DESC, t.id DESC LIMIT ?2"
    ))?;
    st.query_map(params![project_id, limit], task_row)?
        .collect()
}

/// Every task of a delegation tree, oldest first.
pub fn list_tree(conn: &Connection, root_id: &str) -> rusqlite::Result<Vec<TaskRow>> {
    let mut st = conn.prepare(&format!(
        "{ROW} WHERE t.root_id = ?1 ORDER BY t.created_at, t.id"
    ))?;
    st.query_map([root_id], task_row)?.collect()
}

/// The consolidated result of a task (`team_report`).
pub fn set_result(conn: &Connection, id: &str, result: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE tasks SET result = ?2 WHERE id = ?1",
        params![id, result],
    )? == 1)
}

/// Root task (`depth` 0) owned by the user, triggered from the interface.
pub fn insert(conn: &Connection, t: &NewTask) -> rusqlite::Result<()> {
    insert_with(conn, t, &TaskOrigin::default())
}

/// A task with its origin (M3).
pub fn insert_with(conn: &Connection, t: &NewTask, o: &TaskOrigin) -> rusqlite::Result<()> {
    conn.execute(
        concat!(
            "INSERT INTO tasks (id, project_id, root_id, parent_id, depth, agent_id, thread_id, principal, \"trigger\", title, input, status, created_at, started_at)
             VALUES (?1, ?7, COALESCE(?8, ?1), ?9, ?10, ?2, ?3, ?11, ?12, ?4, ?5, ?6, ",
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
            to_text(&t.status),
            o.project_id,
            o.root_id,
            o.parent_id,
            o.depth,
            o.principal,
            o.trigger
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

/// The last agent answer of a task's thread (a delegated task's result, SRS §10.2).
pub fn answer_of(conn: &Connection, task_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT json_extract(m.body, '$.text') FROM messages m
         JOIN tasks t ON t.thread_id = m.thread_id
         WHERE t.id = ?1 AND m.role = 'agent'
         ORDER BY m.rowid DESC LIMIT 1",
        [task_id],
        |r| r.get(0),
    )
    .optional()
    .map(Option::flatten)
}

/// How many tasks were delegated in a tree (its children of any depth).
pub fn delegations_in(conn: &Connection, root_id: &str) -> rusqlite::Result<u32> {
    conn.query_row(
        "SELECT COUNT(*) FROM tasks WHERE root_id = ?1 AND parent_id IS NOT NULL",
        [root_id],
        |r| r.get(0),
    )
}
