//! Git for project sessions (design `m3-interface-projetos-e-bots.md` §6.3).
//!
//! A worktree is a light clone (`git clone --shared`) with its own `.git`: the
//! agent commits, rebases and deletes branches there with plain `git`, and the
//! project's repository stays out of its reach. The app brings the session's
//! branch to the project ([`Git::publish`]).
//!
//! Every command here runs in `oly_sandbox`, without network, and sees only the
//! folders it needs: the configuration of a repository can run programs (A-06),
//! and the one inside a session is the agent's to write. Hooks, `fsmonitor`,
//! external diffs and `textconv` are off as well.

use std::path::{Path, PathBuf};
use std::time::Duration;

use oly_agents::tools::shell::{self, Ended, ShellResult};
use oly_domain::ApiError;
use tokio_util::sync::CancellationToken;

use crate::agents::private_dir;
use crate::tool_host::SYSTEM_DIRS;

const TIMEOUT: Duration = Duration::from_secs(120);
/// Files listed in the changes panel; the count says how many there are.
pub const MAX_FILES: usize = 500;
/// Lines of one file's diff; past that the panel shows only the counts.
pub const MAX_DIFF_LINES: usize = 2_000;
const MAX_COMMITS: &str = "-n100";
/// A repository with no commit yet is compared with nothing.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Where the app pins what a session was made from, so the project's `gc` keeps it.
const PIN: &str = "refs/optimuslyss/";

/// A repository whose top folder is the project's.
#[derive(Debug, Clone, PartialEq)]
pub struct Repo {
    pub root: PathBuf,
    /// Its own `.git` (`…/.git/worktrees/x` when the folder is a git worktree).
    pub dir: PathBuf,
    /// The `.git` that holds objects, branches and configuration.
    pub common: PathBuf,
    /// The project's objects, which a worktree uses: without them a session does not
    /// even see its own last commit.
    pub shared: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub path: String,
    /// The former path of a renamed file.
    pub old_path: Option<String>,
    /// `A`, `M`, `D`, `R` or `T`.
    pub status: char,
    /// `None`: a binary file.
    pub lines: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
}

/// What became of the session's branch in the project's repository.
#[derive(Debug, Clone, PartialEq)]
pub enum Published {
    /// It is at this commit.
    At(String),
    /// Someone else moved it: nothing was overwritten.
    Moved,
    /// It is checked out in the project's folder, which git does not touch.
    CheckedOut,
}

pub struct Git {
    exe: PathBuf,
}

