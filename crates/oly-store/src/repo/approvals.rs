//! `approvals` (EST-04, A-11, A-12; plan §5). A pending approval is decided
//! once: every transition starts from `pending` in the same statement.

use oly_domain::policy::{ApprovalAction, ApprovalStatus};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{from_json, from_text, to_json, to_text};

#[derive(Debug, Clone, PartialEq)]
pub struct NewApproval {
    pub id: String,
    pub task_id: String,
    pub agent_id: String,
    pub thread_id: Option<String>,
    pub action: ApprovalAction,
    /// SHA-256 of each action of the grouped card; at least one.
    pub action_hashes: Vec<String>,
    /// The `Approval` fields shown, redacted.
    pub detail: serde_json::Value,
    /// UTC ISO-8601 (15 minutes after now, A-12).
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalRow {
    pub id: String,
    pub task_id: String,
    pub agent_id: String,
    pub thread_id: Option<String>,
    pub action: ApprovalAction,
    pub action_hashes: Vec<String>,
    pub detail: serde_json::Value,
    pub status: ApprovalStatus,
    pub requested_at: String,
    pub expires_at: String,
    /// `desktop`, `web` or `telegram`.
    pub decided_via: Option<String>,
    pub decided_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecideRefused {
    NotFound,
    /// `approval_already_decided`.
    AlreadyDecided,
    /// `approval_expired`: past `expires_at`, decided or not by `expire_due`.
    Expired,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApprovalFilter {
    pub status: Option<ApprovalStatus>,
    pub thread_id: Option<String>,
    /// The single inbox of a project (PRJ-04, M3).
    pub project_id: Option<String>,
}

const FIELDS: &str = "id, task_id, agent_id, thread_id, action, action_hashes, detail, status,
        requested_at, expires_at, decided_via, decided_at";

fn row(r: &Row) -> rusqlite::Result<ApprovalRow> {
    Ok(ApprovalRow {
        id: r.get(0)?,
        task_id: r.get(1)?,
        agent_id: r.get(2)?,
        thread_id: r.get(3)?,
        action: from_text(4, r.get(4)?)?,
        action_hashes: from_json(5, &r.get::<_, String>(5)?)?,
        detail: from_json(6, &r.get::<_, String>(6)?)?,
        status: from_text(7, r.get(7)?)?,
        requested_at: r.get(8)?,
        expires_at: r.get(9)?,
        decided_via: r.get(10)?,
        decided_at: r.get(11)?,
    })
}

/// Pending, requested now.
pub fn insert(conn: &Connection, a: &NewApproval) -> rusqlite::Result<ApprovalRow> {
    conn.query_row(
        &[
            "INSERT INTO approvals (id, task_id, agent_id, thread_id, action, action_hashes, detail,
                                    status, requested_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', ",
            now!(),
            ", ?8) RETURNING ",
            FIELDS,
        ]
        .concat(),
        params![
            a.id,
            a.task_id,
            a.agent_id,
            a.thread_id,
            to_text(&a.action),
            to_json(&a.action_hashes)?,
            to_json(&a.detail)?,
            a.expires_at,
        ],
        row,
    )
}

pub fn get(conn: &Connection, id: &str) -> rusqlite::Result<Option<ApprovalRow>> {
    conn.prepare_cached(&["SELECT ", FIELDS, " FROM approvals WHERE id = ?1"].concat())?
        .query_row([id], row)
        .optional()
}

/// `pending` → `approved` or `denied`, once and only before `expires_at`: an
/// expired approval counts as a refusal even if [`expire_due`] has not run
/// yet (A-12). The content shown (`items`) goes with the answer. Any other `status` is a caller bug (`InvalidParameterName`).
///
/// Binding the approval to the exact action (`action_hashes`) and consuming it
/// once when the action runs is the core's job (A-11).
pub fn decide(
    conn: &Connection,
    id: &str,
    status: ApprovalStatus,
    via: &str,
) -> rusqlite::Result<Result<ApprovalRow, DecideRefused>> {
    if !matches!(status, ApprovalStatus::Approved | ApprovalStatus::Denied) {
        return Err(rusqlite::Error::InvalidParameterName("status".into()));
    }
    let done = conn
        .query_row(
            &[
                "UPDATE approvals SET detail = json_remove(detail, '$.items'),
                        status = ?2, decided_via = ?3, decided_at = ",
                now!(),
                " WHERE id = ?1 AND status = 'pending' AND expires_at > ",
                now!(),
                " RETURNING ",
                FIELDS,
            ]
            .concat(),
            params![id, to_text(&status), via],
            row,
        )
        .optional()?;
    Ok(match (done, get(conn, id)?) {
        (Some(a), _) => Ok(a),
        (None, None) => Err(DecideRefused::NotFound),
        (None, Some(a))
            if matches!(a.status, ApprovalStatus::Pending | ApprovalStatus::Expired) =>
        {
            Err(DecideRefused::Expired)
        }
        (None, Some(_)) => Err(DecideRefused::AlreadyDecided),
    })
}

/// Newest first.
pub fn list(conn: &Connection, f: &ApprovalFilter) -> rusqlite::Result<Vec<ApprovalRow>> {
    // Static variants so each filter uses its index.
    let filter = match (&f.thread_id, f.status) {
        _ if f.project_id.is_some() => {
            " WHERE task_id IN (SELECT id FROM tasks WHERE project_id = ?3)
               AND (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR thread_id = ?2)"
        }
        (Some(_), _) => " WHERE thread_id = ?2 AND (?1 IS NULL OR status = ?1) AND ?3 IS NULL",
        (None, Some(ApprovalStatus::Pending)) => {
            " WHERE status = 'pending' AND ?1 = 'pending' AND ?2 IS NULL AND ?3 IS NULL"
        }
        (None, _) => " WHERE (?1 IS NULL OR status = ?1) AND ?2 IS NULL AND ?3 IS NULL",
    };
    conn.prepare_cached(
        &[
            "SELECT ",
            FIELDS,
            " FROM approvals",
            filter,
            " ORDER BY requested_at DESC, id DESC",
        ]
        .concat(),
    )?
    .query_map(
        params![f.status.as_ref().map(to_text), f.thread_id, f.project_id],
        row,
    )?
    .collect()
}

/// `pending` → `status` for the rows `sql_where` (over `?2`) selects; returns them.
fn close(
    conn: &Connection,
    sql_where: &'static str,
    status: &str,
    arg: &str,
) -> rusqlite::Result<Vec<ApprovalRow>> {
    conn.prepare(
        &[
            "UPDATE approvals SET detail = json_remove(detail, '$.items'), status = ?1, decided_at = ",
            now!(),
            " WHERE status = 'pending' AND ",
            sql_where,
            " RETURNING ",
            FIELDS,
        ]
        .concat(),
    )?
    .query_map([status, arg], row)?
    .collect()
}

/// At start no turn waits: every pending approval expires.
pub fn expire_pending_at_start(conn: &Connection) -> rusqlite::Result<Vec<ApprovalRow>> {
    // `?2` must appear: rusqlite checks the parameter count.
    close(conn, "?2 = ''", "expired", "")
}

/// Pending approvals whose `expires_at` is not after `now` (UTC ISO-8601).
pub fn expire_due(conn: &Connection, now: &str) -> rusqlite::Result<Vec<ApprovalRow>> {
    close(conn, "expires_at <= ?2", "expired", now)
}

/// The task was cancelled while it waited.
pub fn cancel_for_task(conn: &Connection, task_id: &str) -> rusqlite::Result<Vec<ApprovalRow>> {
    close(conn, "task_id = ?2", "cancelled", task_id)
}

/// Cards one task asked since `since` (UTC ISO-8601): the burst brake (A-12).
pub fn count_since(conn: &Connection, task_id: &str, since: &str) -> rusqlite::Result<u32> {
    conn.query_row(
        "SELECT count(*) FROM approvals WHERE task_id = ?1 AND requested_at >= ?2",
        [task_id, since],
        |r| r.get(0),
    )
}
