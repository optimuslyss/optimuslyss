//! Project sessions (design `m3-interface-projetos-e-bots.md` §6): a conversation
//! whose folder is the session's, not the bot's. The folder of a turn comes only
//! from what is stored here ([`Core::turn_folder`]): never from the bot, nor from a
//! parameter of the interface, and it never falls back to another folder.

use std::path::{Path, PathBuf};

use oly_domain::{ApiError, ModelRef};
use oly_store::repo::agents::{self, AgentRow};
use oly_store::repo::projects::{self, ProjectRow};
use oly_store::repo::workspaces::{self, NewBranch, ProjectAccess, WorkspaceRow};
use oly_store::repo::{grants, threads, work_taint};

use crate::agents::{Icon, private_dir, tilde};
use crate::git::{self, Change, Commit, Git, Published, Repo};
use crate::grants::{touches, visible};
use crate::util::new_id;
use crate::{Core, store_err};

/// What a turn may use because it runs in a project's folder.
#[derive(Debug, Clone)]
pub(crate) struct SessionFolder {
    /// Its own branch and `.git`; `false` in the project's own folder.
    pub worktree: bool,
    pub workspace_id: String,
    /// "Confio neste projeto": the folder's content counts as clean.
    pub trusted: bool,
    /// The project has hooks, which a commit runs.
    pub hooks: bool,
    /// More to read, for the sandbox only: the objects the worktree shares.
    pub read: Vec<PathBuf>,
    /// Git's variables ([`git::agent_env`]).
    pub envs: Vec<(String, String)>,
    /// Told to the model after its own instructions.
    pub note: String,
}

/// Where a session works.
#[derive(Debug, Clone)]
pub enum Place {
    /// The project's own folder.
    Root,
    /// A new worktree: its branch, and the local branch it starts from.
    New { branch: String, base: String },
    /// A worktree the app made.
    Existing(String),
}

/// Who answers in a session.
#[derive(Debug, Clone)]
pub enum Who {
    /// A model with no bot; `allow_commands` counts only the first time in a project.
    Model {
        model: ModelRef,
        allow_commands: bool,
    },
    Bot(String),
    /// The project's team, through its coordinator.
    Team,
}

#[derive(Debug, Clone)]
pub struct SessionCreated {
    pub thread_id: String,
    pub agent_id: String,
    pub workspace: WorkspaceRow,
}

/// The project's repository, for the "new session" dialog.
#[derive(Debug, Clone, Default)]
pub struct GitInfo {
    /// Local branches, the checked out one first. Empty: no commit yet.
    pub branches: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ChangesView {
    pub files: Vec<Change>,
    /// How many there are (`files` stops at [`git::MAX_FILES`]).
    pub total: usize,
    pub commits: Vec<Commit>,
    /// Files that differ from the last commit: "Finalizar" leaves them out.
    pub uncommitted: usize,
    /// Worktrees with a commit only.
    pub published: Option<Published>,
}

#[derive(Debug, Clone)]
pub struct AccessView {
    pub trusted: bool,
    /// The project had a session with no bot already.
    pub direct_ready: bool,
    pub direct_exec: bool,
}

/// A temporary folder of the app, removed when it goes out of scope.
pub(crate) struct Tmp(pub PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn not_found(kind: &str) -> ApiError {
    ApiError::new("not_found").with_param("kind", kind)
}

fn missing(path: &str) -> ApiError {
    ApiError::new("workspace_missing").with_param("path", visible(&tilde(path)))
}

/// A folder name out of a branch or project name.
fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') {
                c
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    let s = s.trim_matches(['-', '.']).to_owned();
    if s.is_empty() { "sessao".into() } else { s }
}

impl Core {
    pub(crate) fn worktrees_root(&self) -> PathBuf {
        self.worktrees
            .get_or_init(|| {
                let home = crate::clis::home().unwrap_or_default();
                home.join("optimuslyss").join("worktrees")
            })
            .clone()
    }

    fn git(&self) -> Result<Git, ApiError> {
        Git::find().ok_or_else(|| ApiError::new("git_not_found"))
    }