/// Variables that make plain `git` work in an agent's sandbox: the owner's
/// configuration stays out of its reach, so their name comes from here, and there
/// are no keys to sign with, no editor and no terminal.
pub fn agent_env(identity: Option<&(String, String)>) -> Vec<(String, String)> {
    let config = [
        // A folder shaped like a bare repository is not one, unless named.
        ("safe.bareRepository", "explicit"),
        ("core.excludesFile", "/dev/null"),
        ("core.attributesFile", "/dev/null"),
        ("commit.gpgSign", "false"),
        ("tag.gpgSign", "false"),
        // They go to the background with `setsid`, which the sandbox denies.
        ("gc.auto", "0"),
        ("maintenance.auto", "false"),
    ];
    let mut envs: Vec<(String, String)> = [
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_EDITOR", "true"),
        ("GIT_PAGER", "cat"),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .into();
    envs.push(("GIT_CONFIG_COUNT".into(), config.len().to_string()));
    for (i, (k, v)) in config.into_iter().enumerate() {
        envs.push((format!("GIT_CONFIG_KEY_{i}"), k.into()));
        envs.push((format!("GIT_CONFIG_VALUE_{i}"), v.into()));
    }
    if let Some((name, email)) = identity {
        for who in ["AUTHOR", "COMMITTER"] {
            envs.push((format!("GIT_{who}_NAME"), name.clone()));
            envs.push((format!("GIT_{who}_EMAIL"), email.clone()));
        }
    }
    envs
}

/// The variables of a `git add` or `git commit` that needs no card: this repository
/// and no other, and nothing the agent could have written runs (hooks, `fsmonitor`).
pub fn plain_commit_env(root: &Path) -> Vec<(String, String)> {
    let mut envs = agent_env(None);
    let dir = |p: PathBuf| p.to_string_lossy().into_owned();
    envs.push(("GIT_DIR".into(), dir(root.join(".git"))));
    envs.push(("GIT_WORK_TREE".into(), dir(root.to_owned())));
    let count = envs
        .iter()
        .find(|(k, _)| k == "GIT_CONFIG_COUNT")
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or_default();
    let more = [("core.hooksPath", "/dev/null"), ("core.fsmonitor", "false")];
    for (i, (k, v)) in (count..).zip(more) {
        envs.push((format!("GIT_CONFIG_KEY_{i}"), k.into()));
        envs.push((format!("GIT_CONFIG_VALUE_{i}"), v.into()));
    }
    envs.retain(|(k, _)| k != "GIT_CONFIG_COUNT");
    envs.push(("GIT_CONFIG_COUNT".into(), (count + more.len()).to_string()));
    envs
}

/// A short text file of a repository, read without following a link or waiting on
/// a pipe left in its place.
fn small_file(path: &Path) -> Option<String> {
    use std::io::Read;
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    #[cfg(unix)]
    let file = {
        use rustix::fs::{Mode, OFlags, open};
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        std::fs::File::from(open(path, flags, Mode::empty()).ok()?)
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    file.metadata().ok().filter(std::fs::Metadata::is_file)?;
    file.take(4096).read_to_string(&mut text).ok()?;
    Some(text)
}

/// `url` without a user or a token: what a session (and the model) may read.
fn without_login(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme @ ("http" | "https"), rest)) => {
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            let host = host.rsplit('@').next().unwrap_or(host);
            format!("{scheme}://{host}/{path}")
        }
        _ => url.to_owned(),
    }
}

fn failed(r: &ShellResult) -> ApiError {
    // Git may warn before it says what went wrong.
    let said = |p: &str| r.stderr.lines().find(|l| l.starts_with(p));
    let line = said("fatal:")
        .or_else(|| said("error:"))
        .or_else(|| r.stderr.lines().next());
    tracing::warn!(ended = ?r.ended, stderr = %line.unwrap_or_default(), "git failed");
    ApiError::new("git_failed").with_param(
        "detail",
        crate::grants::visible(
            &line
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect::<String>(),
        ),
    )
}

fn text(p: &Path) -> Result<&str, ApiError> {
    p.to_str()
        .ok_or_else(|| ApiError::new("invalid_params").with_param("field", "path"))
}

/// What one command may touch and which variables it gets.
#[derive(Default)]
struct Scope<'a> {
    write: Vec<&'a Path>,
    read: Vec<&'a Path>,
    envs: Vec<(&'static str, String)>,
    /// Settings that win over the repository's, by names it chose
    /// (`GIT_CONFIG_COUNT` in `envs` says how many).
    config: Vec<(&'a str, &'static str)>,
    /// The owner's own git configuration (`user.name`): only to read it.
    owner_config: bool,
}

impl Git {
    /// `None` when there is no `git` on this machine.
    pub fn find() -> Option<Git> {
        shell::resolve_program("git", Path::new("/"), &[]).map(|exe| Git { exe })
    }

