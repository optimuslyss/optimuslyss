//! `threads` (conversations).

use oly_domain::ModelRef;
use rusqlite::{Connection, OptionalExtension, params};

use super::{Page, bad_cursor, from_json};

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadRow {
    pub id: String,
    /// Set by `rename`, else the first user message cut to 80 characters.
    pub title: String,
    /// Time of the last message.
    pub updated_at: String,
    /// `turn.model` of the newest message that has one.
    pub last_model: Option<ModelRef>,
    /// A task of this thread is queued or running.
    pub busy: bool,
    /// `None` on a thread of M1: the default agent's.
    pub agent_id: Option<String>,
    pub pending_approvals: u32,
    pub project_id: Option<String>,
    /// The folder of a project session; `None` outside a project.
    pub workspace_id: Option<String>,
    /// `None` in the project's own folder.
    pub branch: Option<String>,
    /// The session uses a model with no bot.
    pub direct: bool,
}

/// New `app` thread with no title.
pub fn create(conn: &Connection, id: &str, agent_id: &str) -> rusqlite::Result<()> {
    create_in(conn, id, agent_id, None, "app")
}

/// New thread in a project (`team` for a delegated task, M3).
pub fn create_in(
    conn: &Connection,
    id: &str,
    agent_id: &str,
    project_id: Option<&str>,
    channel: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        concat!(
            "INSERT INTO threads (id, agent_id, project_id, channel, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ",
            now!(),
            ", ",
            now!(),
            ")"
        ),
        params![id, agent_id, project_id, channel],
    )?;
    Ok(())
}

/// The project of a thread, if any.
pub fn project_of(conn: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT project_id FROM threads WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .optional()
    .map(Option::flatten)
}

/// Most recently updated first. `limit` is clamped by [`super::page_limit`] rules.
pub fn list_page(
    conn: &Connection,
    cursor: Option<&str>,
    limit: u32,
) -> rusqlite::Result<Page<ThreadRow>> {
    let limit = super::page_limit(Some(limit));
    // Cursor = "<updated_at>|<id>" of the last row of the previous page.
    let (after_at, after_id) = match cursor {
        None => ("9999", ""),
        Some(c) => c.split_once('|').ok_or_else(bad_cursor)?,
    };
    let mut stmt = conn.prepare_cached(
        "SELECT t.id,
                COALESCE(t.title,
                  (SELECT substr(json_extract(m.body, '$.text'), 1, 80) FROM messages m
                   WHERE m.thread_id = t.id AND m.role = 'user' ORDER BY m.rowid LIMIT 1), ''),
                t.updated_at,
                (SELECT json_extract(m.body, '$.turn.model') FROM messages m
                 WHERE m.thread_id = t.id AND json_extract(m.body, '$.turn.model') IS NOT NULL
                 ORDER BY m.rowid DESC LIMIT 1),
                EXISTS (SELECT 1 FROM tasks k WHERE k.thread_id = t.id AND k.status IN ('queued', 'running', 'waiting_slot', 'waiting_quota')),
                t.project_id, t.workspace_id,
                (SELECT w.branch FROM workspaces w WHERE w.id = t.workspace_id),
                EXISTS (SELECT 1 FROM agents a WHERE a.id = t.agent_id AND a.kind = 'direct'),
                t.agent_id,
                (SELECT count(*) FROM approvals p JOIN tasks k ON k.id = p.task_id
                 WHERE k.thread_id = t.id AND p.status = 'pending')
         FROM threads t
         -- Delegated tasks have their own threads; the project's task list shows them.
         WHERE t.channel <> 'team' AND (t.updated_at, t.id) < (?1, ?2)
         ORDER BY t.updated_at DESC, t.id DESC
         LIMIT ?3",
    )?;
    let mut items = stmt
        .query_map(params![after_at, after_id, limit + 1], |r| {
            let model: Option<String> = r.get(3)?;
            Ok(ThreadRow {
                id: r.get(0)?,
                title: r.get(1)?,
                updated_at: r.get(2)?,
                last_model: model.map(|m| from_json(3, &m)).transpose()?,
                busy: r.get(4)?,
                project_id: r.get(5)?,
                workspace_id: r.get(6)?,
                branch: r.get(7)?,
                direct: r.get(8)?,
                agent_id: r.get(9)?,
                pending_approvals: r.get(10)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let next_cursor = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(|t| [&t.updated_at, "|", &t.id].concat())
    } else {
        None
    };
    Ok(Page { items, next_cursor })
}

/// `title` is 1 to 100 characters (checked by the database too). `false` if the id does not exist.
pub fn rename(conn: &Connection, id: &str, title: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE threads SET title = ?2 WHERE id = ?1",
        params![id, title],
    )? == 1)
}

/// Deletes the thread, its messages and its tasks; `usage_events` stay (CUS-01).
/// Refusing a busy thread is the caller's job (`thread_busy`). `false` if the id does not exist.
pub fn delete(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.execute("DELETE FROM tasks WHERE thread_id = ?1", [id])?;
    Ok(conn.execute("DELETE FROM threads WHERE id = ?1", [id])? == 1)
}

pub fn exists(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM threads WHERE id = ?1)",
        [id],
        |r| r.get(0),
    )
}

/// Ids of an agent's threads (archiving stops their running turns).
pub fn ids_of_agent(conn: &Connection, agent_id: &str) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached("SELECT id FROM threads WHERE agent_id = ?1")?
        .query_map([agent_id], |r| r.get(0))?
        .collect()
}

/// `turn.model` of the newest message that has one, in any thread: the model
/// the M2 migration gives the default agent (plan §3.1).
pub fn last_model(conn: &Connection) -> rusqlite::Result<Option<ModelRef>> {
    let model: Option<String> = conn
        .query_row(
            "SELECT json_extract(body, '$.turn.model') FROM messages
             WHERE json_extract(body, '$.turn.model') IS NOT NULL
             ORDER BY rowid DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    model.map(|m| from_json(0, &m)).transpose()
}

/// The thread's agent: `None` if the thread does not exist, `Some(None)` for
/// an M1 thread without one (the default agent's).
pub fn agent_of(conn: &Connection, id: &str) -> rusqlite::Result<Option<Option<String>>> {
    conn.query_row("SELECT agent_id FROM threads WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .map(Some)
    .or_else(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        e => Err(e),
    })
}

/// `threads.context`: what the thread's `system` holds (`ContextSnapshot`).
pub fn context_get(conn: &Connection, id: &str) -> rusqlite::Result<Option<serde_json::Value>> {
    let text: Option<String> = conn
        .query_row("SELECT context FROM threads WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    text.map(|t| from_json(0, &t)).transpose()
}

pub fn context_set(
    conn: &Connection,
    id: &str,
    context: &serde_json::Value,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE threads SET context = ?2 WHERE id = ?1",
        params![id, context.to_string()],
    )?;
    Ok(())
}

/// The CLI session that continues this conversation (M3): Claude's session,
/// Codex's thread or an ACP session id.
pub fn cli_session_get(conn: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT cli_session_ref FROM threads WHERE id = ?1",
        [id],
        |r| r.get(0),
    )
    .optional()
    .map(Option::flatten)
}

pub fn cli_session_set(conn: &Connection, id: &str, session: Option<&str>) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE threads SET cli_session_ref = ?2 WHERE id = ?1",
        params![id, session],
    )?;
    Ok(())
}
