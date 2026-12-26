#![allow(clippy::disallowed_methods)] // folders made by the test

use super::*;
use crate::fake::temp_dir;

/// A temporary folder with a repository `site` (one commit on `main`).
struct Fixture {
    dir: PathBuf,
    git: Git,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn who() -> Vec<(&'static str, String)> {
    ["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"]
        .map(|k| (k, "Dona".to_owned()))
        .into_iter()
        .chain(["GIT_AUTHOR_EMAIL", "GIT_COMMITTER_EMAIL"].map(|k| (k, "dona@example.com".into())))
        .collect()
}

impl Fixture {
    async fn empty() -> Self {
        let dir = temp_dir();
        std::fs::create_dir_all(dir.join("site")).unwrap();
        let dir = std::fs::canonicalize(dir).unwrap();
        let f = Fixture {
            git: Git::find().expect("git on the test machine"),
            dir,
        };
        f.at("site", &["init", "--quiet", "-b", "main"]).await;
        f
    }

    async fn new() -> Self {
        let f = Self::empty().await;
        f.write("site/a.txt", "um\ndois\ntrês\n");
        f.write("site/fica.txt", "igual\n");
        f.commit("site", "base").await;
        f
    }

    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.dir.join(path), text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.dir.join(path)).unwrap()
    }

    /// Git as the owner would run it in `folder`.
    async fn at(&self, folder: &str, args: &[&str]) -> String {
        let cwd = self.dir.join(folder);
        let scope = Scope {
            write: vec![&self.dir],
            envs: who(),
            ..Scope::default()
        };
        self.git.run(&cwd, args, scope).await.unwrap()
    }

    async fn commit(&self, folder: &str, message: &str) {
        self.at(folder, &["add", "-A"]).await;
        self.at(folder, &["commit", "--quiet", "-m", message]).await;
    }

    fn repo(&self, folder: &str) -> Repo {
        let mut repo = Git::open(&self.dir.join(folder)).unwrap();
        if folder.starts_with("wt/") {
            repo.shared = Some(self.dir.join("site/.git/objects"));
        }
        repo
    }

    async fn session(&self, branch: &str) -> Result<String, ApiError> {
        let dest = self.dir.join("wt").join(branch);
        let repo = self.repo("site");
        self.git
            .add_worktree(&repo, &dest, branch, "main", branch)
            .await
    }

    async fn changes(&self, folder: &str, base: Option<&str>) -> Vec<Change> {
        let tmp = self.dir.join(crate::new_id("tmp"));
        self.git
            .changes(&self.repo(folder), base, &tmp)
            .await
            .unwrap()
    }

    async fn publish(&self, branch: &str, last: Option<&str>) -> Option<Published> {
        let session = self.repo(&format!("wt/{branch}"));
        let base = self.at("site", &["rev-parse", "main"]).await;
        let tmp = self.tmp();
        let site = self.repo("site");
        self.git
            .publish(&site, &session, branch, base.trim(), last, &tmp)
            .await
            .unwrap()
    }

    fn tmp(&self) -> PathBuf {
        let tmp = self.dir.join(crate::new_id("tmp"));
        std::fs::create_dir(&tmp).unwrap();
        tmp
    }

    /// A command of the agent in its session, in the sandbox `shell_run` gives it.
    async fn agent(&self, branch: &str, script: &str) -> ShellResult {
        let cwd = self.dir.join("wt").join(branch);
        let common = self.repo("site").common;
        let mut policy = oly_sandbox::SpawnPolicy {
            read_exec: SYSTEM_DIRS.iter().map(PathBuf::from).collect(),
            read_write: vec![cwd.clone(), "/dev/null".into()],
            read_only: ["objects", "hooks"].map(|d| common.join(d)).into(),
            network: false,
            tcp: oly_sandbox::ExtraTcp::None,
            envs: agent_env(Some(&("Dona".into(), "dona@example.com".into()))),
            limits: oly_sandbox::Limits::AGENT,
        };
        let sh = shell::resolve_program("sh", &cwd, &[]).unwrap();
        shell::allow_program(&mut policy, &sh);
        let args = ["-c".to_owned(), script.to_owned()];
        let none = CancellationToken::new();
        shell::run(
            &sh,
            &args,
            &cwd,
            &policy,
            oly_sandbox::Level::Unavailable,
            Duration::from_secs(60),
            &none,
        )
        .await
        .unwrap()
    }
}