    /// The repository at `root`, when git is installed and nothing of it is denied:
    /// a `.git` file can point at any folder.
    fn repo_at(&self, root: &Path) -> Option<(Git, Repo)> {
        let git = Git::find()?;
        let repo = Git::open(root)?;
        let deny = self.deny_list();
        let open = !touches(&repo.dir, &deny) && !touches(&repo.common, &deny);
        open.then_some((git, repo))
    }

    pub(crate) async fn project_row(
        &self,
        id: &str,
    ) -> Result<(ProjectRow, ProjectAccess), ApiError> {
        let id = id.to_owned();
        self.store
            .read(move |c| Ok(projects::get(c, &id)?.zip(workspaces::access(c, &id)?)))
            .await
            .map_err(store_err)?
            .ok_or_else(|| not_found("project"))
    }

    pub(crate) async fn workspace_row(&self, id: &str) -> Result<WorkspaceRow, ApiError> {
        let id = id.to_owned();
        self.store
            .read(move |c| workspaces::get(c, &id))
            .await
            .map_err(store_err)?
            .filter(|w| w.removed_at.is_none())
            .ok_or_else(|| not_found("workspace"))
    }

    /// The folder, checked as a granted one is on every use: still there, not a
    /// link, not holding a denied path.
    pub(crate) fn live_workspace(&self, w: &WorkspaceRow) -> Result<PathBuf, ApiError> {
        let path = PathBuf::from(&w.path);
        let ok = w.removed_at.is_none()
            && std::fs::canonicalize(&path).is_ok_and(|real| real == path && real.is_dir())
            && !touches(&path, &self.deny_list());
        ok.then_some(path).ok_or_else(|| missing(&w.path))
    }

    /// The folder a turn runs in, and what comes with it (rules 1, 2, 4 and 7).
    pub(crate) async fn turn_folder(
        &self,
        thread_id: &str,
        agent: &AgentRow,
    ) -> Result<(PathBuf, Option<SessionFolder>), ApiError> {
        let id = thread_id.to_owned();
        let Some(w) = self
            .store
            .read(move |c| workspaces::of_thread(c, &id))
            .await
            .map_err(store_err)?
        else {
            return Ok((PathBuf::from(&agent.workdir), None));
        };
        let path = self.live_workspace(&w)?;
        let (project, access) = self.project_row(&w.project_id).await?;
        let id = project.id.clone();
        let allowed = self
            .store
            .read(move |c| projects::agents_of(c, &id))
            .await
            .map_err(store_err)?;
        // Taking a bot out of the project closes the sessions it already had.
        if !agent.direct && !allowed.contains(&agent.id) {
            return Err(ApiError::new("agent_not_in_project"));
        }
        let mut note = format!(
            "\n\n# This session\nYou work in a folder of the project \"{}\". Read CLAUDE.md, AGENTS.md and README \
             at its top, if they are there, before you start.",
            project.name
        );
        let mut read = Vec::new();
        let mut envs = git::agent_env(None);
        let mut hooks = false;
        if let Some((git, repo)) = self.repo_at(Path::new(&project.root_path)) {
            envs = git::agent_env(git.identity(&repo).await?.as_ref());
            // One inside the repository is the session's own copy.
            let folder = path.join(git.hooks(&repo).await?);
            hooks = git::has_hooks(&folder) || git::has_hooks(&path.join(".git/hooks"));
            if w.worktree {
                read.push(repo.common.join("objects"));
                read.push(repo.common.join("hooks"));
            } else {
                read.push(repo.common);
            }
        }
        if let Some(branch) = &w.branch {
            note.push_str(&format!(
                " It is a git worktree of its own, on the branch \"{branch}\". Commit your work there with git, \
                 in small commits, on this branch. You cannot push: the owner opens the pull request from the app."
            ));
        }
        Ok((
            path,
            Some(SessionFolder {
                worktree: w.worktree,
                workspace_id: w.id,
                trusted: access.trusted,
                hooks,
                read,
                envs,
                note,
            }),
        ))
    }