    async fn try_run(
        &self,
        cwd: &Path,
        args: &[&str],
        scope: Scope<'_>,
    ) -> Result<ShellResult, ApiError> {
        let own = |v: Vec<&Path>| v.into_iter().map(Path::to_owned).collect::<Vec<_>>();
        let mut read_write = own(scope.write);
        read_write.push("/dev/null".into());
        let mut envs: Vec<(String, String)> = [
            ("LC_ALL", "C"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_OPTIONAL_LOCKS", "0"),
            // Never fetches a missing object from a remote a repository names.
            ("GIT_NO_LAZY_FETCH", "1"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .into();
        if !scope.owner_config {
            envs.push(("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()));
        }
        envs.extend(scope.envs.into_iter().map(|(k, v)| (k.to_owned(), v)));
        for (i, (k, v)) in scope.config.into_iter().enumerate() {
            envs.push((format!("GIT_CONFIG_KEY_{i}"), k.to_owned()));
            envs.push((format!("GIT_CONFIG_VALUE_{i}"), v.to_owned()));
        }
        let mut policy = oly_sandbox::SpawnPolicy {
            read_exec: SYSTEM_DIRS.iter().map(PathBuf::from).collect(),
            read_write,
            read_only: own(scope.read),
            network: false,
            tcp: oly_sandbox::ExtraTcp::None,
            envs,
            // Git maps whole packs: an address-space cap breaks big repositories.
            limits: oly_sandbox::Limits::CLI,
        };
        shell::allow_program(&mut policy, &self.exe);
        let all: Vec<String> = [
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "-c",
            "core.quotePath=false",
            "-c",
            "safe.bareRepository=explicit",
            "-c",
            "core.excludesFile=/dev/null",
            "-c",
            "core.attributesFile=/dev/null",
            "--literal-pathspecs",
        ]
        .iter()
        .chain(args)
        .map(|a| (*a).to_owned())
        .collect();
        shell::run(
            &self.exe,
            &all,
            cwd,
            &policy,
            oly_sandbox::Level::Unavailable,
            TIMEOUT,
            &CancellationToken::new(),
        )
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "git did not start");
            ApiError::new("git_failed").with_param("detail", "spawn")
        })
    }

    async fn run(&self, cwd: &Path, args: &[&str], scope: Scope<'_>) -> Result<String, ApiError> {
        let r = self.try_run(cwd, args, scope).await?;
        if r.ended != Ended::Exited(0) {
            return Err(failed(&r));
        }
        Ok(r.stdout)
    }

    /// `None` when `root` is not the top of a repository. A `.git` file (a git
    /// worktree) counts only when the place it names points back at `root`: otherwise
    /// a downloaded folder could name any other one. The caller also checks `dir` and
    /// `common` against the deny list.
    pub fn open(root: &Path) -> Option<Repo> {
        let git = root.join(".git");
        if std::fs::symlink_metadata(&git).ok()?.is_dir() {
            return Some(Repo {
                root: root.to_owned(),
                dir: git.clone(),
                common: git,
                shared: None,
            });
        }
        let real = |base: &Path, p: &str| std::fs::canonicalize(base.join(p.trim())).ok();
        let dir = real(root, small_file(&git)?.strip_prefix("gitdir:")?)?;
        let back = real(&dir, &small_file(&dir.join("gitdir"))?)?;
        if back != std::fs::canonicalize(&git).ok()? {
            return None;
        }
        let common = real(&dir, &small_file(&dir.join("commondir"))?)?;
        Some(Repo {
            root: root.to_owned(),
            dir,
            common,
            shared: None,
        })
    }

    fn reads(repo: &Repo) -> Scope<'_> {
        Scope {
            read: [&repo.root, &repo.dir, &repo.common]
                .into_iter()
                .chain(&repo.shared)
                .map(PathBuf::as_path)
                .collect(),
            ..Scope::default()
        }
    }

    /// The commit of a local branch, or of `HEAD`.
    async fn commit_of(&self, repo: &Repo, name: &str) -> Result<Option<String>, ApiError> {
        let spec = format!("{name}^{{commit}}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &spec,
        ];
        let r = self.try_run(&repo.root, &args, Self::reads(repo)).await?;
        Ok((r.ended == Ended::Exited(0)).then(|| r.stdout.trim().to_owned()))
    }

    pub async fn head(&self, repo: &Repo) -> Result<Option<String>, ApiError> {
        self.commit_of(repo, "HEAD").await
    }

    /// Where a session's work is: its branch, which is what goes out, or `HEAD` when
    /// the agent renamed or deleted it.
    pub async fn tip(&self, repo: &Repo, branch: Option<&str>) -> Result<String, ApiError> {
        if let Some(b) = branch
            && let Some(sha) = self.commit_of(repo, &format!("refs/heads/{b}")).await?
        {
            return Ok(sha);
        }
        Ok("HEAD".to_owned())
    }

    /// Local branches, the checked out one first.
    pub async fn branches(&self, repo: &Repo) -> Result<Vec<String>, ApiError> {
        let args = [
            "for-each-ref",
            "--format=%(HEAD)%(refname:lstrip=2)",
            "--sort=-committerdate",
            "refs/heads",
        ];
        let out = self.run(&repo.root, &args, Self::reads(repo)).await?;
        let mut names: Vec<(bool, String)> = out
            .lines()
            .filter_map(|l| {
                let (mark, name) = l.split_at_checked(1)?;
                Some((mark != "*", name.to_owned()))
            })
            .collect();
        names.sort_by_key(|(other, _)| *other);
        Ok(names.into_iter().map(|(_, n)| n).collect())
    }

    /// The owner's `user.name` and `user.email` as git reads them in this repository.
    pub async fn identity(&self, repo: &Repo) -> Result<Option<(String, String)>, ApiError> {
        let home = crate::clis::home().unwrap_or_default();
        let files = [home.join(".gitconfig"), home.join(".config").join("git")];
        let mut got = [String::new(), String::new()];
        for (key, out) in ["user.name", "user.email"].iter().zip(&mut got) {
            let mut scope = Self::reads(repo);
            scope.owner_config = true;
            scope
                .read
                .extend(files.iter().filter(|f| f.exists()).map(PathBuf::as_path));
            let r = self
                .try_run(&repo.root, &["config", "--get", key], scope)
                .await?;
            *out = r.stdout.trim().to_owned();
        }
        let [name, email] = got;
        Ok((!name.is_empty() && !email.is_empty()).then_some((name, email)))
    }

    /// The address `origin` pushes to, if any.
    pub async fn origin(&self, repo: &Repo) -> Result<Option<String>, ApiError> {
        let args = ["config", "--get", "remote.origin.url"];
        let r = self.try_run(&repo.root, &args, Self::reads(repo)).await?;
        let url = r.stdout.trim();
        Ok((!url.is_empty()).then(|| without_login(url)))
    }

    /// Where the project keeps its hooks: `core.hooksPath` when it is a folder of the
    /// repository (it is the session's own copy then), else `.git/hooks`.
    pub async fn hooks(&self, repo: &Repo) -> Result<PathBuf, ApiError> {
        let args = ["config", "--local", "--get", "core.hooksPath"];
        let r = self.try_run(&repo.root, &args, Self::reads(repo)).await?;
        let named = PathBuf::from(r.stdout.trim());
        let inside = !named.as_os_str().is_empty()
            && named
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
        Ok(if inside {
            named
        } else {
            repo.common.join("hooks")
        })
    }

    /// A session's folder: a light clone at `dest` on the new `branch`, from the
    /// local branch `base`. Returns the commit it starts from. Leaves nothing behind
    /// when it fails.
    pub async fn add_worktree(
        &self,
        repo: &Repo,
        dest: &Path,
        branch: &str,
        base: &str,
        pin: &str,
    ) -> Result<String, ApiError> {
        let field = |f: &str| ApiError::new("invalid_params").with_param("field", f);
        let args = ["check-ref-format", "--branch", branch];
        let ok = self.try_run(&repo.root, &args, Self::reads(repo)).await?;
        // `--branch` also expands `@{-1}`: only a name that stays itself will do.
        if branch.starts_with('-') || ok.ended != Ended::Exited(0) || ok.stdout.trim() != branch {
            return Err(field("branch"));
        }
        if self.head(repo).await?.is_none() {
            return Err(ApiError::new("repo_empty"));
        }
        let base_sha = self
            .commit_of(repo, &format!("refs/heads/{base}"))
            .await?
            .ok_or_else(|| field("base"))?;
        let name = format!("refs/heads/{branch}");
        if self.commit_of(repo, &name).await?.is_some() {
            return Err(ApiError::new("branch_exists").with_param("branch", branch));
        }
        let parent = dest.parent().ok_or_else(|| field("branch"))?;
        private_dir(parent).map_err(|_| ApiError::new("internal"))?;
        if std::fs::symlink_metadata(dest).is_ok() {
            return Err(ApiError::new("branch_exists").with_param("branch", branch));
        }
        let made = self
            .clone_into(repo, dest, parent, branch, &base_sha, pin)
            .await;
        if made.is_err() {
            let _ = std::fs::remove_dir_all(dest);
        }
        made.map(|()| base_sha)
    }

    async fn clone_into(
        &self,
        repo: &Repo,
        dest: &Path,
        parent: &Path,
        branch: &str,
        base_sha: &str,
        pin: &str,
    ) -> Result<(), ApiError> {
        let args = [
            "clone",
            "--quiet",
            "--shared",
            "--no-checkout",
            "--",
            text(&repo.root)?,
            text(dest)?,
        ];
        let mut scope = Self::reads(repo);
        scope.write.push(parent);
        self.run(parent, &args, scope).await?;
        let inside = || Scope {
            write: vec![dest],
            read: vec![&repo.common],
            ..Scope::default()
        };
        match self.origin(repo).await? {
            Some(url) => {
                let args = ["remote", "set-url", "--", "origin", &url];
                self.run(dest, &args, inside()).await?
            }
            None => {
                self.run(dest, &["remote", "remove", "origin"], inside())
                    .await?
            }
        };
        let args = ["switch", "--quiet", "--no-track", "-c", branch, base_sha];
        self.run(dest, &args, inside()).await?;
        // The project's hooks, by reference: a copy would bring in whatever a link
        // put in their place.
        let hooks = self.hooks(repo).await?;
        let args = ["config", "core.hooksPath", text(&hooks)?];
        self.run(dest, &args, inside()).await?;
        let mut scope = Self::reads(repo);
        scope.write.push(&repo.common);
        let pin = format!("{PIN}{pin}");
        self.run(&repo.root, &["update-ref", &pin, base_sha], scope)
            .await
            .map(|_| ())
    }

    /// Drops the pin of a removed session. Best effort: a leftover pin only keeps commits.
    pub async fn unpin(&self, repo: &Repo, pin: &str) {
        let mut scope = Self::reads(repo);
        scope.write.push(&repo.common);
        let pin = format!("{PIN}{pin}");
        let _ = self
            .run(&repo.root, &["update-ref", "-d", &pin], scope)
            .await;
    }

    /// Runs `args` over the folder as it is now, new files included, without
    /// writing in it: index and objects go to `tmp`.
    // shortcut: a fresh index has no stat cache, so git hashes every tracked file;
    // keep one index per workspace if a big repository makes the panel slow.
    async fn over_folder(
        &self,
        repo: &Repo,
        tmp: &Path,
        args: &[&str],
    ) -> Result<String, ApiError> {
        private_dir(&tmp.join("objects")).map_err(|_| ApiError::new("internal"))?;
        // A filter is a program the repository names. Turned off by name: there is no
        // switch for all. An LFS file shows as its pointer.
        let args_f = [
            "config",
            "--name-only",
            "-z",
            "--get-regexp",
            r"^filter\..*\.(clean|smudge|process|required)$",
        ];
        let named = self
            .try_run(&repo.root, &args_f, Self::reads(repo))
            .await?
            .stdout;
        let filters: Vec<&str> = named.split('\0').filter(|k| !k.is_empty()).collect();
        let scope = || {
            let mut s = Self::reads(repo);
            s.write.push(tmp);
            s.envs = vec![
                ("GIT_INDEX_FILE", tmp.join("index").display().to_string()),
                (
                    "GIT_OBJECT_DIRECTORY",
                    tmp.join("objects").display().to_string(),
                ),
                (
                    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                    repo.common.join("objects").display().to_string(),
                ),
                ("GIT_CONFIG_COUNT", filters.len().to_string()),
            ];
            s.config = filters
                .iter()
                .map(|k| {
                    (
                        *k,
                        if k.ends_with(".required") {
                            "false"
                        } else {
                            ""
                        },
                    )
                })
                .collect();
            s
        };
        if !tmp.join("index").exists() {
            let tree = match self.head(repo).await? {
                Some(_) => "HEAD",
                None => "--empty",
            };
            self.run(&repo.root, &["read-tree", tree], scope()).await?;
            self.run(&repo.root, &["add", "--intent-to-add", "--", "."], scope())
                .await?;
        }
        self.run(&repo.root, args, scope()).await
    }

    /// Everything that differs from `base` (`None`: the last commit): commits of the
    /// session, changes not committed and new files.
    pub async fn changes(
        &self,
        repo: &Repo,
        base: Option<&str>,
        tmp: &Path,
    ) -> Result<Vec<Change>, ApiError> {
        let base = self.base(repo, base).await?;
        let args = [
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--raw",
            "--numstat",
            "-z",
            &base,
            "--",
        ];
        let out = self.over_folder(repo, tmp, &args).await?;
        Ok(parse_changes(&out))
    }

    async fn base(&self, repo: &Repo, base: Option<&str>) -> Result<String, ApiError> {
        Ok(match base {
            Some(b) => b.to_owned(),
            None => self
                .head(repo)
                .await?
                .unwrap_or_else(|| EMPTY_TREE.to_owned()),
        })
    }

    /// The unified diff of one listed file; `None` when it is too long.
    pub async fn diff(
        &self,
        repo: &Repo,
        base: Option<&str>,
        change: &Change,
        tmp: &Path,
    ) -> Result<Option<String>, ApiError> {
        let base = self.base(repo, base).await?;
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--find-renames",
            &base,
            "--",
        ];
        args.extend(change.old_path.as_deref());
        args.push(&change.path);
        let out = self.over_folder(repo, tmp, &args).await?;
        // Up to the first hunk it is only the header git repeats from the list.
        let body = match out.find("\n@@") {
            Some(at) => &out[at + 1..],
            None => "",
        };
        Ok((body.lines().count() <= MAX_DIFF_LINES).then(|| body.to_owned()))
    }

