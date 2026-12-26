//! "Finalizar" (design `m3-interface-projetos-e-bots.md` §5.6): a finished worktree
//! becomes a pull request to the repository's default branch.
//!
//! The only commands of the app with network and the owner's logins. They run
//! after the owner's native confirmation, from an empty repository of the app that
//! only borrows the project's objects ([`crate::git::Git::outbox`]): neither the
//! session's configuration nor the project's names a program or an address. The
//! login is the one of `gh`, which answers for GitHub alone.

use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use oly_agents::tools::shell;
use oly_domain::ApiError;
use oly_store::repo::workspaces::{self, WorkspaceRow};

use crate::git::Published;
use crate::grants::visible;
use crate::{Core, store_err};

const TIMEOUT: Duration = Duration::from_secs(180);
pub const MAX_TITLE: usize = 200;
pub const MAX_BODY: usize = 20_000;

/// `owner/repo` of a GitHub address, in the forms git accepts.
fn github_repo(url: &str) -> Option<String> {
    let path = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|p| url.strip_prefix(p))?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    let plain = |s: &str| {
        !s.is_empty()
            && !s.starts_with(['-', '.'])
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    (plain(owner) && plain(repo)).then(|| format!("{owner}/{repo}"))
}

/// The number at the end of `https://github.com/<repo>/pull/<n>`.
fn pull_number(url: &str, repo: &str) -> Option<u32> {
    url.strip_prefix(&format!("https://github.com/{repo}/pull/"))?
        .parse()
        .ok()
}

impl Core {
    fn gh(&self) -> Result<PathBuf, ApiError> {
        match self.gh.get() {
            Some(gh) => Some(gh.clone()),
            None => shell::resolve_program("gh", Path::new("/"), &[]),
        }
        .ok_or_else(|| ApiError::new("gh_not_found"))
    }

