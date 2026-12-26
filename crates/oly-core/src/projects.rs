//! Projects (PRJ-01; m3-plano §9.1 as changed by the design
//! `m3-interface-projetos-e-bots.md` §6): a folder and the bots the owner
//! authorised in it. No folder grant comes from a project: a session's folder
//! comes from the session (worktrees, migration 0005).

use std::sync::Arc;

use oly_domain::ApiError;
use oly_store::repo::projects::{self, ProjectCounts, ProjectRow};

use crate::grants::FolderInput;
use crate::util::new_id;
use crate::{Core, store_err};

/// Longest project name, in characters.
pub const MAX_NAME: usize = 80;
/// Longest description, in characters.
pub const MAX_DESCRIPTION: usize = 2000;

#[derive(Debug, Clone)]
pub struct ProjectView {
    pub row: ProjectRow,
    pub counts: ProjectCounts,
    /// The bots authorised in it, by name.
    pub agent_ids: Vec<String>,
}

fn invalid(field: &str) -> ApiError {
    ApiError::new("invalid_params").with_param("field", field)
}

fn clean_name(name: &str) -> Result<String, ApiError> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > MAX_NAME || n.chars().any(char::is_control) {
        return Err(invalid("name"));
    }
    Ok(n.to_owned())
}

fn clean_description(d: Option<String>) -> Result<Option<String>, ApiError> {
    let d = d.map(|d| d.trim().to_owned()).filter(|d| !d.is_empty());
    if d.as_ref()
        .is_some_and(|d| d.chars().count() > MAX_DESCRIPTION)
    {
        return Err(invalid("description"));
    }
    Ok(d)
}

fn not_found() -> ApiError {
    ApiError::new("not_found").with_param("kind", "project")
}

impl Core {
    async fn project_view(&self, id: &str) -> Result<ProjectView, ApiError> {
        let id = id.to_owned();
        self.store
            .read(move |c| {
                let Some(row) = projects::get(c, &id)? else {
                    return Ok(None);
                };
                Ok(Some(ProjectView {
                    counts: projects::counts(c, &id)?,
                    agent_ids: projects::agents_of(c, &id)?,
                    row,
                }))
            })
            .await
            .map_err(store_err)?
            .ok_or_else(not_found)
    }

    /// `project.create`: the folder must exist, and never be (or hold) a
    /// denied path: the home folder, `/`, the app's data (same rule as a
    /// granted folder, `project_folder_denied`).
    pub async fn project_create(
        self: &Arc<Self>,
        name: String,
        description: Option<String>,
        root_path: String,
    ) -> Result<ProjectView, ApiError> {
        let name = clean_name(&name)?;
        let description = clean_description(description)?;
        let folder = FolderInput {
            path: root_path,
            read: true,
            write: true,
        };
        let real = self.check_folder(&folder, &self.deny_list()).map_err(|e| {
            if e.code == "path_forbidden" {
                let mut d = ApiError::new("project_folder_denied");
                d.params = e.params;
                d
            } else {
                e
            }
        })?;
        let id = new_id("prj");
        let (i, root) = (id.clone(), real.to_string_lossy().into_owned());
        let log = self.audit_log()?;
        self.store
            .write(move |tx| {
                projects::create(tx, &i, &name, description.as_deref(), &root)?;
                let a = crate::audit::owner(None, "project.create", "permissions", &name, None);
                log.append(tx, &a)?;
                Ok(())
            })
            .await
            .map_err(store_err)?;
        self.project_view(&id).await
    }

    pub async fn project_update(
        &self,
        id: &str,
        name: String,
        description: Option<String>,
    ) -> Result<ProjectView, ApiError> {
        let name = clean_name(&name)?;
        let description = clean_description(description)?;
        let i = id.to_owned();
        let found = self
            .store
            .write(move |tx| projects::update(tx, &i, &name, description.as_deref()))
            .await
            .map_err(store_err)?;
        if !found {
            return Err(not_found());
        }
        self.project_view(id).await
    }

    /// Archives or restores; nothing is deleted.
    pub async fn project_archive(&self, id: &str, archived: bool) -> Result<ProjectView, ApiError> {
        let i = id.to_owned();
        let found = self
            .store
            .write(move |tx| projects::set_archived(tx, &i, archived))
            .await
            .map_err(store_err)?;
        if !found {
            return Err(not_found());
        }
        self.project_view(id).await
    }

    pub async fn project_get(&self, id: &str) -> Result<ProjectView, ApiError> {
        self.project_view(id).await
    }

    /// Active first, then by name; with what waits for the owner (PRJ-02).
    pub async fn project_list(&self) -> Result<Vec<ProjectView>, ApiError> {
        self.store
            .read(|c| {
                projects::list(c)?
                    .into_iter()
                    .map(|row| {
                        Ok(ProjectView {
                            counts: projects::counts(c, &row.id)?,
                            agent_ids: projects::agents_of(c, &row.id)?,
                            row,
                        })
                    })
                    .collect()
            })
            .await
            .map_err(store_err)
    }

