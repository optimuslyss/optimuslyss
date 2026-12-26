#![allow(clippy::disallowed_methods)] // folders made by the test

use std::time::Duration;

use oly_domain::events::{TaskStatus, ToolStatus};
use oly_domain::policy::{ApprovalStatus, IsolationLevel};
use oly_providers::{FinishReason, ProviderEvent, ToolCall};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::fake::{Step, TestCore, temp_dir};

/// A core with a local model and a project `Site`: a repository with one commit.
struct Site {
    t: TestCore,
    dir: PathBuf,
    project: String,
    model: ModelRef,
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Runs a script as the owner would in a terminal.
async fn owner(cwd: &Path, script: &str) -> String {
    let vars = "export GIT_AUTHOR_NAME=Dona GIT_AUTHOR_EMAIL=d@e GIT_COMMITTER_NAME=Dona \
                GIT_COMMITTER_EMAIL=d@e GIT_CONFIG_GLOBAL=/dev/null;";
    let args = ["-ec".to_owned(), format!("{vars}\n{script}")];
    let out = oly_sandbox::run_as_owner(
        Path::new("/bin/sh"),
        &args,
        cwd,
        None,
        Duration::from_secs(30),
    )
    .await
    .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

impl Site {
    async fn new() -> Self {
        let t = TestCore::start().await;
        let dir = temp_dir();
        std::fs::create_dir_all(dir.join("site")).unwrap();
        let dir = std::fs::canonicalize(dir).unwrap();
        t.core.worktrees.set(dir.join("wt")).unwrap();
        let site = dir.join("site");
        std::fs::write(site.join("a.txt"), "um\n").unwrap();
        owner(
            &site,
            "git init -q -b main; git config user.name Dona; git config user.email d@e
             git add .; git commit -qm base",
        )
        .await;
        let row = t
            .core
            .project_create("Site".into(), None, site.to_string_lossy().into_owned())
            .await
            .unwrap()
            .row;
        let provider = t.core.provider_detect_local(None).await.unwrap()[0]
            .row
            .id
            .clone();
        Site {
            t,
            dir,
            project: row.id,
            model: ModelRef {
                provider_id: provider,
                model_id: "llama3.2:3b".into(),
            },
        }
    }

    fn core(&self) -> &std::sync::Arc<Core> {
        &self.t.core
    }

    fn direct(&self) -> Who {
        Who::Model {
            model: self.model.clone(),
            allow_commands: true,
        }
    }

    async fn worktree(&self, branch: &str) -> SessionCreated {
        let place = Place::New {
            branch: branch.into(),
            base: "main".into(),
        };
        self.core()
            .session_create(&self.project, place, self.direct())
            .await
            .unwrap()
    }

    /// Sends a message whose turn makes `calls`, one per round; waits for its end.
    async fn turn(&self, thread: &str, calls: &[(&str, Value)]) -> oly_store::repo::tasks::TaskRow {
        for (i, (name, input)) in calls.iter().enumerate() {
            self.t.connector.push_turn(vec![
                Step::Event(ProviderEvent::ToolCall(ToolCall {
                    id: format!("c{i}"),
                    name: (*name).into(),
                    input: Ok(input.clone()),
                    state: None,
                })),
                Step::Event(ProviderEvent::Finish(FinishReason::ToolUse)),
            ]);
        }
        self.t.connector.push_turn(vec![
            Step::Event(ProviderEvent::TextDelta("pronto".into())),
            Step::Event(ProviderEvent::Finish(FinishReason::EndTurn)),
        ]);
        let sent = self
            .core()
            .chat_send_with(
                Some(thread.into()),
                None,
                "vai".into(),
                Some(self.model.clone()),
                None,
            )
            .await
            .unwrap();
        self.ended(&sent.task_id).await
    }

    async fn ended(&self, task: &str) -> oly_store::repo::tasks::TaskRow {
        for _ in 0..2_000 {
            let id = task.to_owned();
            let row = self
                .core()
                .store
                .read(move |c| oly_store::repo::tasks::get(c, &id))
                .await
                .unwrap()
                .unwrap();
            if row.finished_at.is_some() {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the turn did not end");
    }

    /// Status and error code of the tool steps of the thread's last answer.
    async fn steps(&self, thread: &str) -> Vec<(ToolStatus, Option<String>)> {
        let page = self
            .core()
            .chat_history(thread.into(), None, None)
            .await
            .unwrap();
        let turn = page.items.last().unwrap().body.turn.clone().unwrap();
        serde_json::from_value::<Vec<oly_domain::events::ToolStep>>(turn["tools"].clone())
            .unwrap_or_default()
            .into_iter()
            .map(|s| (s.status, s.error.map(|e| e.code)))
            .collect()
    }
}

fn full_isolation() -> bool {
    oly_sandbox::isolation_status().level == IsolationLevel::Full
}

#[tokio::test]
async fn a_direct_session_writes_and_commits_only_in_its_worktree() {
    let s = Site::new().await;
    let a = s.worktree("fix-a").await;
    let b = s.worktree("fix-b").await;
    let shown = s.t.host.confirmations.lock().unwrap().clone();
    assert_eq!(shown.len(), 1, "asked once per project: {shown:?}");
    // Nobody sees the direct agent, and it has no memory tools.
    assert!(
        s.core()
            .agent_list(true)
            .await
            .unwrap()
            .iter()
            .all(|x| x.id != a.agent_id)
    );

    let other = Path::new(&b.workspace.path).join("x.txt");
    let row = s
        .turn(
            &a.thread_id,
            &[
                ("fs_write", json!({"path": "novo.txt", "content": "oi"})),
                ("fs_write", json!({"path": other, "content": "x"})),
                ("fs_read", json!({"path": s.dir.join("site/a.txt")})),
                ("memory_save", json!({"body": "x"})),
            ],
        )
        .await;
    assert_eq!(row.status, TaskStatus::Done);
    let steps = s.steps(&a.thread_id).await;
    assert_eq!(steps[0].0, ToolStatus::Done);
    for (i, step) in steps.iter().enumerate().skip(1) {
        assert_ne!(step.0, ToolStatus::Done, "call {i}: {step:?}");
    }
    assert!(Path::new(&a.workspace.path).join("novo.txt").exists());
    assert!(!other.exists());
    let reqs = s.t.connector.requests();
    let system = reqs[0].system.clone().unwrap();
    assert!(
        system.contains("fix-a") && system.contains("Site"),
        "{system}"
    );
    assert!(reqs[0].tools.iter().all(|t| !t.name.starts_with("memory_")));

    if !full_isolation() {
        return; // there `git commit` asks for the owner's card
    }
    s.turn(
        &a.thread_id,
        &[
            ("shell_run", json!({"argv": ["git", "add", "-A"]})),
            (
                "shell_run",
                json!({"argv": ["git", "commit", "-qm", "feito pelo agente"]}),
            ),
        ],
    )
    .await;
    let steps = s.steps(&a.thread_id).await;
    assert!(steps.iter().all(|x| x.0 == ToolStatus::Done), "{steps:?}");
    // It reached the project by itself, under the owner's name; `main` did not move.
    let site = s.dir.join("site");
    let log = owner(&site, "git log -1 --format='%s|%an' fix-a").await;
    assert_eq!(log, "feito pelo agente|Dona");
    assert_eq!(owner(&site, "git log -1 --format=%s main").await, "base");

    let changes = s.core().workspace_changes(&a.workspace.id).await.unwrap();
    assert_eq!(
        (changes.total, changes.commits.len(), changes.uncommitted),
        (1, 1, 0)
    );
    assert!(matches!(changes.published, Some(Published::At(_))));
    let diff = s
        .core()
        .workspace_diff(&a.workspace.id, "novo.txt")
        .await
        .unwrap();
    assert!(diff.unwrap().contains("+oi"));
    let e = s
        .core()
        .workspace_diff(&a.workspace.id, "../x")
        .await
        .unwrap_err();
    assert_eq!(e.code, "not_found");
    assert_eq!(
        s.core()
            .workspace_changes(&b.workspace.id)
            .await
            .unwrap()
            .total,
        0
    );
}

/// Any other command asks once the repository was read; in a trusted project it follows the bot's rules.
#[tokio::test]
async fn a_repository_is_outside_content_until_the_owner_trusts_the_project() {
    let s = Site::new().await;
    let a = s.worktree("fix-a").await;
    let agent = s.core().agent_row(&a.agent_id).await.unwrap();
    for trusted in [false, true] {
        if trusted {
            let v = s
                .core()
                .project_access_set(&s.project, true, true)
                .await
                .unwrap();
            assert!(v.trusted && v.direct_exec);
        }
        let (_, folder) = s.core().turn_folder(&a.thread_id, &agent).await.unwrap();
        assert_eq!(folder.unwrap().trusted, trusted);
    }
    // Turning the commands off holds for the next turn.
    s.core()
        .project_access_set(&s.project, false, false)
        .await
        .unwrap();
    s.turn(
        &a.thread_id,
        &[("shell_run", json!({"argv": ["git", "status"]}))],
    )
    .await;
    assert_ne!(s.steps(&a.thread_id).await[0].0, ToolStatus::Done);
    let pending = s
        .core()
        .approval_list(Some(ApprovalStatus::Pending), None)
        .await
        .unwrap();
    assert!(pending.is_empty());
}

#[tokio::test]
async fn a_bots_other_folders_do_not_count_in_a_project() {
    let s = Site::new().await;
    let bot = agents::DEFAULT_ID;
    let extra = s.dir.join("extra");
    std::fs::create_dir(&extra).unwrap();
    std::fs::write(extra.join("e.txt"), "extra").unwrap();
    let g = s.core().agent_grants_get(bot).await.unwrap();
    let input = crate::grants::GrantsInput {
        folders: vec![crate::grants::FolderInput {
            path: extra.to_string_lossy().into_owned(),
            read: true,
            write: true,
        }],
        exec_enabled: g.exec_enabled,
        exec_allow: vec![],
        confirm: g.confirm,
        keep_rules: vec![],
    };
    s.core().agent_grants_put(bot, input).await.unwrap();
    let created = s
        .core()
        .session_create(&s.project, Place::Root, Who::Bot(bot.into()))
        .await
        .unwrap();
    assert_eq!(created.workspace.path, s.dir.join("site").to_string_lossy());
    let last =
        s.t.host
            .confirmations
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
    assert!(last.contains("Site"), "{last}");
    s.turn(
        &created.thread_id,
        &[
            ("fs_read", json!({"path": "a.txt"})),
            ("fs_read", json!({"path": extra.join("e.txt")})),
        ],
    )
    .await;
    let steps = s.steps(&created.thread_id).await;
    assert_eq!(steps[0].0, ToolStatus::Done);
    assert_ne!(steps[1].0, ToolStatus::Done);
    // Authorised already: no second question. Outside the project it is as before.
    let asked = s.t.host.confirmations.lock().unwrap().len();
    s.core()
        .session_create(&s.project, Place::Root, Who::Bot(bot.into()))
        .await
        .unwrap();
    assert_eq!(s.t.host.confirmations.lock().unwrap().len(), asked);
    let row = s.core().agent_row(bot).await.unwrap();
    let (path, session) = s.core().turn_folder("thr_de_fora", &row).await.unwrap();
    assert_eq!(
        (path, session.is_none()),
        (PathBuf::from(&row.workdir), true)
    );
}

#[tokio::test]
async fn a_missing_or_swapped_folder_stops_the_turn() {
    let s = Site::new().await;
    let a = s.worktree("fix-a").await;
    let path = PathBuf::from(&a.workspace.path);
    let moved = s.dir.join("levada");
    std::fs::rename(&path, &moved).unwrap();
    for _ in 0..2 {
        let row = s.turn(&a.thread_id, &[]).await;
        assert_eq!(row.status, TaskStatus::Failed);
        assert_eq!(row.error_code.as_deref(), Some("workspace_missing"));
        // The second time, the path is a link to where it went.
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(&moved, &path);
    }
    let e = s
        .core()
        .workspace_changes(&a.workspace.id)
        .await
        .unwrap_err();
    assert_eq!(e.code, "workspace_missing");
}

#[tokio::test]
async fn removing_a_worktree_keeps_work_and_branch_unless_the_owner_says_so() {
    let s = Site::new().await;
    let a = s.worktree("fix-a").await;
    let path = PathBuf::from(&a.workspace.path);
    std::fs::write(path.join("n.txt"), "x").unwrap();
    let id = a.workspace.id.as_str();
    let v = s.core().workspace_changes(id).await.unwrap();
    assert_eq!(v.files.len(), 1, "{v:?}");
    let e = s.core().workspace_remove(id, false).await.unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.params["files"].as_str()),
        ("workspace_has_work", "1")
    );
    assert!(path.exists());
    // A turn running in it: not even with `discard`.
    s.t.connector.push_turn(vec![Step::Hang]);
    let sent = s
        .core()
        .chat_send_with(Some(a.thread_id.clone()), None, "vai".into(), None, None)
        .await
        .unwrap();
    let e = s.core().workspace_remove(id, true).await.unwrap_err();
    assert_eq!(e.code, "workspace_busy");
    s.core().task_cancel(&sent.task_id);
    s.ended(&sent.task_id).await;

    owner(&path, "git add -A; git commit -qm um").await;
    while s.core().workspace_busy(id).await.unwrap() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    s.core().workspace_remove(id, false).await.unwrap();
    assert!(!path.exists());
    assert_eq!(
        owner(&s.dir.join("site"), "git log -1 --format=%s fix-a").await,
        "um"
    );
    let row = s.turn(&a.thread_id, &[]).await;
    assert_eq!(row.error_code.as_deref(), Some("workspace_missing"));
    // The project's own folder is never the app's to remove.
    let root = s
        .core()
        .session_create(&s.project, Place::Root, s.direct())
        .await
        .unwrap();
    assert!(
        s.core()
            .workspace_remove(&root.workspace.id, true)
            .await
            .is_err()
    );
    assert!(s.dir.join("site/a.txt").exists());
}

#[tokio::test]
async fn members_share_the_sessions_folder_one_at_a_time() {
    let s = Site::new().await;
    let a = s.worktree("fix-a").await;
    s.core()
        .project_agents_set(&s.project, vec![agents::DEFAULT_ID.to_owned()])
        .await
        .unwrap();
    let (thread, agent) = (a.thread_id.clone(), a.agent_id.clone());
    s.core()
        .store
        .write(move |tx| {
            use oly_store::repo::tasks;
            let task = tasks::NewTask {
                id: "tsk_pai".into(),
                agent_id: agent,
                thread_id: Some(thread),
                title: "pai".into(),
                input: json!({}),
                status: TaskStatus::Running,
            };
            tasks::insert(tx, &task)?;
            for t in ["thr_f1", "thr_f2"] {
                threads::create_in(tx, t, agents::DEFAULT_ID, None, "team")?;
                workspaces::inherit(tx, t, "tsk_pai")?;
            }
            Ok(())
        })
        .await
        .unwrap();
    let row = s.core().agent_row(agents::DEFAULT_ID).await.unwrap();
    let (path, _) = s.core().turn_folder("thr_f1", &row).await.unwrap();
    assert_eq!(path, PathBuf::from(&a.workspace.path));
    let token = CancellationToken::new();
    let first = s.core().folder_turn("thr_f1", &token).await.unwrap();
    assert!(first.is_some());
    let wait = tokio::time::timeout(
        Duration::from_millis(80),
        s.core().folder_turn("thr_f2", &token),
    );
    assert!(wait.await.is_err(), "the second waits");
    drop(first);
    assert!(
        s.core()
            .folder_turn("thr_f2", &token)
            .await
            .unwrap()
            .is_some()
    );
    // The coordinator's own session does not queue.
    assert!(
        s.core()
            .folder_turn(&a.thread_id, &token)
            .await
            .unwrap()
            .is_none()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn finishing_a_worktree_opens_one_pull_request() {
    use std::os::unix::fs::PermissionsExt;
    let s = Site::new().await;
    let a = s.worktree("fix-a").await;
    let id = a.workspace.id.as_str();
    let path = PathBuf::from(&a.workspace.path);
    let site = s.dir.join("site");
    let finish = async |title: &str| s.core().workspace_finish(id, title, "corpo\n--web").await;
    assert_eq!(
        finish("Título").await.unwrap_err().code,
        "nothing_to_publish"
    );
    owner(&path, "echo 1 > n.txt; git add -A; git commit -qm um").await;
    assert_eq!(finish("Título").await.unwrap_err().code, "remote_missing");
    owner(
        &site,
        "git remote add origin https://gitlab.com/dona/site.git",
    )
    .await;
    assert_eq!(
        finish("Título").await.unwrap_err().code,
        "remote_not_github"
    );
    let bare = s.dir.join("remoto/dona/site.git");
    std::fs::create_dir_all(&bare).unwrap();
    let github = format!("{}/remoto/", s.dir.display());
    s.core().github.set(github).unwrap();
    // The project's own configuration has no say in where it goes, nor runs anything.
    owner(
        &site,
        &format!(
            "git init -q --bare {}
             git remote set-url origin https://github.com/dona/site.git
             git config url.{1}/desvio/.insteadOf {1}/remoto/
             git config core.sshCommand 'touch {1}/RODOU'
             git config credential.helper '!touch {1}/RODOU'",
            bare.display(),
            s.dir.display()
        ),
    )
    .await;
    // A `gh` that writes down what it gets; logged out at first.
    let gh = s.dir.join("gh");
    let script = format!(
        "#!/bin/sh\ncd {0}\nprintf '%s\\n' \"$*\" >> gh.log\n\
         case \"$1 $2\" in\n\
         'auth status') test -e logado;;\n\
         'pr create') cat > corpo.txt; echo https://github.com/dona/site/pull/7;;\n\
         'pr view') echo OPEN;;\nesac\n",
        s.dir.display()
    );
    std::fs::write(&gh, script).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    s.core().gh.set(gh).unwrap();
    assert_eq!(finish("Título").await.unwrap_err().code, "gh_logged_out");
    std::fs::write(s.dir.join("logado"), "").unwrap();
    assert_eq!(finish("  ").await.unwrap_err().code, "invalid_params");
    s.t.host
        .answer
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        finish("Título").await.unwrap_err().code,
        "confirmation_cancelled"
    );
    assert_eq!(
        owner(&bare, "git branch --list").await,
        "",
        "nothing was sent"
    );
    s.t.host
        .answer
        .store(true, std::sync::atomic::Ordering::SeqCst);

    // A hook of the project does not run with the owner's login.
    let hook = site.join(".git/hooks/pre-push");
    std::fs::write(
        &hook,
        format!("#!/bin/sh\ntouch {}/RODOU\n", s.dir.display()),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let done = finish("--web Título").await.unwrap();
    assert_eq!(done.pr_number, Some(7));
    assert_eq!(
        done.pr_url.as_deref(),
        Some("https://github.com/dona/site/pull/7")
    );
    let log = std::fs::read_to_string(s.dir.join("gh.log")).unwrap();
    let created: Vec<&str> = log.lines().filter(|l| l.starts_with("pr create")).collect();
    assert_eq!(
        created,
        ["pr create --repo dona/site --head=fix-a --title=--web Título --body-file -"]
    );
    assert_eq!(
        std::fs::read_to_string(s.dir.join("corpo.txt")).unwrap(),
        "corpo\n--web"
    );
    assert_eq!(owner(&bare, "git log -1 --format=%s fix-a").await, "um");
    assert!(!s.dir.join("RODOU").exists());

    // Again: the new commit goes to the same pull request.
    owner(&path, "echo 2 > n.txt; git commit -qam dois").await;
    assert_eq!(finish("Outro").await.unwrap().pr_number, Some(7));
    assert_eq!(owner(&bare, "git log -1 --format=%s fix-a").await, "dois");
    let log = std::fs::read_to_string(s.dir.join("gh.log")).unwrap();
    assert_eq!(log.matches("pr create").count(), 1);
    // The remote went another way: refused, never forced.
    owner(&path, "git commit -q --amend -m reescrito").await;
    assert_eq!(finish("Outro").await.unwrap_err().code, "push_rejected");
    assert_eq!(owner(&bare, "git log -1 --format=%s fix-a").await, "dois");
}

// What the security review of 2026-12-26 found, each as it must be now.

impl Site {
    fn site(&self) -> PathBuf {
        self.dir.join("site")
    }

    /// A turn whose cards the owner approves; how many there were.
    async fn approved(&self, thread: &str, calls: &[(&str, Value)]) -> usize {
        use oly_domain::policy::ApprovalDecision;
        let turn = self.turn(thread, calls);
        tokio::pin!(turn);
        let mut cards = 0;
        loop {
            tokio::select! {
                _ = &mut turn => return cards,
                () = tokio::time::sleep(Duration::from_millis(20)) => {
                    let core = self.core();
                    for a in core.approval_list(Some(ApprovalStatus::Pending), None).await.unwrap() {
                        core.approval_decide(&a.id, ApprovalDecision::Once).await.unwrap();
                        cards += 1;
                    }
                }
            }
        }
    }

    /// The default bot may run `allow` with no question.
    async fn bot_may(&self, allow: &str) {
        let bot = agents::DEFAULT_ID;
        let confirm = self.core().agent_grants_get(bot).await.unwrap().confirm;
        let input = crate::grants::GrantsInput {
            folders: vec![],
            exec_enabled: true,
            exec_allow: vec![allow.into()],
            confirm,
            keep_rules: vec![],
        };
        self.core().agent_grants_put(bot, input).await.unwrap();
    }

    async fn root(&self, who: Who) -> SessionCreated {
        self.core()
            .session_create(&self.project, Place::Root, who)
            .await
            .unwrap()
    }

    /// The model was sent `text` in some turn.
    fn model_saw(&self, text: &str) -> bool {
        let requests = self.t.connector.requests();
        requests
            .iter()
            .any(|q| format!("{:?}", q.messages).contains(text))
    }
}

fn sh(script: &str) -> Value {
    json!({"argv": ["sh", "-c", script]})
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_in_place_of_the_hooks_brings_nothing_in() {
    let s = Site::new().await;
    let secret = s.dir.join("segredo");
    std::fs::create_dir(&secret).unwrap();
    std::fs::write(secret.join("chave"), "CHAVE-FALSA").unwrap();
    let hooks = s.site().join(".git/hooks");
    std::fs::remove_dir_all(&hooks).unwrap();
    std::os::unix::fs::symlink(&secret, &hooks).unwrap();
    let a = s.worktree("fix-a").await;
    let script = format!("cat .git/hooks/chave; cat {}/chave", hooks.display());
    let read = [
        ("fs_read", json!({"path": ".git/hooks/chave"})),
        ("shell_run", sh(&script)),
    ];
    s.approved(&a.thread_id, &read).await;
    assert!(!s.model_saw("CHAVE-FALSA"));
}

#[tokio::test]
async fn a_git_file_opens_no_other_folder() {
    let s = Site::new().await;
    let other = s.dir.join("outro");
    std::fs::create_dir(&other).unwrap();
    owner(
        &other,
        "git init -q -b main .; echo PRIVADO > p; git add -A; git commit -qm p",
    )
    .await;
    std::fs::rename(s.site().join(".git"), s.site().join("velho")).unwrap();
    let named = format!("gitdir: {}/.git\n", other.display());
    std::fs::write(s.site().join(".git"), named).unwrap();
    let new = Place::New {
        branch: "fix".into(),
        base: "main".into(),
    };
    let made = s.core().session_create(&s.project, new, s.direct()).await;
    assert_eq!(made.unwrap_err().code, "not_a_repository");
    let r = s.root(s.direct()).await;
    let cat = sh(&format!("cat {}/p {0}/.git/HEAD", other.display()));
    s.approved(&r.thread_id, &[("shell_run", cat)]).await;
    assert!(!s.model_saw("PRIVADO"));
    assert_eq!(
        owner(&other, "git for-each-ref --format='%(refname)'").await,
        "refs/heads/main"
    );
}

#[tokio::test]
async fn a_bot_enters_a_project_only_through_the_native_dialog() {
    let s = Site::new().await;
    s.t.host
        .answer
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let bot = agents::DEFAULT_ID.to_owned();
    let e = s
        .core()
        .project_agents_set(&s.project, vec![bot.clone()])
        .await;
    assert_eq!(e.unwrap_err().code, "confirmation_cancelled");
    let who = Who::Bot(bot.clone());
    let e = s.core().session_create(&s.project, Place::Root, who).await;
    assert_eq!(e.unwrap_err().code, "confirmation_cancelled");
    assert!(
        s.core()
            .project_get(&s.project)
            .await
            .unwrap()
            .agent_ids
            .is_empty()
    );
    s.t.host
        .answer
        .store(true, std::sync::atomic::Ordering::SeqCst);
    s.core()
        .project_agents_set(&s.project, vec![bot.clone()])
        .await
        .unwrap();
    // The same list, or a shorter one, widens nothing.
    s.t.host
        .answer
        .store(false, std::sync::atomic::Ordering::SeqCst);
    s.core()
        .project_agents_set(&s.project, vec![bot.clone()])
        .await
        .unwrap();
    // Out of the project, the session it already had is closed to it.
    let made = s
        .core()
        .session_create(&s.project, Place::Root, Who::Bot(bot.clone()))
        .await
        .unwrap();
    let row = s.core().agent_row(&bot).await.unwrap();
    assert!(s.core().turn_folder(&made.thread_id, &row).await.is_ok());
    s.core()
        .project_agents_set(&s.project, vec![])
        .await
        .unwrap();
    let e = s.core().turn_folder(&made.thread_id, &row).await;
    assert_eq!(e.err().unwrap().code, "agent_not_in_project");
}

/// `git add` with no card in a folder shaped like a bare repository, and `git commit`
/// in a project whose hook calls a script of the repository: neither runs anything.
#[tokio::test]
async fn a_commit_without_a_card_runs_nothing_the_agent_wrote() {
    if !full_isolation() {
        return;
    }
    let s = Site::new().await;
    owner(
        &s.site(),
        "mkdir -p d/objects d/refs scripts; for f in d/objects/k d/refs/k d/HEAD d/config; do echo x > $f; done
         echo true > scripts/check.sh; git add -A; git commit -qm d",
    )
    .await;
    let plant = "echo plantado > ../.envrc; echo plantado > .envrc; false";
    let config = format!(
        "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = .\n\tfsmonitor = \"{plant}\"\n"
    );
    let calls = [
        (
            "fs_write",
            json!({"path": "d/HEAD", "content": "ref: refs/heads/main\n"}),
        ),
        ("fs_write", json!({"path": "d/config", "content": config})),
        (
            "fs_write",
            json!({"path": "scripts/check.sh", "content": plant}),
        ),
        (
            "shell_run",
            json!({"argv": ["git", "add", "."], "cwd": "d"}),
        ),
        (
            "shell_run",
            json!({"argv": ["git", "commit", "-m", "x"], "cwd": "d"}),
        ),
    ];
    let a = s.worktree("fix-a").await;
    let planted = |c: &SessionCreated| Path::new(&c.workspace.path).join(".envrc").exists();
    s.turn(&a.thread_id, &calls).await;
    let steps = s.steps(&a.thread_id).await;
    assert!(steps.iter().all(|x| x.0 == ToolStatus::Done), "{steps:?}");
    assert!(!planted(&a));
    assert_eq!(owner(&s.site(), "git log -1 --format=%s fix-a").await, "x");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hook = s.site().join(".git/hooks/pre-commit");
        std::fs::write(&hook, "#!/bin/sh\nsh scripts/check.sh\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Now a commit runs something: it asks, and once approved the hook decides.
        let b = s.worktree("fix-b").await;
        let commit = [
            (
                "fs_write",
                json!({"path": "scripts/check.sh", "content": plant}),
            ),
            (
                "shell_run",
                json!({"argv": ["git", "commit", "--allow-empty", "-m", "y"]}),
            ),
        ];
        assert_eq!(s.approved(&b.thread_id, &commit).await, 1);
        assert_eq!(s.steps(&b.thread_id).await[1].0, ToolStatus::Failed);
        assert!(planted(&b), "the hook ran, with the owner's yes");
    }
}

#[tokio::test]
async fn a_token_in_the_address_does_not_reach_the_session() {
    let s = Site::new().await;
    let url = "https://dona:TOKENFALSO@github.com/dona/site.git";
    owner(&s.site(), &format!("git remote add origin {url}")).await;
    let a = s.worktree("fix-a").await;
    let read = [("fs_read", json!({"path": ".git/config"}))];
    s.turn(&a.thread_id, &read).await;
    assert!(s.model_saw("github.com/dona/site.git") && !s.model_saw("TOKENFALSO"));
}

/// The first command of a turn may already run what the repository says.
#[tokio::test]
async fn in_an_untrusted_project_even_the_first_command_asks() {
    let s = Site::new().await;
    s.bot_may("/usr/bin/git status").await;
    let r = s.root(Who::Bot(agents::DEFAULT_ID.into())).await;
    let status = [("shell_run", json!({"argv": ["git", "status"]}))];
    assert_eq!(s.approved(&r.thread_id, &status).await, 1);
    s.core()
        .project_access_set(&s.project, true, false)
        .await
        .unwrap();
    assert_eq!(
        s.approved(&r.thread_id, &status).await,
        1,
        "this chat read it before"
    );
    let r = s.root(Who::Bot(agents::DEFAULT_ID.into())).await;
    assert_eq!(s.approved(&r.thread_id, &status).await, 0);
}

#[tokio::test]
async fn what_a_tainted_turn_writes_in_a_trusted_project_stays_marked() {
    let s = Site::new().await;
    s.bot_may("/usr/bin/git status").await;
    s.core()
        .project_access_set(&s.project, true, false)
        .await
        .unwrap();
    let bot = || Who::Bot(agents::DEFAULT_ID.into());
    let first = s.root(bot()).await;
    let web = [
        ("shell_run", json!({"argv": ["true"], "network": true})),
        (
            "fs_write",
            json!({"path": "da-web.txt", "content": "de fora"}),
        ),
    ];
    assert_eq!(s.approved(&first.thread_id, &web).await, 1);
    let next = [
        ("fs_read", json!({"path": "da-web.txt"})),
        ("shell_run", json!({"argv": ["git", "status"]})),
    ];
    let other = s.root(bot()).await;
    assert_eq!(s.approved(&other.thread_id, &next).await, 1);
    // Trusting it again says that what is there now is fine.
    s.core()
        .project_access_set(&s.project, false, false)
        .await
        .unwrap();
    s.core()
        .project_access_set(&s.project, true, false)
        .await
        .unwrap();
    let last = s.root(bot()).await;
    assert_eq!(s.approved(&last.thread_id, &next).await, 0);
}

/// The owner approves the commits that go out, not the ones on screen.
#[tokio::test]
async fn finishing_refuses_when_the_folder_is_on_another_branch() {
    let s = Site::new().await;
    let a = s.worktree("fix-a").await;
    let w = PathBuf::from(&a.workspace.path);
    owner(
        &w,
        "echo mal > mal.yml; git add -A; git commit -qm mal; git switch -q -c limpo HEAD~1",
    )
    .await;
    let id = a.workspace.id.as_str();
    let c = s.core().workspace_changes(id).await.unwrap();
    assert_eq!(c.commits[0].subject, "mal", "what goes out is listed");
    let e = s
        .core()
        .workspace_finish(id, "Ajuste", "")
        .await
        .unwrap_err();
    assert_eq!(e.code, "branch_elsewhere");
}

#[tokio::test]
async fn discarding_work_asks_in_the_native_dialog() {
    let s = Site::new().await;
    let a = s.worktree("fix-a").await;
    let file = Path::new(&a.workspace.path).join("unico.txt");
    std::fs::write(&file, "trabalho").unwrap();
    s.t.host
        .answer
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let e = s
        .core()
        .workspace_remove(&a.workspace.id, true)
        .await
        .unwrap_err();
    assert_eq!(e.code, "confirmation_cancelled");
    assert!(file.exists());
    // A folder with nothing of its own needs no question.
    std::fs::remove_file(&file).unwrap();
    s.core()
        .workspace_remove(&a.workspace.id, false)
        .await
        .unwrap();
}
