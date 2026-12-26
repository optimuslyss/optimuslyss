//! `workspaces`: the folder a session works in, and what a project says about
//! its sessions (design `m3-interface-projetos-e-bots.md` §6.1).

use rusqlite::{Connection, OptionalExtension, Row, params};

#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceRow {
    pub id: String,
    pub project_id: String,
    /// `false`: the project's own folder.
    pub worktree: bool,
    /// Canonical.
    pub path: String,
    pub branch: Option<String>,
    pub base_ref: Option<String>,
    pub base_sha: Option<String>,
    /// Where the app left the branch in the project's repository.
    pub published_sha: Option<String>,
    pub pr_number: Option<u32>,
    pub pr_url: Option<String>,
    pub created_at: String,
    pub removed_at: Option<String>,
}

/// The branch of a new worktree and what it starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct NewBranch {
    pub branch: String,
    pub base_ref: String,
    pub base_sha: String,
}

/// What a project allows its sessions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectAccess {
    pub trusted: bool,
    pub direct_agent_id: Option<String>,
}

const COLUMNS: &str =
    "SELECT w.id, w.project_id, w.kind, w.path, w.branch, w.base_ref, w.base_sha, w.published_sha,
        w.pr_number, w.pr_url, w.created_at, w.removed_at FROM workspaces w";

fn row(r: &Row) -> rusqlite::Result<WorkspaceRow> {
    Ok(WorkspaceRow {
        id: r.get(0)?,
        project_id: r.get(1)?,
        worktree: r.get::<_, String>(2)? == "worktree",
        path: r.get(3)?,
        branch: r.get(4)?,
        base_ref: r.get(5)?,
        base_sha: r.get(6)?,
        published_sha: r.get(7)?,
        pr_number: r.get(8)?,
        pr_url: r.get(9)?,
        created_at: r.get(10)?,
        removed_at: r.get(11)?,
    })
}

/// `branch` makes it a worktree; without it, the project's own folder.
pub fn insert(
    conn: &Connection,
    id: &str,
    project_id: &str,
    path: &str,
    branch: Option<&NewBranch>,
) -> rusqlite::Result<()> {
    conn.execute(
        concat!(
            "INSERT INTO workspaces (id, project_id, kind, path, branch, base_ref, base_sha, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ",
            now!(),
            ")"
        ),
        params![
            id,
            project_id,
            if branch.is_some() { "worktree" } else { "root" },
            path,
            branch.map(|b| &b.branch),
            branch.map(|b| &b.base_ref),
            branch.map(|b| &b.base_sha),
        ],
    )
    .map(|_| ())
}

pub fn get(conn: &Connection, id: &str) -> rusqlite::Result<Option<WorkspaceRow>> {
    conn.query_row(&[COLUMNS, " WHERE w.id = ?1"].concat(), [id], row)
        .optional()
}

/// The folder of a thread, removed or not; `None` for a conversation without one.
pub fn of_thread(conn: &Connection, thread_id: &str) -> rusqlite::Result<Option<WorkspaceRow>> {
    conn.query_row(
        &[
            COLUMNS,
            " JOIN threads t ON t.workspace_id = w.id WHERE t.id = ?1",
        ]
        .concat(),
        [thread_id],
        row,
    )
    .optional()
}

/// The live ones, the project's own folder first, then the newest.
pub fn list(conn: &Connection, project_id: &str) -> rusqlite::Result<Vec<WorkspaceRow>> {
    conn.prepare(
        &[
            COLUMNS,
            " WHERE w.project_id = ?1 AND w.removed_at IS NULL
              ORDER BY w.kind = 'worktree', w.created_at DESC, w.id DESC",
        ]
        .concat(),
    )?
    .query_map([project_id], row)?
    .collect()
}

pub fn threads_of(conn: &Connection, id: &str) -> rusqlite::Result<Vec<String>> {
    conn.prepare("SELECT id FROM threads WHERE workspace_id = ?1")?
        .query_map([id], |r| r.get(0))?
        .collect()
}

/// Gives a new thread its folder. Only once: a session never changes folder.
pub fn attach(conn: &Connection, thread_id: &str, id: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE threads SET workspace_id = ?2 WHERE id = ?1 AND workspace_id IS NULL",
        [thread_id, id],
    )? == 1)
}

/// The thread of a delegated task works in the folder of the task above it.
pub fn inherit(conn: &Connection, thread_id: &str, parent_task: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE threads SET workspace_id = (SELECT t.workspace_id FROM tasks k
             JOIN threads t ON t.id = k.thread_id WHERE k.id = ?2)
         WHERE id = ?1",
        [thread_id, parent_task],
    )
    .map(|_| ())
}

/// The folder a delegated task shares with its team, if any.
pub fn shared_by_team(conn: &Connection, thread_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT workspace_id FROM threads WHERE id = ?1 AND channel = 'team'",
        [thread_id],
        |r| r.get(0),
    )
    .optional()
    .map(Option::flatten)
}

pub fn set_published(conn: &Connection, id: &str, sha: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE workspaces SET published_sha = ?2 WHERE id = ?1",
        [id, sha],
    )
    .map(|_| ())
}

pub fn set_pr(conn: &Connection, id: &str, number: u32, url: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE workspaces SET pr_number = ?2, pr_url = ?3 WHERE id = ?1",
        params![id, number, url],
    )
    .map(|_| ())
}

pub fn set_removed(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        concat!(
            "UPDATE workspaces SET removed_at = ",
            now!(),
            " WHERE id = ?1 AND removed_at IS NULL"
        ),
        [id],
    )? == 1)
}

pub fn access(conn: &Connection, project_id: &str) -> rusqlite::Result<Option<ProjectAccess>> {
    conn.query_row(
        "SELECT trusted, direct_agent_id FROM projects WHERE id = ?1",
        [project_id],
        |r| {
            Ok(ProjectAccess {
                trusted: r.get(0)?,
                direct_agent_id: r.get(1)?,
            })
        },
    )
    .optional()
}

pub fn set_trusted(conn: &Connection, project_id: &str, trusted: bool) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE projects SET trusted = ?2 WHERE id = ?1",
        params![project_id, trusted],
    )
    .map(|_| ())
}

/// The project's agent for sessions with no bot; the row exists already
/// (`agents::create`) and leaves every list here.
pub fn set_direct_agent(
    conn: &Connection,
    project_id: &str,
    agent_id: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE agents SET kind = 'direct' WHERE id = ?1",
        [agent_id],
    )?;
    conn.execute(
        "UPDATE projects SET direct_agent_id = ?2 WHERE id = ?1",
        [project_id, agent_id],
    )
    .map(|_| ())
}