    /// The commits of `tip` since `base`, newest first.
    pub async fn commits(
        &self,
        repo: &Repo,
        base: &str,
        tip: &str,
    ) -> Result<Vec<Commit>, ApiError> {
        let range = format!("{base}..{tip}");
        let args = ["log", MAX_COMMITS, "--format=%H %s", &range, "--"];
        let out = self.run(&repo.root, &args, Self::reads(repo)).await?;
        Ok(out
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(sha, subject)| Commit {
                sha: sha.to_owned(),
                subject: subject.to_owned(),
            })
            .collect())
    }

    /// Brings the session's branch to the project's repository. Overwrites it only
    /// where the app itself left it (`last`), so an amend or a rebase of the agent
    /// goes through and a commit of the owner is never lost. `None`: nothing to bring.
    ///
    /// In two steps, through a file in `tmp`: git reads the session (whose
    /// configuration is the agent's) where the project cannot be written, and writes
    /// the project without reading the session.
    pub async fn publish(
        &self,
        project: &Repo,
        session: &Repo,
        branch: &str,
        base: &str,
        last: Option<&str>,
        tmp: &Path,
    ) -> Result<Option<Published>, ApiError> {
        let name = format!("refs/heads/{branch}");
        let args = ["rev-parse", "--verify", "--quiet", &name];
        let r = self
            .try_run(&session.root, &args, Self::reads(session))
            .await?;
        if r.ended != Ended::Exited(0) {
            return Ok(None); // the agent deleted or renamed it
        }
        let new = r.stdout.trim().to_owned();
        if new == base && last.is_none() {
            return Ok(None);
        }
        let now = self.commit_of(project, &name).await?;
        if now.as_deref() == Some(&new) {
            return Ok(Some(Published::At(new)));
        }
        if now.as_deref() != last {
            return Ok(Some(Published::Moved));
        }
        let file = tmp.join("branch.bundle");
        let mut scope = Self::reads(session);
        scope.write.push(tmp);
        let not_base = format!("^{base}");
        let mut args = vec!["bundle", "create", "--quiet", text(&file)?, &name];
        // Back at the base after all: a bundle cannot be empty, so it takes it all.
        if new != base {
            args.push(&not_base);
        }
        self.run(&session.root, &args, scope).await?;
        let mut scope = Self::reads(project);
        scope.read.push(&file);
        scope.write.push(&project.common);
        let refspec = format!("+{name}:{name}");
        let args = [
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--no-recurse-submodules",
            "--",
            text(&file)?,
            &refspec,
        ];
        let r = self.try_run(&project.root, &args, scope).await?;
        if r.ended != Ended::Exited(0) {
            // Git refuses to move a branch that is checked out somewhere.
            if r.stderr.contains("checked out at") {
                return Ok(Some(Published::CheckedOut));
            }
            return Err(failed(&r));
        }
        Ok(Some(Published::At(new)))
    }

    /// A bare repository in `tmp` that only borrows the project's objects: what the
    /// owner's login pushes from, so no configuration of the project takes part.
    pub async fn outbox(&self, project: &Repo, tmp: &Path) -> Result<PathBuf, ApiError> {
        // Git follows a chain of borrowed objects, and the push is outside the sandbox:
        // a downloaded project could borrow from any repository of the owner.
        let borrowed = project.common.join("objects/info/alternates");
        if std::fs::symlink_metadata(&borrowed).is_ok() {
            return Err(ApiError::new("git_failed").with_param("detail", "objects/info/alternates"));
        }
        let dir = tmp.join("outbox.git");
        let args = ["init", "--quiet", "--bare", "--", text(&dir)?];
        let scope = Scope {
            write: vec![tmp],
            ..Scope::default()
        };
        self.run(tmp, &args, scope).await?;
        let objects = format!("{}\n", text(&project.common.join("objects"))?);
        std::fs::write(dir.join("objects").join("info").join("alternates"), objects)
            .map_err(|_| ApiError::new("internal"))?;
        Ok(dir)
    }
}