    /// `project.agents_set`: the bots the owner authorises in the project.
    /// Each must exist and not be archived. A new one gets to read and change the
    /// project in its sessions, so the native dialog asks first. Audited.
    pub async fn project_agents_set(
        &self,
        id: &str,
        agent_ids: Vec<String>,
    ) -> Result<ProjectView, ApiError> {
        let mut ids = agent_ids;
        ids.sort();
        ids.dedup();
        let project = self.project_view(id).await?;
        let mut new = String::new();
        for a in &ids {
            let row = self.agent_row(a).await.map_err(|_| invalid("agent_ids"))?;
            if row.direct {
                return Err(invalid("agent_ids"));
            }
            if project.agent_ids.contains(a) {
                continue;
            }
            if row.archived_at.is_some() {
                return Err(ApiError::new("agent_archived"));
            }
            new.push_str(&format!("\n• {}", crate::grants::visible(&row.name)));
        }
        if !new.is_empty() {
            let name = crate::grants::visible(&project.row.name);
            let folder = crate::agents::tilde(&project.row.root_path);
            let folder = crate::grants::visible(&folder);
            self.confirm(
                ("Autorizar no projeto", "Allow in the project"),
                (
                    format!("Vão poder ler e alterar {folder} e os worktrees das sessões do projeto \"{name}\":\n{new}"),
                    format!("Will be able to read and change {folder} and the worktrees of the sessions of the project \"{name}\":\n{new}"),
                ),
            )
            .await?;
        }
        let (i, log, name) = (id.to_owned(), self.audit_log()?, project.row.name.clone());
        self.store
            .write(move |tx| {
                let added = projects::set_agents(tx, &i, &ids)?;
                for a in added {
                    let row = crate::audit::owner(
                        Some(&a),
                        "project.agent_add",
                        "permissions",
                        &name,
                        None,
                    );
                    log.append(tx, &row)?;
                }
                Ok(())
            })
            .await
            .map_err(store_err)?;
        self.project_view(id).await
    }
}

impl Core {
    /// `project.timeline`: newest first; the cursor is `<at>|<id>` of the last entry.
    pub async fn project_timeline(
        &self,
        project_id: &str,
        agent_id: Option<String>,
        cursor: Option<String>,
        limit: u32,
    ) -> Result<(Vec<projects::TimelineRow>, Option<String>), ApiError> {
        let p = project_id.to_owned();
        let rows = self
            .store
            .read(move |c| {
                let before = cursor.as_deref().and_then(|s| s.split_once('|'));
                projects::timeline_page(c, &p, agent_id.as_deref(), before, limit)
            })
            .await
            .map_err(store_err)?;
        let next = (rows.len() as u32 == limit)
            .then(|| rows.last().map(|r| format!("{}|{}", r.at, r.id)))
            .flatten();
        Ok((rows, next))
    }

    /// `task.list`: the newest 200 tasks of a project.
    pub async fn task_list(
        &self,
        project_id: &str,
    ) -> Result<Vec<oly_store::repo::tasks::TaskRow>, ApiError> {
        let p = project_id.to_owned();
        self.store
            .read(move |c| oly_store::repo::tasks::list_for_project(c, &p, 200))
            .await
            .map_err(store_err)
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // a test folder
mod tests {
    use crate::fake::{TestCore, temp_dir};

    #[tokio::test]
    async fn a_project_needs_a_real_folder_that_holds_no_denied_path() {
        let t = TestCore::start().await;
        let dir = temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let p = t
            .core
            .project_create(
                " Site ".into(),
                Some("loja".into()),
                dir.to_string_lossy().into_owned(),
            )
            .await
            .unwrap();
        assert_eq!(p.row.name, "Site");
        assert_eq!(t.core.project_list().await.unwrap().len(), 1);
        let home = std::env::var("HOME").unwrap();
        let e = t
            .core
            .project_create("Casa".into(), None, home)
            .await
            .unwrap_err();
        assert_eq!(e.code, "project_folder_denied");
        let e = t
            .core
            .project_create("".into(), None, dir.to_string_lossy().into_owned())
            .await
            .unwrap_err();
        assert_eq!(e.code, "invalid_params");
        let e = t
            .core
            .project_create("X".into(), None, "/nao/existe".into())
            .await
            .unwrap_err();
        assert_eq!(e.code, "path_not_found");
        let a = t.core.agent_list(true).await.unwrap()[0].id.clone();
        let p = t
            .core
            .project_agents_set(&p.row.id, vec![a.clone(), a])
            .await
            .unwrap();
        assert_eq!(p.agent_ids.len(), 1);
        let p = t.core.project_archive(&p.row.id, true).await.unwrap();
        assert!(p.row.archived_at.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }
}
