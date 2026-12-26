//! Project sessions: folders, worktrees, changes and the pull request
//! (design `m3-interface-projetos-e-bots.md` §5 and §6.5).

use oly_core::git::Published;
use oly_core::workspaces as core;
use oly_domain::ModelRef;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ApiError, CallContext, Empty, ProjectRef};

/// A folder a project's sessions work in.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Workspace {
    pub id: String,
    pub project_id: String,
    /// `false`: the project's own folder.
    pub worktree: bool,
    /// `~` for the home.
    pub path: String,
    /// Worktrees only.
    pub branch: Option<String>,
    pub base: Option<String>,
    pub pr_number: Option<u32>,
    pub pr_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct WorkspaceList {
    /// The project's own folder first (once a session used it), then the newest.
    pub workspaces: Vec<Workspace>,
    /// Local branches, the checked out one first; empty when the repository has no
    /// commit yet. `None`: the folder is not a repository, or there is no git here,
    /// so there are no worktrees and no changes to show.
    pub branches: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionPlace {
    /// The project's own folder.
    Root,
    /// A new worktree with a new branch, from a local branch.
    New {
        branch: String,
        base: String,
    },
    Existing {
        workspace_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionWho {
    /// A model with no bot. `allow_commands` ("rodar comandos e fazer commit")
    /// counts only on the first one of a project; later, `project.access_set`.
    Model {
        model: ModelRef,
        allow_commands: bool,
    },
    Bot {
        agent_id: String,
    },
    /// The project's team, through its coordinator (`project_needs_team` without one).
    Team,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SessionCreateParams {
    pub project_id: String,
    pub place: SessionPlace,
    pub who: SessionWho,
}

/// The conversation to open; its folder never changes.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SessionCreated {
    pub thread_id: String,
    pub agent_id: String,
    pub workspace: Workspace,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct WorkspaceRef {
    pub workspace_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct FileChange {
    /// Untrusted text: show it as text.
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    /// `None`: a binary file.
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct WorkspaceCommit {
    pub sha: String,
    /// Untrusted text.
    pub subject: String,
}

/// Whether the session's commits are in the project's repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PublishState {
    Published,
    /// Someone else moved the branch there: nothing was overwritten.
    Moved,
    /// The branch is checked out in the project's folder.
    CheckedOut,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct WorkspaceChanges {
    /// Since the session started (worktree) or since the last commit (project's
    /// folder); at most 500 of `total`.
    pub files: Vec<FileChange>,
    pub total: u32,
    /// The session's commits, newest first, at most 100. Worktrees only.
    pub commits: Vec<WorkspaceCommit>,
    /// Files not committed yet: `workspace.finish` does not send them.
    pub uncommitted: u32,
    /// `None` with no commit, or while a turn runs.
    pub published: Option<PublishState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct WorkspaceDiffParams {
    pub workspace_id: String,
    /// A path of `workspace.changes`.
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct WorkspaceDiff {
    /// Unified diff from the first `@@`, untrusted text. Empty for a binary file or a
    /// rename alone; `None` when it is too long to show.
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct WorkspaceFinishParams {
    pub workspace_id: String,
    /// 1 to 200 characters.
    pub title: String,
    /// Markdown, up to 20,000 characters. Both count only when the pull request opens.
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct WorkspaceRemoveParams {
    pub workspace_id: String,
    /// Without it, work that only the folder has is refused (`workspace_has_work`,
    /// with `files` and `commits`).
    pub discard: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProjectAccess {
    /// The folder's content counts as clean ("Confio neste projeto").
    pub trusted: bool,
    /// A session with no bot was made here already.
    pub direct_ready: bool,
    /// Such sessions may run commands and commit.
    pub direct_exec: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProjectAccessSetParams {
    pub project_id: String,
    pub trusted: bool,
    pub direct_exec: bool,
}

fn workspace(w: oly_core::repo::workspaces::WorkspaceRow) -> Workspace {
    Workspace {
        id: w.id,
        project_id: w.project_id,
        worktree: w.worktree,
        path: oly_core::agents::tilde(&w.path),
        branch: w.branch,
        base: w.base_ref,
        pr_number: w.pr_number,
        pr_url: w.pr_url,
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// `session.create` ★: a project conversation, before its first message. The first
/// time models or a bot enter a project, the native dialog asks the owner.
pub async fn session_create(
    ctx: &CallContext,
    p: SessionCreateParams,
) -> Result<SessionCreated, ApiError> {
    let place = match p.place {
        SessionPlace::Root => core::Place::Root,
        SessionPlace::New { branch, base } => core::Place::New { branch, base },
        SessionPlace::Existing { workspace_id } => core::Place::Existing(workspace_id),
    };
    let who = match p.who {
        SessionWho::Model {
            model,
            allow_commands,
        } => core::Who::Model {
            model,
            allow_commands,
        },
        SessionWho::Bot { agent_id } => core::Who::Bot(agent_id),
        SessionWho::Team => core::Who::Team,
    };
    let s = ctx.core.session_create(&p.project_id, place, who).await?;
    Ok(SessionCreated {
        thread_id: s.thread_id,
        agent_id: s.agent_id,
        workspace: workspace(s.workspace),
    })
}

/// `workspace.list`.
pub async fn workspace_list(ctx: &CallContext, p: ProjectRef) -> Result<WorkspaceList, ApiError> {
    let (rows, git) = ctx.core.workspace_list(&p.project_id).await?;
    Ok(WorkspaceList {
        workspaces: rows.into_iter().map(workspace).collect(),
        branches: git.map(|g| g.branches),
    })
}

/// `workspace.changes`: files and commits of a session, compared with its start.
pub async fn workspace_changes(
    ctx: &CallContext,
    p: WorkspaceRef,
) -> Result<WorkspaceChanges, ApiError> {
    let c = ctx.core.workspace_changes(&p.workspace_id).await?;
    Ok(WorkspaceChanges {
        files: c
            .files
            .into_iter()
            .map(|f| FileChange {
                path: f.path,
                old_path: f.old_path,
                status: match f.status {
                    'A' => FileStatus::Added,
                    'D' => FileStatus::Deleted,
                    'R' => FileStatus::Renamed,
                    _ => FileStatus::Modified,
                },
                added: f.lines.map(|l| l.0),
                removed: f.lines.map(|l| l.1),
            })
            .collect(),
        total: count(c.total),
        commits: c
            .commits
            .into_iter()
            .map(|c| WorkspaceCommit {
                sha: c.sha,
                subject: c.subject,
            })
            .collect(),
        uncommitted: count(c.uncommitted),
        published: c.published.map(|p| match p {
            Published::At(_) => PublishState::Published,
            Published::Moved => PublishState::Moved,
            Published::CheckedOut => PublishState::CheckedOut,
        }),
    })
}

/// `workspace.diff`.
pub async fn workspace_diff(
    ctx: &CallContext,
    p: WorkspaceDiffParams,
) -> Result<WorkspaceDiff, ApiError> {
    let text = ctx.core.workspace_diff(&p.workspace_id, &p.path).await?;
    Ok(WorkspaceDiff { text })
}

/// `workspace.finish` ★: sends the branch and opens its pull request with the
/// owner's `gh`; again, sends the new commits to the same one.
pub async fn workspace_finish(
    ctx: &CallContext,
    p: WorkspaceFinishParams,
) -> Result<Workspace, ApiError> {
    ctx.core
        .workspace_finish(&p.workspace_id, &p.title, &p.body)
        .await
        .map(workspace)
}

/// `workspace.remove`: the worktree's folder goes; its branch in the project stays.
pub async fn workspace_remove(
    ctx: &CallContext,
    p: WorkspaceRemoveParams,
) -> Result<Empty, ApiError> {
    ctx.core
        .workspace_remove(&p.workspace_id, p.discard)
        .await?;
    Ok(Empty {})
}

fn access(v: core::AccessView) -> ProjectAccess {
    ProjectAccess {
        trusted: v.trusted,
        direct_ready: v.direct_ready,
        direct_exec: v.direct_exec,
    }
}

/// `project.access_get`.
pub async fn project_access_get(
    ctx: &CallContext,
    p: ProjectRef,
) -> Result<ProjectAccess, ApiError> {
    ctx.core.project_access_get(&p.project_id).await.map(access)
}

/// `project.access_set` ★ when it widens.
pub async fn project_access_set(
    ctx: &CallContext,
    p: ProjectAccessSetParams,
) -> Result<ProjectAccess, ApiError> {
    ctx.core
        .project_access_set(&p.project_id, p.trusted, p.direct_exec)
        .await
        .map(access)
}