    /// `workspace.list`: the live folders of a project and its repository.
    pub async fn workspace_list(
        &self,
        project_id: &str,
    ) -> Result<(Vec<WorkspaceRow>, Option<GitInfo>), ApiError> {
        let (project, _) = self.project_row(project_id).await?;
        let id = project_id.to_owned();
        let rows = self
            .store
            .read(move |c| workspaces::list(c, &id))
            .await
            .map_err(store_err)?;
        let info = match self.repo_at(Path::new(&project.root_path)) {
            Some((git, repo)) => Some(GitInfo {
                branches: git.branches(&repo).await?,
            }),
            None => None,
        };
        Ok((rows, info))
    }

    pub(crate) async fn confirm(
        &self,
        title: (&str, &str),
        message: (String, String),
    ) -> Result<(), ApiError> {
        let pt = self.locale().starts_with("pt");
        let (title, message) = if pt {
            (title.0, message.0)
        } else {
            (title.1, message.1)
        };
        if self.host.confirm(title.to_owned(), message).await? {
            Ok(())
        } else {
            Err(ApiError::new("confirmation_cancelled"))
        }
    }

    pub(crate) async fn audit_project(
        &self,
        action: &'static str,
        project: &str,
    ) -> Result<(), ApiError> {
        let (log, name) = (self.audit_log()?, project.to_owned());
        self.store
            .write(move |tx| {
                log.append(
                    tx,
                    &crate::audit::owner(None, action, "permissions", &name, None),
                )
                .map(|_| ())
            })
            .await
            .map_err(store_err)
    }

    /// The project's agent for sessions with no bot, made on first use, after the
    /// owner's native confirmation. The last model chosen is its default.
    async fn direct_agent(
        &self,
        project: &ProjectRow,
        access: &ProjectAccess,
        model: ModelRef,
        exec: bool,
    ) -> Result<String, ApiError> {
        if let Some(id) = access.direct_agent_id.clone() {
            let i = id.clone();
            self.store
                .write(move |tx| agents::set_model(tx, &i, &model))
                .await
                .map_err(store_err)?;
            return Ok(id);
        }
        let (name, folder) = (visible(&project.name), visible(&tilde(&project.root_path)));
        let commands = if exec {
            (
                "\n\n• rodar comandos e fazer commit",
                "\n\n• run commands and commit",
            )
        } else {
            ("", "")
        };
        self.confirm(
            ("Usar modelos neste projeto", "Use models in this project"),
            (
                format!("Os modelos que você escolher vão poder, no projeto \"{name}\":\n\n• ler e alterar {folder} e os worktrees dele{}", commands.0),
                format!("The models you choose will be able to, in the project \"{name}\":\n\n• read and change {folder} and its worktrees{}", commands.1),
            ),
        )
        .await?;
        let id = new_id("agt");
        let work = self.agent_dir(&id).join("work");
        private_dir(&work).map_err(|_| ApiError::new("internal"))?;
        let workdir = std::fs::canonicalize(&work).map_err(|_| ApiError::new("internal"))?;
        let icon = Icon::Preset {
            id: "generalist".into(),
            color: crate::agents::preset_color("generalist").into(),
        };
        let new = agents::NewAgent {
            id: id.clone(),
            name: "Optimuslyss".into(),
            role: None,
            description: None,
            icon_json: serde_json::to_string(&icon).map_err(|_| ApiError::new("internal"))?,
            workdir: workdir.to_string_lossy().into_owned(),
            model: Some(model),
            reasoning: None,
        };
        let (log, project_id, label) =
            (self.audit_log()?, project.id.clone(), project.name.clone());
        self.store
            .write(move |tx| {
                agents::create(tx, &new)?;
                workspaces::set_direct_agent(tx, &project_id, &new.id)?;
                grants::set_exec(tx, &new.id, exec)?;
                let row = crate::audit::owner(
                    Some(&new.id),
                    "project.models_allow",
                    "permissions",
                    &label,
                    Some(serde_json::json!({"exec": exec})),
                );
                log.append(tx, &row).map(|_| ())
            })
            .await
            .map_err(store_err)?;
        Ok(id)
    }

