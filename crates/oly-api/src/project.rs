//! Projects (PRJ-01, PRJ-02 overview; m3-plano §9.1 with the design
//! `m3-interface-projetos-e-bots.md` §6).

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ApiError, CallContext, Empty};

/// A project: a folder and the bots the owner authorised in it, with what
/// waits for the owner.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// Canonical folder, `~` for the home.
    pub root_path: String,
    pub created_at: String,
    pub archived_at: Option<String>,
    /// Bots authorised in it (`project.agents_set`).
    pub agent_ids: Vec<String>,
    pub active_tasks: u32,
    pub pending_approvals: u32,
    /// Failed in the last 24 hours.
    pub failed_tasks: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProjectList {
    /// Active first, then by name.
    pub projects: Vec<Project>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProjectRef {
    pub project_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProjectCreateParams {
    /// 1 to 80 characters.
    pub name: String,
    /// Up to 2,000 characters.
    pub description: Option<String>,
    /// An existing folder (`app.pick_folder`). Never the home folder, `/` or
    /// a folder holding app data or credentials: `project_folder_denied`.
    pub root_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProjectUpdateParams {
    pub project_id: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProjectArchiveParams {
    pub project_id: String,
    /// `false` restores it.
    pub archived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProjectAgentsSetParams {
    pub project_id: String,
    /// The whole list of authorised bots; it grants no folder.
    pub agent_ids: Vec<String>,
}

fn project(v: oly_core::projects::ProjectView) -> Project {
    Project {
        id: v.row.id,
        name: v.row.name,
        description: v.row.description,
        root_path: oly_core::agents::tilde(&v.row.root_path),
        created_at: v.row.created_at,
        archived_at: v.row.archived_at,
        agent_ids: v.agent_ids,
        active_tasks: v.counts.active_tasks,
        pending_approvals: v.counts.pending_approvals,
        failed_tasks: v.counts.failed_tasks,
    }
}

/// `project.create`.
pub async fn project_create(
    ctx: &CallContext,
    p: ProjectCreateParams,
) -> Result<Project, ApiError> {
    ctx.core
        .project_create(p.name, p.description, p.root_path)
        .await
        .map(project)
}

/// `project.update`: name and description; the folder never changes.
pub async fn project_update(
    ctx: &CallContext,
    p: ProjectUpdateParams,
) -> Result<Project, ApiError> {
    ctx.core
        .project_update(&p.project_id, p.name, p.description)
        .await
        .map(project)
}

/// `project.archive`: archives or restores; nothing is deleted.
pub async fn project_archive(
    ctx: &CallContext,
    p: ProjectArchiveParams,
) -> Result<Project, ApiError> {
    ctx.core
        .project_archive(&p.project_id, p.archived)
        .await
        .map(project)
}

/// `project.get`.
pub async fn project_get(ctx: &CallContext, p: ProjectRef) -> Result<Project, ApiError> {
    ctx.core.project_get(&p.project_id).await.map(project)
}

/// `project.list`.
pub async fn project_list(ctx: &CallContext, _p: Empty) -> Result<ProjectList, ApiError> {
    Ok(ProjectList {
        projects: ctx
            .core
            .project_list()
            .await?
            .into_iter()
            .map(project)
            .collect(),
    })
}

/// `project.agents_set`: the bots authorised in the project (audited).
pub async fn project_agents_set(
    ctx: &CallContext,
    p: ProjectAgentsSetParams,
) -> Result<Project, ApiError> {
    ctx.core
        .project_agents_set(&p.project_id, p.agent_ids)
        .await
        .map(project)
}

/// The team of a project (HUB-06): a coordinator and 1 to 8 members.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Team {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub coordinator_id: String,
    pub members: Vec<TeamMember>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TeamMember {
    pub agent_id: String,
    /// Up to 60 characters ("revisor", "programador").
    pub role: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TeamView {
    /// `None`: the project has no team yet.
    pub team: Option<Team>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TeamSetParams {
    pub project_id: String,
    pub name: String,
    /// A bot authorised in the project, not one of the members.
    pub coordinator_id: String,
    pub members: Vec<TeamMember>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProjectRequestParams {
    pub project_id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TimelineParams {
    pub project_id: String,
    pub agent_id: Option<String>,
    /// `next_cursor` of the previous page.
    pub cursor: Option<String>,
    /// 1 to 200; default 50.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TimelineEntry {
    pub id: String,
    pub at: String,
    /// `task.started`, `delegation`, `task.done`, `task.failed`,
    /// `task.cancelled`, `report`.
    pub kind: String,
    pub agent_id: Option<String>,
    /// The task it is about.
    pub ref_id: String,
    /// Already redacted; untrusted text (an agent's answer).
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TimelinePage {
    /// Newest first.
    pub entries: Vec<TimelineEntry>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TaskListParams {
    pub project_id: String,
}

/// A task of a project, with who ran it and what it cost (PRJ-02, HUB-06).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TaskInfo {
    pub id: String,
    pub root_id: String,
    pub parent_id: Option<String>,
    pub depth: u32,
    pub agent_id: String,
    pub thread_id: Option<String>,
    pub title: String,
    pub status: crate::TaskStatus,
    pub error_code: Option<String>,
    /// The consolidated result (`team_report`), on a root task.
    pub result: Option<String>,
    pub model: Option<oly_domain::ModelRef>,
    pub input_tokens: u32,
    pub output_tokens: u32,
    /// `None`: no priced usage (subscription, local or unpriced model).
    pub cost_musd: Option<u32>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TaskList {
    /// The newest 200, newest first.
    pub tasks: Vec<TaskInfo>,
}

fn team(t: oly_core::repo::projects::TeamRow) -> Team {
    Team {
        id: t.id,
        project_id: t.project_id.unwrap_or_default(),
        name: t.name,
        coordinator_id: t.coordinator_id,
        members: t
            .members
            .into_iter()
            .map(|(agent_id, role)| TeamMember { agent_id, role })
            .collect(),
    }
}

/// `team.get`.
pub async fn team_get(ctx: &CallContext, p: ProjectRef) -> Result<TeamView, ApiError> {
    Ok(TeamView {
        team: ctx.core.team_get(&p.project_id).await?.map(team),
    })
}

/// `team.set`: the one team of a project; every bot must be authorised in it
/// (`team_member_not_in_project`).
pub async fn team_set(ctx: &CallContext, p: TeamSetParams) -> Result<TeamView, ApiError> {
    let members = p
        .members
        .into_iter()
        .map(|m| (m.agent_id, m.role))
        .collect();
    let t = ctx
        .core
        .team_set(&p.project_id, p.name, p.coordinator_id, members)
        .await?;
    Ok(TeamView {
        team: Some(team(t)),
    })
}

/// `project.request` (PRJ-03): to the team's coordinator, in a new thread of
/// the project. With no team and one bot, to that bot; else `project_needs_team`.
pub async fn project_request(
    ctx: &CallContext,
    p: ProjectRequestParams,
) -> Result<crate::ChatSent, ApiError> {
    let s = ctx.core.project_request(&p.project_id, p.text).await?;
    Ok(crate::ChatSent {
        task_id: s.task_id,
        thread_id: s.thread_id,
        message_id: s.message_id,
        text: Some(s.text),
    })
}

/// `project.timeline` (PRJ-02), with an optional agent filter.
pub async fn project_timeline(
    ctx: &CallContext,
    p: TimelineParams,
) -> Result<TimelinePage, ApiError> {
    let limit = p.limit.unwrap_or(50).clamp(1, 200);
    let (rows, next) = ctx
        .core
        .project_timeline(&p.project_id, p.agent_id, p.cursor, limit)
        .await?;
    Ok(TimelinePage {
        entries: rows
            .into_iter()
            .map(|r| TimelineEntry {
                id: r.id,
                at: r.at,
                kind: r.kind,
                agent_id: r.agent_id,
                ref_id: r.ref_id,
                summary: r.summary,
            })
            .collect(),
        next_cursor: next,
    })
}

/// `task.list`: the tasks of a project with agent, model, tokens and cost.
pub async fn task_list(ctx: &CallContext, p: TaskListParams) -> Result<TaskList, ApiError> {
    let rows = ctx.core.task_list(&p.project_id).await?;
    let n = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
    Ok(TaskList {
        tasks: rows
            .into_iter()
            .map(|r| TaskInfo {
                model: serde_json::from_value(r.input["model"].clone()).ok(),
                id: r.id,
                root_id: r.root_id,
                parent_id: r.parent_id,
                depth: r.depth,
                agent_id: r.agent_id,
                thread_id: r.thread_id,
                title: r.title,
                status: r.status,
                error_code: r.error_code,
                result: r.result,
                input_tokens: n(r.input_tokens),
                output_tokens: n(r.output_tokens),
                cost_musd: r.cost_musd.map(n),
                created_at: r.created_at,
                finished_at: r.finished_at,
            })
            .collect(),
    })
}