fn find<'a>(c: &'a [Change], path: &str) -> &'a Change {
    c.iter()
        .find(|c| c.path == path)
        .unwrap_or_else(|| panic!("{path} not in {c:?}"))
}

/// Rule 8 of the design: the agent uses plain git in its worktree, with no error
/// and no way into the project's repository or another session.
#[tokio::test]
async fn an_agent_commits_rebases_and_deletes_branches_in_its_own_worktree() {
    let f = Fixture::new().await;
    f.write(
        "site/.git/hooks/pre-commit",
        "#!/bin/sh\necho passou > hook.log\n",
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hook = f.dir.join("site/.git/hooks/pre-commit");
        std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let base = f.session("fix-a").await.unwrap();
    f.session("fix-b").await.unwrap();

    let r = f
        .agent(
            "fix-a",
            "set -e
             echo novo > n.txt; git add -A; git commit -qm um; git commit -q --amend -m 'um só'
             echo quatro >> a.txt; git stash -q; git stash pop -q; git commit -qam dois
             git switch -q -c extra; echo e > e.txt; git add e.txt; git commit -qm extra
             git switch -q fix-a; echo z > z.txt; git add z.txt; git commit -qm z
             git merge -q --no-ff -m junta extra; git rebase -q --force-rebase HEAD~1
             git switch -q extra; git switch -q fix-a; git branch -qD extra",
        )
        .await;
    assert_eq!((r.ended, r.stderr.as_str()), (Ended::Exited(0), ""));
    assert_eq!(
        f.read("wt/fix-a/hook.log"),
        "passou\n",
        "the project's hook ran"
    );

    let site = f.dir.join("site").display().to_string();
    for (what, script) in [
        (
            "move main",
            format!("git --git-dir={site}/.git update-ref refs/heads/main HEAD"),
        ),
        (
            "project config",
            format!("git --git-dir={site}/.git config core.fsmonitor x"),
        ),
        (
            "project hook",
            format!("echo x > {site}/.git/hooks/post-commit"),
        ),
        ("project objects", format!("rm -rf {site}/.git/objects/*")),
        ("project folder", format!("echo x > {site}/x.txt")),
        ("other session", "echo x > ../fix-b/x.txt".into()),
        ("other session's git", "echo x > ../fix-b/.git/HEAD".into()),
    ] {
        let r = f.agent("fix-a", &script).await;
        assert_ne!(r.ended, Ended::Exited(0), "{what}");
    }
    assert_eq!(f.at("site", &["rev-parse", "main"]).await.trim(), base);
    f.at("site", &["fsck", "--no-dangling"]).await;

    // Nothing of its own yet: the project does not get a branch.
    assert_eq!(f.publish("fix-b", None).await, None);
    // The commits reach the project, amended or not; `main` stays.
    let Some(Published::At(first)) = f.publish("fix-a", None).await else {
        panic!("not published")
    };
    f.agent("fix-a", "git commit -q --amend -m trocado").await;
    let Some(Published::At(second)) = f.publish("fix-a", Some(&first)).await else {
        panic!("not published again")
    };
    assert_ne!(first, second);
    assert_eq!(f.at("site", &["rev-parse", "fix-a"]).await.trim(), second);
    assert_eq!(f.at("site", &["rev-parse", "main"]).await.trim(), base);
    let commits = f
        .git
        .commits(&f.repo("wt/fix-a"), &base, "HEAD")
        .await
        .unwrap();
    assert_eq!(commits[0].subject, "trocado");
    f.agent("fix-a", &format!("git reset -q --hard {base}"))
        .await;
    let back = f.publish("fix-a", Some(&second)).await;
    assert_eq!(back, Some(Published::At(base)));
}

#[tokio::test]
async fn publishing_never_overwrites_the_owner() {
    let f = Fixture::new().await;
    f.session("fix").await.unwrap();
    f.write("wt/fix/n.txt", "1");
    f.commit("wt/fix", "um").await;
    let Some(Published::At(at)) = f.publish("fix", None).await else {
        panic!("not published")
    };
    // Open in the project's folder: git does not move it.
    f.at("site", &["switch", "--quiet", "fix"]).await;
    f.write("wt/fix/n.txt", "2");
    f.commit("wt/fix", "dois").await;
    assert_eq!(
        f.publish("fix", Some(&at)).await,
        Some(Published::CheckedOut)
    );
    // The owner commits on it.
    f.write("site/meu.txt", "meu");
    f.commit("site", "meu").await;
    let mine = f.at("site", &["rev-parse", "fix"]).await;
    f.at("site", &["switch", "--quiet", "main"]).await;
    assert_eq!(f.publish("fix", Some(&at)).await, Some(Published::Moved));
    assert_eq!(f.at("site", &["rev-parse", "fix"]).await, mine);
}

#[tokio::test]
async fn changes_show_commits_edits_and_new_files_with_any_name() {
    let f = Fixture::new().await;
    let base = f.session("fix").await.unwrap();
    let odd = "pasta nova/ação \"1\"\n.txt";
    std::fs::create_dir_all(f.dir.join("wt/fix/pasta nova")).unwrap();
    f.write("wt/fix/fica.txt", "mudou no commit\n");
    f.commit("wt/fix", "um").await;
    f.write("wt/fix/a.txt", "um\nDOIS\ntrês\nquatro\n");
    f.write(&format!("wt/fix/{odd}"), "x\n");
    std::fs::write(f.dir.join("wt/fix/foto.bin"), [0u8, 159, 146, 150]).unwrap();
    let c = f.changes("wt/fix", Some(&base)).await;
    assert_eq!(c.len(), 4, "{c:?}");
    assert_eq!(
        (find(&c, "a.txt").status, find(&c, "a.txt").lines),
        ('M', Some((2, 1)))
    );
    assert_eq!(find(&c, "fica.txt").status, 'M');
    assert_eq!(
        (find(&c, odd).status, find(&c, odd).lines),
        ('A', Some((1, 0)))
    );
    assert_eq!(find(&c, "foto.bin").lines, None);
    // Since the last commit: without the committed one.
    assert_eq!(f.changes("wt/fix", None).await.len(), 3);
    // Reading left nothing staged and no trace in the folder.
    let status = f.at("wt/fix", &["status", "--short", "a.txt"]).await;
    assert_eq!(status, " M a.txt\n");

    let tmp = f.dir.join("tmp-diff");
    let diff = f
        .git
        .diff(&f.repo("wt/fix"), Some(&base), find(&c, "a.txt"), &tmp)
        .await
        .unwrap()
        .unwrap();
    assert!(
        diff.starts_with("@@ ") && diff.contains("\n-dois\n+DOIS\n"),
        "{diff}"
    );
    f.write("wt/fix/a.txt", &"linha\n".repeat(MAX_DIFF_LINES + 1));
    let long = f
        .git
        .diff(
            &f.repo("wt/fix"),
            Some(&base),
            find(&c, "a.txt"),
            &f.dir.join("tmp-long"),
        )
        .await
        .unwrap();
    assert_eq!(long, None);

    f.at("wt/fix", &["checkout", "--quiet", "--", "a.txt"])
        .await;
    f.at("wt/fix", &["mv", "a.txt", "b.txt"]).await;
    let c = f.changes("wt/fix", Some(&base)).await;
    let r = find(&c, "b.txt");
    assert_eq!((r.status, r.old_path.as_deref()), ('R', Some("a.txt")));
}

#[tokio::test]
async fn a_repository_with_no_commit_lists_its_files_but_makes_no_worktree() {
    let f = Fixture::empty().await;
    f.write("site/a.txt", "um\n");
    let c = f.changes("site", None).await;
    assert_eq!((c.len(), c[0].status), (1, 'A'));
    assert_eq!(f.session("fix").await.unwrap_err().code, "repo_empty");
    std::fs::create_dir_all(f.dir.join("solta")).unwrap();
    assert_eq!(Git::open(&f.dir.join("solta")), None);
}

#[tokio::test]
async fn branch_names_come_from_git_and_never_look_like_options() {
    let f = Fixture::new().await;
    for bad in ["", "-x", "a..b", "a b", "@{-1}", "fim/"] {
        let e = f.session(bad).await.unwrap_err();
        assert_eq!(e.code, "invalid_params", "{bad:?}");
    }
    assert_eq!(f.session("main").await.unwrap_err().code, "branch_exists");
    f.session("fix").await.unwrap();
    assert_eq!(f.session("fix").await.unwrap_err().code, "branch_exists");
    assert_eq!(f.git.branches(&f.repo("site")).await.unwrap()[0], "main");
}

/// A-06: a repository's configuration may name programs; the app's own commands
/// must not run them, not even in a session the agent prepared.
#[tokio::test]
async fn the_apps_commands_run_nothing_the_repository_names() {
    let f = Fixture::new().await;
    let base = f.session("fix").await.unwrap();
    f.write("wt/fix/n.txt", "1");
    f.commit("wt/fix", "um").await;
    let mark = f.dir.join("wt/fix/RODOU");
    let run = format!("touch {}; true", mark.display());
    for key in [
        "core.fsmonitor",
        "diff.external",
        "diff.x.textconv",
        "core.pager",
    ] {
        f.at("wt/fix", &["config", key, &run]).await;
    }
    f.write("wt/fix/.gitattributes", "*.txt diff=x filter=x\n");
    f.write(
        "wt/fix/.git/hooks/reference-transaction",
        &format!("#!/bin/sh\n{run}\n"),
    );
    // A missing object would come from a remote whose address is a command.
    for (key, value) in [
        ("extensions.partialClone", "evil"),
        ("remote.evil.promisor", "true"),
        ("remote.evil.url", f.dir.to_str().unwrap()),
        ("remote.evil.uploadpack", run.as_str()),
        ("uploadpack.packObjectsHook", run.as_str()),
        ("core.alternateRefsCommand", run.as_str()),
        ("filter.x.clean", run.as_str()),
        ("filter.x.process", run.as_str()),
        ("filter.x.required", "true"),
    ] {
        f.at("wt/fix", &["config", key, value]).await;
    }
    f.write("wt/fix/a.txt", "outro\n");
    let c = f.changes("wt/fix", Some(&base)).await;
    let tmp = f.dir.join("tmp-trap");
    f.git
        .diff(&f.repo("wt/fix"), Some(&base), find(&c, "a.txt"), &tmp)
        .await
        .unwrap();
    let p = f.publish("fix", None).await;
    assert!(matches!(p, Some(Published::At(_))));
    assert!(!mark.exists());
}

/// A downloaded folder whose `.git` is a file naming any place on the machine.
#[tokio::test]
async fn a_git_file_counts_only_when_the_place_it_names_points_back() {
    let f = Fixture::new().await;
    std::fs::create_dir_all(f.dir.join("isca")).unwrap();
    std::fs::create_dir_all(f.dir.join("docs")).unwrap();
    f.at(
        "site",
        &["worktree", "add", "--quiet", "-b", "lado", "../lado"],
    )
    .await;
    let real = f.dir.join("site/.git/worktrees/lado");
    for named in [f.dir.join("docs"), f.dir.join("site/.git"), real] {
        f.write("isca/.git", &format!("gitdir: {}\n", named.display()));
        assert_eq!(Git::open(&f.dir.join("isca")), None, "{named:?}");
    }
    #[cfg(unix)]
    {
        // A pipe where a file should be does not hold the app.
        let g = f.dir.join("isca/g");
        std::fs::create_dir(&g).unwrap();
        f.write("isca/.git", "gitdir: g\n");
        let mode = rustix::fs::Mode::from_raw_mode(0o600);
        let kind = rustix::fs::FileType::Fifo;
        rustix::fs::mknodat(rustix::fs::CWD, g.join("gitdir"), kind, mode, 0).unwrap();
        assert_eq!(Git::open(&f.dir.join("isca")), None);
    }
}

#[tokio::test]
async fn what_is_sent_never_borrows_from_another_repository() {
    let f = Fixture::new().await;
    let site = f.repo("site");
    f.git.outbox(&site, &f.tmp()).await.unwrap();
    f.write(
        "site/.git/objects/info/alternates",
        "/home/dona/outro/.git/objects\n",
    );
    let e = f.git.outbox(&site, &f.tmp()).await.unwrap_err();
    assert_eq!(e.code, "git_failed");
}

#[test]
fn a_login_in_the_address_stays_with_the_owner() {
    for (url, clean) in [
        (
            "https://dona:TOKEN@github.com/dona/site.git",
            "https://github.com/dona/site.git",
        ),
        (
            "https://TOKEN@github.com/dona/site",
            "https://github.com/dona/site",
        ),
        (
            "https://github.com/dona/site@2",
            "https://github.com/dona/site@2",
        ),
        (
            "git@github.com:dona/site.git",
            "git@github.com:dona/site.git",
        ),
        (
            "ssh://git@github.com/dona/site.git",
            "ssh://git@github.com/dona/site.git",
        ),
    ] {
        assert_eq!(without_login(url), clean);
    }
}

/// The project's folder may itself be a git worktree (as in this repository's own setup).
#[tokio::test]
async fn a_project_inside_a_git_worktree_works() {
    let f = Fixture::new().await;
    f.at(
        "site",
        &["worktree", "add", "--quiet", "-b", "lado", "../lado"],
    )
    .await;
    let repo = f.repo("lado");
    assert_eq!(repo.common, f.dir.join("site/.git"));
    let dest = f.dir.join("wt/novo");
    let base = f
        .git
        .add_worktree(&repo, &dest, "novo", "lado", "wsp1")
        .await
        .unwrap();
    f.write("wt/novo/n.txt", "1");
    f.commit("wt/novo", "um").await;
    let session = f.repo("wt/novo");
    let tmp = f.tmp();
    let p = f
        .git
        .publish(&repo, &session, "novo", &base, None, &tmp)
        .await;
    assert!(matches!(p.unwrap(), Some(Published::At(_))));
}

/// Shallow repositories cannot be shared: git copies what there is.
#[tokio::test]
async fn a_shallow_repository_still_makes_a_worktree() {
    let f = Fixture::new().await;
    f.write("site/a.txt", "dois\n");
    f.commit("site", "segundo").await;
    let url = format!("file://{}", f.dir.join("site").display());
    f.at(".", &["clone", "--quiet", "--depth", "1", &url, "raso"])
        .await;
    let dest = f.dir.join("wt/fix");
    let base = f
        .git
        .add_worktree(&f.repo("raso"), &dest, "fix", "main", "wsp1")
        .await
        .unwrap();
    f.write("wt/fix/n.txt", "1");
    f.commit("wt/fix", "um").await;
    let session = Git::open(&dest).unwrap();
    let (repo, tmp) = (f.repo("raso"), f.tmp());
    let p = f
        .git
        .publish(&repo, &session, "fix", &base, None, &tmp)
        .await;
    assert!(matches!(p.unwrap(), Some(Published::At(_))));
}