    /// The bot, authorised in the project: the first time, the owner confirms it.
    async fn project_bot(
        &self,
        project: &ProjectRow,
        agent_id: String,
    ) -> Result<String, ApiError> {
        let agent = self.agent_row(&agent_id).await?;
        if agent.direct {
            return Err(not_found("agent"));
        }
        if agent.archived_at.is_some() {
            return Err(ApiError::new("agent_archived"));
        }
        let id = project.id.clone();
        let mut allowed = self
            .store
            .read(move |c| projects::agents_of(c, &id))
            .await
            .map_err(store_err)?;
        if !allowed.contains(&agent_id) {
            allowed.push(agent_id.clone());
            self.project_agents_set(&project.id, allowed).await?;
        }
        Ok(agent_id)
    }

    /// The stored folder of the project itself, made on first use.
    async fn root_workspace(&self, project: &ProjectRow) -> Result<WorkspaceRow, ApiError> {
        let (id, pid, path) = (new_id("wsp"), project.id.clone(), project.root_path.clone());
        self.store
            .write(move |tx| {
                if let Some(w) = workspaces::list(tx, &pid)?
                    .into_iter()
                    .find(|w| !w.worktree)
                {
                    return Ok(w);
                }
                workspaces::insert(tx, &id, &pid, &path, None)?;
                workspaces::get(tx, &id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
            })
            .await
            .map_err(store_err)
    }

    async fn new_worktree(
        &self,
        project: &ProjectRow,
        branch: String,
        base: String,
    ) -> Result<WorkspaceRow, ApiError> {
        let git = self.git()?;
        let (_, repo) = self
            .repo_at(Path::new(&project.root_path))
            .ok_or_else(|| ApiError::new("not_a_repository"))?;
        let id = new_id("wsp");
        let tail = &project.id[project.id.len().saturating_sub(6)..];
        let folder = format!("{}-{}", slug(&project.name), tail.to_ascii_lowercase());
        let dir = self.worktrees_root().join(folder);
        private_dir(&dir).map_err(|_| ApiError::new("internal"))?;
        let dir = std::fs::canonicalize(&dir).map_err(|_| ApiError::new("internal"))?;
        // Two branches may give one folder name (`a/b` and `a-b`).
        let name = slug(&branch);
        let dest = std::iter::once(dir.join(&name))
            .chain((2..100).map(|n| dir.join(format!("{name}-{n}"))))
            .find(|d| std::fs::symlink_metadata(d).is_err())
            .ok_or_else(|| ApiError::new("internal"))?;
        let base_sha = git.add_worktree(&repo, &dest, &branch, &base, &id).await?;
        let new = NewBranch {
            branch,
            base_ref: base,
            base_sha,
        };
        let (i, pid, path) = (id, project.id.clone(), dest.to_string_lossy().into_owned());
        let saved = self
            .store
            .write(move |tx| {
                workspaces::insert(tx, &i, &pid, &path, Some(&new))?;
                workspaces::get(tx, &i)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
            })
            .await
            .map_err(store_err);
        if saved.is_err() {
            let _ = std::fs::remove_dir_all(&dest);
        }
        saved
    }

    /// `session.create`: a conversation with its folder, before the first message.
    pub async fn session_create(
        &self,
        project_id: &str,
        place: Place,
        who: Who,
    ) -> Result<SessionCreated, ApiError> {
        let (project, access) = self.project_row(project_id).await?;
        if project.archived_at.is_some() {
            return Err(ApiError::new("project_archived"));
        }
        let agent_id = match who {
            Who::Model {
                model,
                allow_commands,
            } => {
                self.provider(&model.provider_id).await?;
                self.direct_agent(&project, &access, model, allow_commands)
                    .await?
            }
            Who::Bot(id) => self.project_bot(&project, id).await?,
            Who::Team => {
                let id = project.id.clone();
                let team = self
                    .store
                    .read(move |c| projects::team_of(c, &id))
                    .await
                    .map_err(store_err)?
                    .ok_or_else(|| ApiError::new("project_needs_team"))?;
                self.project_bot(&project, team.coordinator_id).await?
            }
        };
        let workspace = match place {
            Place::Root => self.root_workspace(&project).await?,
            Place::New { branch, base } => self.new_worktree(&project, branch, base).await?,
            Place::Existing(id) => {
                let w = self.workspace_row(&id).await?;
                if w.project_id != project.id {
                    return Err(not_found("workspace"));
                }
                w
            }
        };
        self.live_workspace(&workspace)?;
        let thread_id = new_id("thr");
        let (t, a, p, w) = (
            thread_id.clone(),
            agent_id.clone(),
            project.id,
            workspace.id.clone(),
        );
        self.store
            .write(move |tx| {
                threads::create_in(tx, &t, &a, Some(&p), "app")?;
                workspaces::attach(tx, &t, &w).map(|_| ())
            })
            .await
            .map_err(store_err)?;
        Ok(SessionCreated {
            thread_id,
            agent_id,
            workspace,
        })
    }

    /// A turn of one of its conversations is running or waiting (rule 5).
    pub(crate) async fn workspace_busy(&self, id: &str) -> Result<bool, ApiError> {
        let id = id.to_owned();
        let of = self
            .store
            .read(move |c| workspaces::threads_of(c, &id))
            .await
            .map_err(store_err)?;
        Ok(self.any_turn_in(&of))
    }

    /// The session's repository, with the project's objects when it is a worktree. A
    /// worktree whose `.git` is no longer a folder was tampered with: the app reads
    /// nothing through it.
    pub(crate) async fn session_repo(
        &self,
        w: &WorkspaceRow,
        path: &Path,
    ) -> Result<(Git, Repo), ApiError> {
        let (git, mut repo) = self
            .repo_at(path)
            .ok_or_else(|| ApiError::new("not_a_repository"))?;
        if w.worktree {
            if repo.dir != path.join(".git") {
                return Err(ApiError::new("not_a_repository"));
            }
            repo.shared = Some(self.project_repo(w).await?.1.common.join("objects"));
        }
        Ok((git, repo))
    }

    pub(crate) async fn project_repo(&self, w: &WorkspaceRow) -> Result<(Git, Repo), ApiError> {
        let (project, _) = self.project_row(&w.project_id).await?;
        self.repo_at(Path::new(&project.root_path))
            .ok_or_else(|| ApiError::new("not_a_repository"))
    }

    /// Brings a worktree's branch to the project's repository, if it moved.
    pub(crate) async fn workspace_publish(
        &self,
        w: &WorkspaceRow,
    ) -> Result<Option<Published>, ApiError> {
        let Some(branch) = w.branch.as_deref().filter(|_| w.worktree) else {
            return Ok(None);
        };
        let path = self.live_workspace(w)?;
        let (_, session) = self.session_repo(w, &path).await?;
        let (git, project) = self.project_repo(w).await?;
        let (base, last) = (
            w.base_sha.as_deref().unwrap_or_default(),
            w.published_sha.as_deref(),
        );
        let tmp = self.tmp()?;
        let done = git
            .publish(&project, &session, branch, base, last, &tmp.0)
            .await?;
        if let Some(Published::At(sha)) = &done
            && Some(sha.as_str()) != last
        {
            let (id, sha) = (w.id.clone(), sha.clone());
            self.store
                .write(move |tx| workspaces::set_published(tx, &id, &sha))
                .await
                .map_err(store_err)?;
        }
        Ok(done)
    }

    /// After a turn: the session's commits reach the project. Best effort: the
    /// changes panel tries again and shows why not.
    pub(crate) async fn publish_after_turn(&self, thread_id: &str) {
        let id = thread_id.to_owned();
        let w = self
            .store
            .read(move |c| workspaces::of_thread(c, &id))
            .await;
        if let Ok(Some(w)) = w
            && w.worktree
            && w.removed_at.is_none()
            && let Err(e) = self.workspace_publish(&w).await
        {
            tracing::warn!(code = %e.code, "the session's branch did not reach the project");
        }
    }

    /// The turn of a delegated task in the folder its team shares: one at a time,
    /// in order, so two members never write at once. `None`: cancelled meanwhile.
    pub(crate) async fn folder_turn(
        &self,
        thread_id: &str,
        token: &tokio_util::sync::CancellationToken,
    ) -> Option<Option<tokio::sync::OwnedMutexGuard<()>>> {
        let id = thread_id.to_owned();
        let shared = self
            .store
            .read(move |c| workspaces::shared_by_team(c, &id))
            .await;
        let Ok(Some(folder)) = shared else {
            return Some(None);
        };
        let queue = self
            .folder_turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(folder)
            .or_default()
            .clone();
        tokio::select! {
            guard = queue.lock_owned() => Some(Some(guard)),
            () = token.cancelled() => None,
        }
    }

    pub(crate) fn tmp(&self) -> Result<Tmp, ApiError> {
        let dir = self.data_dir.join("git").join(new_id("tmp"));
        private_dir(&dir).map_err(|_| ApiError::new("internal"))?;
        Ok(Tmp(dir))
    }

    /// `workspace.changes`: what differs from where the session started.
    pub async fn workspace_changes(&self, id: &str) -> Result<ChangesView, ApiError> {
        let w = self.workspace_row(id).await?;
        let path = self.live_workspace(&w)?;
        let (git, repo) = self.session_repo(&w, &path).await?;
        let base = w.base_sha.as_deref();
        let tmp = self.tmp()?;
        let mut files = git.changes(&repo, base, &tmp.0).await?;
        let commits = match base {
            Some(b) => {
                let tip = git.tip(&repo, w.branch.as_deref()).await?;
                git.commits(&repo, b, &tip).await?
            }
            None => vec![],
        };
        let published = if commits.is_empty() || self.workspace_busy(id).await? {
            None
        } else {
            self.workspace_publish(&w).await?
        };
        let total = files.len();
        let uncommitted = match commits.is_empty() {
            true => total,
            false => git.changes(&repo, None, &tmp.0).await?.len(),
        };
        files.truncate(git::MAX_FILES);
        Ok(ChangesView {
            files,
            total,
            commits,
            uncommitted,
            published,
        })
    }

    /// `workspace.diff`: one file of the list; `None` when it is too long to show.
    pub async fn workspace_diff(&self, id: &str, path: &str) -> Result<Option<String>, ApiError> {
        let w = self.workspace_row(id).await?;
        let folder = self.live_workspace(&w)?;
        let (git, repo) = self.session_repo(&w, &folder).await?;
        let base = w.base_sha.as_deref();
        let tmp = self.tmp()?;
        // Only a path git itself lists.
        let change = git
            .changes(&repo, base, &tmp.0)
            .await?
            .into_iter()
            .find(|c| c.path == path)
            .ok_or_else(|| not_found("file"))?;
        git.diff(&repo, base, &change, &tmp.0).await
    }

    /// `workspace.remove`: the folder goes, the branch in the project stays. With
    /// work only the folder has, refuses until the owner says `discard`.
    pub async fn workspace_remove(&self, id: &str, discard: bool) -> Result<(), ApiError> {
        let w = self.workspace_row(id).await?;
        if !w.worktree {
            return Err(ApiError::new("invalid_params").with_param("field", "workspace_id"));
        }
        if self.workspace_busy(id).await? {
            return Err(ApiError::new("workspace_busy"));
        }
        let project = self.project_repo(&w).await.ok();
        if let Ok(path) = self.live_workspace(&w) {
            // A repository too broken to read may still hold work: ask as if it did.
            let work = self.only_here(&w, &path).await;
            let (files, commits) = match &work {
                Ok((f, c)) => (f.to_string(), c.to_string()),
                Err(_) => ("?".into(), "?".into()),
            };
            if !matches!(work, Ok((0, 0))) {
                if !discard {
                    return Err(ApiError::new("workspace_has_work")
                        .with_param("files", files)
                        .with_param("commits", commits));
                }
                let branch = visible(w.branch.as_deref().unwrap_or_default());
                self.confirm(
                    ("Descartar trabalho", "Discard work"),
                    (
                        format!("Apagar de vez o worktree \"{branch}\"?\n\n• arquivos sem commit: {files}\n• commits que não chegaram ao projeto: {commits}"),
                        format!("Delete the worktree \"{branch}\" for good?\n\n• files not committed: {files}\n• commits that did not reach the project: {commits}"),
                    ),
                )
                .await?;
            }
            // Only ever a folder the app made, under its own root.
            let root = std::fs::canonicalize(self.worktrees_root())
                .map_err(|_| ApiError::new("internal"))?;
            if !path.starts_with(&root) || path == root {
                return Err(ApiError::new("internal"));
            }
            tokio::task::spawn_blocking(move || std::fs::remove_dir_all(path))
                .await
                .ok()
                .and_then(Result::ok)
                .ok_or_else(|| ApiError::new("workspace_remove_failed"))?;
        }
        if let Some((git, repo)) = project {
            git.unpin(&repo, &w.id).await;
        }
        let i = w.id.clone();
        self.store
            .write(move |tx| workspaces::set_removed(tx, &i))
            .await
            .map_err(store_err)?;
        self.audit_project("workspace.remove", w.branch.as_deref().unwrap_or_default())
            .await
    }

    /// Files not committed and commits the project's repository does not have.
    async fn only_here(&self, w: &WorkspaceRow, path: &Path) -> Result<(usize, usize), ApiError> {
        let (git, repo) = self.session_repo(w, path).await?;
        let tmp = self.tmp()?;
        let files = git.changes(&repo, None, &tmp.0).await?.len();
        let base = w.base_sha.as_deref().unwrap_or_default();
        let tip = git.tip(&repo, w.branch.as_deref()).await?;
        let commits = git.commits(&repo, base, &tip).await?.len();
        let safe =
            commits == 0 || matches!(self.workspace_publish(w).await?, Some(Published::At(_)));
        Ok((files, if safe { 0 } else { commits }))
    }

    async fn access_view(&self, project_id: &str) -> Result<AccessView, ApiError> {
        let (_, access) = self.project_row(project_id).await?;
        let direct_exec = match &access.direct_agent_id {
            Some(id) => self.agent_row(id).await?.exec_enabled,
            None => false,
        };
        Ok(AccessView {
            trusted: access.trusted,
            direct_ready: access.direct_agent_id.is_some(),
            direct_exec,
        })
    }

    pub async fn project_access_get(&self, project_id: &str) -> Result<AccessView, ApiError> {
        self.access_view(project_id).await
    }

    /// `project.access_set`: widening asks the native dialog first.
    pub async fn project_access_set(
        &self,
        project_id: &str,
        trusted: bool,
        direct_exec: bool,
    ) -> Result<AccessView, ApiError> {
        let (project, access) = self.project_row(project_id).await?;
        let old = self.access_view(project_id).await?;
        let name = visible(&project.name);
        let mut wider = (String::new(), String::new());
        if trusted && !old.trusted {
            wider.0.push_str("\n• o conteúdo da pasta conta como confiável: \"Sempre\" volta a valer depois que ela é lida");
            wider.1.push_str(
                "\n• the folder's content counts as trusted: \"Always\" holds after it is read",
            );
        }
        if direct_exec && !old.direct_exec && old.direct_ready {
            wider
                .0
                .push_str("\n• os modelos podem rodar comandos e fazer commit");
            wider
                .1
                .push_str("\n• the models may run commands and commit");
        }
        if !wider.0.is_empty() {
            self.confirm(
                ("Ampliar permissões", "Widen permissions"),
                (
                    format!("No projeto \"{name}\":\n{}", wider.0),
                    format!("In the project \"{name}\":\n{}", wider.1),
                ),
            )
            .await?;
        }
        let (id, was_trusted) = (project_id.to_owned(), old.trusted);
        self.store
            .write(move |tx| {
                workspaces::set_trusted(tx, &id, trusted)?;
                if trusted && !was_trusted {
                    work_taint::clear_project(tx, &id)?;
                }
                match &access.direct_agent_id {
                    Some(a) => grants::set_exec(tx, a, direct_exec).map(|_| ()),
                    None => Ok(()),
                }
            })
            .await
            .map_err(store_err)?;
        self.audit_project("project.access", &project.name).await?;
        self.access_view(project_id).await
    }
}

#[cfg(test)]
#[path = "workspaces_tests.rs"]
mod tests;