/// Some hook would run in `folder`: a file that is not one of git's samples.
pub fn has_hooks(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let sample = e.file_name().to_string_lossy().ends_with(".sample");
            !sample && e.file_type().is_ok_and(|t| !t.is_dir())
        })
    })
}

/// `git diff --raw --numstat -z`: the raw records, then the counts of the same files.
fn parse_changes(out: &str) -> Vec<Change> {
    let mut changes: Vec<Change> = Vec::new();
    let mut tokens = out.split('\0');
    while let Some(t) = tokens.next() {
        if let Some(raw) = t.strip_prefix(':') {
            let status = raw
                .rsplit(' ')
                .next()
                .and_then(|s| s.chars().next())
                .unwrap_or('M');
            let Some(first) = tokens.next() else { break };
            let (old_path, path) = if matches!(status, 'R' | 'C') {
                let Some(new) = tokens.next() else { break };
                (Some(first.to_owned()), new.to_owned())
            } else {
                (None, first.to_owned())
            };
            changes.push(Change {
                path,
                old_path,
                status: if status == 'C' { 'A' } else { status },
                lines: None,
            });
        } else if let [added, removed, path] = t.splitn(3, '\t').collect::<Vec<_>>()[..] {
            // A rename leaves the path empty and gives both after it.
            let path = if path.is_empty() {
                tokens.next();
                tokens.next().unwrap_or_default()
            } else {
                path
            };
            if let Some(c) = changes.iter_mut().find(|c| c.path == path) {
                c.lines = added.parse().ok().zip(removed.parse().ok());
            }
        }
    }
    changes
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
