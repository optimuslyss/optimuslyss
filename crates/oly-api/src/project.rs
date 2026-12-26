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