    async fn as_owner(
        &self,
        program: &Path,
        args: &[&str],
        cwd: &Path,
        stdin: Option<String>,
    ) -> Result<Output, ApiError> {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        oly_sandbox::run_as_owner(program, &args, cwd, stdin, TIMEOUT)
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "the owner's command did not finish");
                ApiError::new("publish_failed").with_param("detail", e.kind().to_string())
            })
    }

    fn said(&self, code: &str, out: &Output) -> ApiError {
        let text = self.redactor.redact(&String::from_utf8_lossy(&out.stderr));
        let line = text.lines().rfind(|l| !l.trim().is_empty());
        let line: String = line.unwrap_or_default().chars().take(300).collect();
        tracing::warn!(code, detail = %line, "publishing failed");
        ApiError::new(code).with_param("detail", visible(&line))
    }

    /// `workspace.finish`: sends the branch and opens its pull request; from the
    /// second time on, sends the new commits to the same one. Never forces.
    pub async fn workspace_finish(
        &self,
        id: &str,
        title: &str,
        body: &str,
    ) -> Result<WorkspaceRow, ApiError> {
        let title = title.trim();
        if title.is_empty()
            || title.chars().count() > MAX_TITLE
            || title.chars().any(char::is_control)
        {
            return Err(ApiError::new("invalid_params").with_param("field", "title"));
        }
        if body.chars().count() > MAX_BODY {
            return Err(ApiError::new("invalid_params").with_param("field", "body"));
        }
        let w = self.workspace_row(id).await?;
        let Some(branch) = w.branch.clone().filter(|_| w.worktree) else {
            return Err(ApiError::new("invalid_params").with_param("field", "workspace_id"));
        };
        if self.workspace_busy(id).await? {
            return Err(ApiError::new("workspace_busy"));
        }
        let path = self.live_workspace(&w)?;
        let (git, session) = self.session_repo(&w, &path).await?;
        let (_, project) = self.project_repo(&w).await?;
        let base = w.base_sha.as_deref().unwrap_or_default();
        let sha = match self.workspace_publish(&w).await? {
            Some(Published::At(sha)) => sha,
            Some(Published::CheckedOut) => {
                return Err(ApiError::new("branch_checked_out").with_param("branch", &branch));
            }
            Some(Published::Moved) => {
                return Err(ApiError::new("branch_moved").with_param("branch", &branch));
            }
            None => return Err(ApiError::new("nothing_to_publish")),
        };
        // What the owner saw in the panel is the folder as it is: it must be the branch.
        if git.head(&session).await?.as_deref() != Some(&sha) {
            return Err(ApiError::new("branch_elsewhere").with_param("branch", &branch));
        }
        // Read where the agent cannot write, from the very commit that goes out.
        let commits = git.commits(&project, base, &sha).await?;
        if commits.is_empty() {
            return Err(ApiError::new("nothing_to_publish"));
        }
        let shown_max = 10;
        let mut list: String = commits
            .iter()
            .take(shown_max)
            .map(|c| format!("\n• {}", visible(&c.subject)))
            .collect();
        if commits.len() > shown_max {
            list.push_str("\n• …");
        }
        let commits = commits.len();
        let origin = git
            .origin(&project)
            .await?
            .ok_or_else(|| ApiError::new("remote_missing"))?;
        let repo = github_repo(&origin).ok_or_else(|| ApiError::new("remote_not_github"))?;
        let gh = self.gh()?;
        let args = ["auth", "status", "--hostname", "github.com"];
        let tmp = self.tmp()?;
        let auth = self.as_owner(&gh, &args, &tmp.0, None).await?;
        if !auth.status.success() {
            return Err(ApiError::new("gh_logged_out"));
        }
        let shown = visible(&branch);
        self.confirm(
            ("Abrir Pull Request", "Open a pull request"),
            (
                format!("Enviar {commits} commit(s) de \"{shown}\" para github.com/{repo} e abrir o Pull Request \"{}\"?\n{list}", visible(title)),
                format!("Send {commits} commit(s) of \"{shown}\" to github.com/{repo} and open the pull request \"{}\"?\n{list}", visible(title)),
            ),
        )
        .await?;

        let outbox = git.outbox(&project, &tmp.0).await?;
        let git = shell::resolve_program("git", Path::new("/"), &[])
            .ok_or_else(|| ApiError::new("git_not_found"))?;
        // Git gives this line to a shell: a path it could misread is refused.
        let gh_path = gh.to_str().filter(|p| !p.contains(['\'', '\n']));
        let gh_path = gh_path.ok_or_else(|| ApiError::new("gh_not_found"))?;
        let login = format!("credential.helper=!'{gh_path}' auth git-credential");
        let address = match self.github.get() {
            Some(test) => format!("{test}{repo}.git"),
            None => format!("https://github.com/{repo}.git"),
        };
        // The commit the owner confirmed, whatever happens to the branch meanwhile.
        let refspec = format!("{sha}:refs/heads/{branch}");
        let args = [
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "credential.helper=",
            "-c",
            &login,
            "push",
            "--quiet",
            "--no-follow-tags",
            "--",
            &address,
            &refspec,
        ];
        let push = self.as_owner(&git, &args, &outbox, None).await?;
        if !push.status.success() {
            return Err(self.said("push_rejected", &push));
        }

        if let Some(n) = w.pr_number {
            let n = n.to_string();
            let args = [
                "pr", "view", &n, "--repo", &repo, "--json", "state", "--jq", ".state",
            ];
            let open = self.as_owner(&gh, &args, &tmp.0, None).await?;
            if String::from_utf8_lossy(&open.stdout).trim() == "OPEN" {
                self.audit_project("workspace.push", &branch).await?;
                return Ok(w);
            }
        }
        let title = format!("--title={title}");
        let head = format!("--head={branch}");
        let args = [
            "pr",
            "create",
            "--repo",
            &repo,
            &head,
            &title,
            "--body-file",
            "-",
        ];
        let body = Some(body.to_owned());
        let made = self.as_owner(&gh, &args, &tmp.0, body).await?;
        if !made.status.success() {
            return Err(self.said("pull_request_failed", &made));
        }
        let out = String::from_utf8_lossy(&made.stdout);
        let (number, url) = out
            .lines()
            .rev()
            .find_map(|l| Some((pull_number(l.trim(), &repo)?, l.trim().to_owned())))
            .ok_or_else(|| self.said("pull_request_failed", &made))?;
        let i = w.id.clone();
        self.store
            .write(move |tx| workspaces::set_pr(tx, &i, number, &url))
            .await
            .map_err(store_err)?;
        self.audit_project("workspace.pull_request", &branch)
            .await?;
        self.workspace_row(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_github_addresses_count() {
        for url in [
            "https://github.com/dona/site.git",
            "https://github.com/dona/site",
            "git@github.com:dona/site.git",
            "ssh://git@github.com/dona/site/",
        ] {
            assert_eq!(github_repo(url).as_deref(), Some("dona/site"), "{url}");
        }
        for url in [
            "https://gitlab.com/dona/site.git",
            "https://github.com.evil.dev/dona/site",
            "https://github.com/dona",
            "https://github.com/-x/site",
            "https://github.com/dona/site/../x",
            "/home/dona/site",
        ] {
            assert_eq!(github_repo(url), None, "{url}");
        }
        let at = |u| pull_number(u, "dona/site");
        assert_eq!(at("https://github.com/dona/site/pull/12"), Some(12));
        assert_eq!(at("https://github.com/dona/outro/pull/12"), None);
    }
}
