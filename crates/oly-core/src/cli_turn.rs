//! A conversation turn run by an agent CLI (m3-plano §6): Claude Code first.
//!
//! The CLI runs its own loop with its own tools inside the sandbox; the core
//! turns its events into the same stream, steps, usage and transcript as the
//! native runtime. The CLI reaches the app only through the loopback bridge:
//! the agent's memory and MCP tools, and `oly_permission`, which puts the
//! CLI's own risky tools through the same policy, card and audit (decide only).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use futures_util::future::BoxFuture;
use oly_agents::bridge::{Bridge, BridgeHost};
use oly_agents::cli::rpc::{Closed, Incoming, Rpc};
use oly_agents::cli::run::{CliProcess, RunEnd, STALL, run_lines};
use oly_agents::cli::{AgentEvent, StopKind, claude, codex, detect};
use oly_agents::native::{AgentEnd, AgentOutcome, TurnEnd, tool_step};
use oly_agents::tools::{Provenance, StepInfo, ToolHost, ToolOutput, TurnFlags};
use oly_domain::events::{EventData, StreamBatch, StreamDelta, StreamKind, ToolStatus, ToolStep};
use oly_domain::{ApiError, CliIntegrity, ModelRef, TokenUsage, Vendor};
use oly_providers::{ToolCall, ToolSpec};
use oly_store::repo::{cli_runtimes, threads};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::chat::Sent;
use crate::tool_host::CoreToolHost;
use crate::{Core, now_iso, store_err};

/// Claude's tools that only touch its own state: never asked.
const CLAUDE_INTERNAL: &[&str] = &[
    "Task",
    "TodoWrite",
    "ExitPlanMode",
    "BashOutput",
    "KillShell",
    "KillBash",
];
/// Claude's tools that bring outside content in: allowed, and the turn is tainted.
const CLAUDE_WEB: &[&str] = &["WebFetch", "WebSearch"];

/// Claude's tool call in the shape of the app's own tool, when there is one,
/// so the step, the card and the policy read it as they read `fs_*` and
/// `shell_run`. Anything else keeps its name.
pub(crate) fn claude_call(id: &str, name: &str, input: &Value) -> ToolCall {
    let s = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let mapped = match name {
        "Read" | "NotebookRead" => Some(("fs_read", json!({"path": s("file_path")}))),
        "LS" | "Glob" => Some(("fs_list", json!({"path": s("path")}))),
        "Grep" => Some((
            "fs_search",
            json!({"query": s("pattern"), "path": s("path")}),
        )),
        "Write" => Some((
            "fs_write",
            json!({"path": s("file_path"), "content": s("content")}),
        )),
        "Edit" => Some((
            "fs_edit",
            json!({"path": s("file_path"), "old": s("old_string"), "new": s("new_string")}),
        )),
        // Codex's command items.
        "commandExecution" => Some((
            "shell_run",
            json!({"argv": ["sh", "-c", s("command")], "network": true}),
        )),
        // Claude's shell has the network its process has.
        "Bash" => Some((
            "shell_run",
            json!({"argv": ["sh", "-c", s("command")], "network": true, "reason": s("description")}),
        )),
        _ => None,
    };
    let (name, input) = mapped
        .map(|(n, mut v)| {
            // An empty path means "the work folder" to the app's tools.
            if v.get("path").is_some_and(|p| p == "") {
                v.as_object_mut().map(|o| o.remove("path"));
            }
            (n.to_owned(), v)
        })
        .unwrap_or_else(|| (name.to_owned(), input.clone()));
    ToolCall {
        id: id.to_owned(),
        name,
        input: Ok(input),
        state: None,
    }
}

/// What an ACP permission request is for the policy.
pub(crate) enum AcpAsk {
    Allow,
    Deny,
    Ask(ToolCall),
}

/// An ACP tool call (`kind`, `rawInput`/`args`) in the shape of the app's own
/// tool. Thinking and the bridge's own tools are allowed; fetching is allowed
/// (the turn is tainted anyway); anything not understood is refused.
pub(crate) fn acp_call(tc: &Value) -> AcpAsk {
    let id = tc["toolCallId"].as_str().unwrap_or("acp").to_owned();
    let raw = tc
        .get("rawInput")
        .filter(|v| v.is_object())
        .or(tc.get("args"))
        .cloned()
        .unwrap_or_default();
    let s = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| raw.get(*k).and_then(Value::as_str))
            .unwrap_or_default()
            .to_owned()
    };
    let path = s(&[
        "path",
        "filePath",
        "file_path",
        "AbsolutePath",
        "TargetFile",
    ]);
    let (name, input) = match tc["kind"].as_str().unwrap_or_default() {
        "think" => return AcpAsk::Allow,
        "fetch" => return AcpAsk::Allow,
        "execute" => {
            let cmd = s(&["command", "CommandLine", "cmd"]);
            if cmd.is_empty() {
                return AcpAsk::Deny;
            }
            (
                "shell_run",
                json!({"argv": ["sh", "-c", cmd], "network": true}),
            )
        }
        "read" => ("fs_read", json!({"path": path})),
        "search" => (
            "fs_search",
            json!({"query": s(&["pattern", "query", "Query"]), "path": path}),
        ),
        "edit" if raw.get("oldString").is_some() => (
            "fs_edit",
            json!({"path": path, "old": s(&["oldString"]), "new": s(&["newString"])}),
        ),
        "edit" => (
            "fs_write",
            json!({"path": path, "content": s(&["newText", "content", "new_string", "CodeContent"])}),
        ),
        "delete" => ("fs_delete", json!({"path": path})),
        _ => {
            let name = tc["name"]
                .as_str()
                .or(tc["title"].as_str())
                .unwrap_or_default();
            if name.starts_with(&format!("mcp__{}__", oly_agents::bridge::SERVER_NAME))
                || name.starts_with("oly")
            {
                return AcpAsk::Allow;
            }
            return AcpAsk::Deny;
        }
    };
    if name != "shell_run" && path.is_empty() {
        return AcpAsk::Deny;
    }
    AcpAsk::Ask(ToolCall {
        id,
        name: name.into(),
        input: Ok(input),
        state: None,
    })
}

/// What answers one CLI session through the bridge.
pub(crate) struct CliBridgeHost {
    pub host: Arc<CoreToolHost>,
    pub tainted: AtomicBool,
    pub cancel: CancellationToken,
}

fn answer(text: String, is_error: bool) -> ToolOutput {
    ToolOutput {
        text,
        is_error,
        provenance: Provenance::Policy,
        taints: false,
        info: StepInfo::default(),
    }
}

impl CliBridgeHost {
    fn flags(&self) -> TurnFlags {
        TurnFlags {
            tainted: self.tainted.load(Ordering::SeqCst),
        }
    }

    /// Claude's permission prompt (`--permission-prompt-tool`).
    async fn permission(&self, call: ToolCall) -> ToolOutput {
        let input = call.input.clone().unwrap_or_default();
        let tool = input["tool_name"].as_str().unwrap_or_default().to_owned();
        let args = input.get("input").cloned().unwrap_or_default();
        let id = input["tool_use_id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| call.id.clone());
        let deny = |why: &str| answer(claude::permission_answer(false, &args, why), false);
        let allow = || answer(claude::permission_answer(true, &args, ""), false);
        if CLAUDE_INTERNAL.contains(&tool.as_str())
            || tool.starts_with(&format!("mcp__{}__", oly_agents::bridge::SERVER_NAME))
        {
            return allow();
        }
        if CLAUDE_WEB.contains(&tool.as_str()) {
            self.tainted.store(true, Ordering::SeqCst);
            return allow();
        }
        let calls: Vec<ToolCall> = if tool == "MultiEdit" {
            let path = args["file_path"].clone();
            args["edits"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, e)| {
                    let one = json!({"file_path": path, "old_string": e["old_string"], "new_string": e["new_string"]});
                    claude_call(&format!("{id}#{i}"), "Edit", &one)
                })
                .collect()
        } else {
            vec![claude_call(&id, &tool, &args)]
        };
        if calls.is_empty()
            || calls
                .iter()
                .any(|c| !c.name.starts_with("fs_") && c.name != "shell_run")
        {
            return deny("not_allowed: this tool is not available here");
        }
        for c in &calls {
            let out = self.host.permit(c, self.flags(), &self.cancel).await;
            if out.is_error {
                return deny(&out.text);
            }
        }
        allow()
    }
}

impl BridgeHost for CliBridgeHost {
    fn specs(&self) -> Vec<ToolSpec> {
        let mut specs: Vec<ToolSpec> = self
            .host
            .specs()
            .into_iter()
            // The CLI has its own file and shell tools, inside its sandbox.
            .filter(|s| !s.name.starts_with("fs_") && s.name != "shell_run")
            .collect();
        specs.push(ToolSpec {
            name: claude::PERMISSION_TOOL.into(),
            description: "Asks Optimuslyss whether one of your tools may run.".into(),
            input_schema: json!({"type": "object", "properties": {
                "tool_name": {"type": "string"}, "input": {"type": "object"},
                "tool_use_id": {"type": "string"}}, "required": ["tool_name", "input"]}),
        });
        specs
    }

    fn call(&self, call: ToolCall) -> BoxFuture<'_, ToolOutput> {
        Box::pin(async move {
            if call.name == claude::PERMISSION_TOOL {
                return self.permission(call).await;
            }
            if call.name.starts_with("fs_") || call.name == "shell_run" {
                return answer("error: unknown_tool".into(), true);
            }
            let out = self
                .host
                .call_batch(std::slice::from_ref(&call), self.flags(), &self.cancel)
                .await
                .pop()
                .unwrap_or_else(|| answer("error: internal".into(), true));
            if out.taints {
                self.tainted.store(true, Ordering::SeqCst);
            }
            out
        })
    }
}

/// Collects a CLI turn while it streams.
#[derive(Default)]
struct Collect {
    text: String,
    reasoning: String,
    pending: Vec<StreamDelta>,
    usage: Option<TokenUsage>,
    session: Option<String>,
    steps: Vec<ToolStep>,
    end: Option<StopKind>,
    error: Option<String>,
    /// Codex reports each model call (`tokenUsage.last`): summed over the turn.
    sum_usage: bool,
}

/// What every CLI turn needs, prepared once.
struct CliTurn {
    exe: PathBuf,
    work: PathBuf,
    policy: oly_sandbox::SpawnPolicy,
    system: String,
    model: Option<String>,
    bridge_url: String,
    exec: bool,
    /// The folder is a project's, not the agent's own.
    project: bool,
    env_zero: Vec<String>,
}

fn u32_of(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl Core {
    pub(crate) async fn bridge(&self) -> Result<&Bridge, ApiError> {
        self.bridge
            .get_or_try_init(Bridge::start)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "mcp bridge failed to start");
                ApiError::new("internal")
            })
    }

    /// One turn of a CLI agent. The outcome goes through the same `finish` as
    /// a native turn; its rounds stay empty, because the CLI keeps the history
    /// in its own session.
    pub(crate) async fn stream_cli_turn(
        self: &Arc<Self>,
        p: &oly_store::repo::providers::Provider,
        sent: &Sent,
        model: &ModelRef,
        token: &CancellationToken,
        topic: &str,
    ) -> Result<AgentOutcome, ApiError> {
        if !matches!(
            p.vendor,
            Vendor::ClaudeCode | Vendor::Codex | Vendor::Opencode | Vendor::Antigravity
        ) {
            return Err(ApiError::new("cli_not_supported_yet"));
        }
        let start = Instant::now();
        let pid = p.id.clone();
        let rt = self
            .store
            .read(move |c| cli_runtimes::get(c, &pid))
            .await
            .map_err(store_err)?
            .ok_or_else(|| ApiError::new("cli_not_found"))?;
        let exe = PathBuf::from(&rt.exe_path);
        // The binary that runs is the one that was checked (§8.3, rule 2).
        let (e2, want) = (exe.clone(), rt.sha256.clone());
        let same = tokio::task::spawn_blocking(move || {
            detect::sha256_file(&e2)
                .ok()
                .is_some_and(|h| Some(h) == want)
        })
        .await
        .unwrap_or(false);
        if !same
            || matches!(
                rt.integrity,
                CliIntegrity::Mismatch | CliIntegrity::BlockedVersion
            )
        {
            return Err(ApiError::new("cli_modified"));
        }
        let meta = self
            .catalog
            .cli(p.vendor)
            .cloned()
            .ok_or_else(|| ApiError::new("cli_not_found"))?;
        let profile = detect::profile(p.vendor).ok_or_else(|| ApiError::new("cli_not_found"))?;
        let agent = self.agent_row(&sent.agent_id).await?;
        let thread = self.history(&sent.thread_id, &sent.message_id).await?;
        let inputs = self
            .prompt_inputs(&agent, &sent.thread_id, &thread, &sent.text)
            .await?;
        let mut built = oly_agents::context::build(&inputs);
        let (work, session_folder) = self.turn_folder(&sent.thread_id, &agent).await?;
        // It loads plugins from the repository, and no way to stop it was verified.
        if session_folder.is_some() && p.vendor == Vendor::Antigravity {
            return Err(ApiError::new("cli_not_in_projects"));
        }
        if let Some(s) = &session_folder {
            built.system.push_str(&s.note);
        }
        let host = Arc::new(CoreToolHost {
            core: self.clone(),
            agent_id: agent.id.clone(),
            task_id: sent.task_id.clone(),
            thread_id: sent.thread_id.clone(),
            work_dir: work.clone(),
            session: session_folder.clone(),
            direct: agent.direct,
            exec: agent.exec_enabled,
            budget: std::sync::Mutex::default(),
            denials: std::sync::atomic::AtomicU32::new(0),
            refused: Default::default(),
            stopped: Default::default(),
            mcp_tools: self.bound_tools(&agent.id).await,
            team: self.team_ctx(sent).await,
        });
        let rules = host.rules().await?;
        let bridge = self.bridge().await?;
        let cancel = token.child_token();
        let session = bridge.open(Arc::new(CliBridgeHost {
            host: host.clone(),
            tainted: AtomicBool::new(true),
            cancel: cancel.clone(),
        }));
        let home = crate::clis::home().ok_or_else(|| ApiError::new("internal"))?;
        let path = std::env::var_os("PATH");
        let mut policy = detect::probe_policy(&exe, path.as_deref(), &home, &profile, true);
        // The process starts in it: it must exist (an agent may never have used its
        // own; a session's was checked and is never made here).
        if session_folder.is_none() {
            crate::agents::private_dir(&work).map_err(|_| ApiError::new("internal"))?;
        }
        policy.read_write.push(work.clone());
        for f in &rules.folders {
            if f.write {
                policy.read_write.push(f.path.clone());
            } else if f.read {
                policy.read_only.push(f.path.clone());
            }
        }
        // Its own temp folder per task, not the one the CLI shares with the
        // owner's terminal sessions (`/tmp/claude-<uid>`); removed after the turn.
        let tmp = self.data_dir.join("cli").join("tmp").join(&sent.task_id);
        crate::agents::private_dir(&tmp).map_err(|_| ApiError::new("internal"))?;
        let _tmp = RemoveDir(tmp.clone());
        policy.read_write.push(tmp.clone());
        // A CLI whose TCP cannot be filtered (OpenCode) keeps `Any`; the others
        // get the bridge's port besides the web.
        if policy.tcp == oly_sandbox::ExtraTcp::None {
            policy.tcp = oly_sandbox::ExtraTcp::Ports(vec![bridge.port()]);
        }
        let tmp_s = tmp.to_string_lossy().into_owned();
        let mut envs = session_folder.as_ref().map_or(vec![], |s| s.envs.clone());
        policy
            .read_only
            .extend(session_folder.iter().flat_map(|s| s.read.clone()));
        envs.extend([
            (
                claude::BRIDGE_TOKEN_ENV.to_owned(),
                session.token().to_owned(),
            ),
            ("TMPDIR".to_owned(), tmp_s.clone()),
        ]);
        match p.vendor {
            Vendor::ClaudeCode => envs.push(("CLAUDE_CODE_TMPDIR".to_owned(), tmp_s)),
            // The folder's `opencode.json` and `.opencode/` plugins run with no
            // card, and could undo the rules below.
            Vendor::Opencode => envs.extend([
                ("OPENCODE_DISABLE_PROJECT_CONFIG".into(), "1".into()),
                (
                    "OPENCODE_CONFIG_CONTENT".into(),
                    oly_agents::cli::acp::opencode_config(agent.exec_enabled),
                ),
                (detect::STATE_ENV.into(), tmp_s),
            ]),
            Vendor::Antigravity => {}
            _ => {
                // The app's own CODEX_HOME (Q10): the owner's ~/.codex stays out.
                let home = self.codex_home(&p.id)?;
                policy.read_write.push(home.clone());
                envs.push(("CODEX_HOME".to_owned(), home.to_string_lossy().into_owned()));
            }
        }
        // Copied by name, as an opaque value, into this CLI's child only (§8.3, 1c).
        envs.extend(
            meta.env_allow
                .iter()
                .filter_map(|k| std::env::var(k).ok().map(|v| (k.clone(), v))),
        );
        policy.envs = envs;
        let tid = sent.thread_id.clone();
        let resume = self
            .store
            .read(move |c| threads::cli_session_get(c, &tid))
            .await
            .map_err(store_err)?;
        let model_arg = (!model.model_id.is_empty() && model.model_id != "default")
            .then_some(model.model_id.as_str());
        let turn = CliTurn {
            exe,
            work,
            policy,
            system: built.system,
            model: model_arg.map(str::to_owned),
            bridge_url: bridge.url(),
            exec: agent.exec_enabled,
            project: session_folder.is_some(),
            env_zero: meta.env_denylist.clone(),
        };
        let (c, end) = match p.vendor {
            Vendor::ClaudeCode => {
                self.claude_turn(&turn, resume, sent, topic, &cancel)
                    .await?
            }
            Vendor::Codex => {
                self.codex_turn(&turn, &host, resume, sent, topic, &cancel)
                    .await?
            }
            v => {
                self.acp_turn(
                    v,
                    &turn,
                    &host,
                    session.token(),
                    resume,
                    sent,
                    topic,
                    &cancel,
                )
                .await?
            }
        };
        if let Some(s) = &c.session {
            let (tid, s) = (sent.thread_id.clone(), s.clone());
            self.store
                .write(move |tx| threads::cli_session_set(tx, &tid, Some(&s)))
                .await
                .map_err(store_err)?;
        }
        drop(session);
        let end = match end {
            RunEnd::Cancelled => AgentEnd::Turn(TurnEnd::Cancelled),
            RunEnd::Stalled => AgentEnd::Stopped("cli_stalled"),
            RunEnd::TurnEnded => match c.end {
                Some(StopKind::Error) => AgentEnd::Stopped(cli_error_code(c.error.as_deref())),
                Some(StopKind::Cancelled) => AgentEnd::Turn(TurnEnd::Cancelled),
                _ => AgentEnd::Turn(TurnEnd::Done),
            },
            RunEnd::Exited { stderr, .. } => {
                tracing::warn!(
                    stderr = %self.redactor.redact(&stderr),
                    "cli exited before the end of the turn"
                );
                AgentEnd::Stopped(cli_error_code(Some(&stderr)))
            }
        };
        Ok(AgentOutcome {
            rounds: vec![],
            text: c.text,
            reasoning: c.reasoning,
            usage: c.usage,
            steps: c.steps,
            end,
            // The CLI reads files and the web on its own: its answer is outside
            // content for anyone else (m3-plano §6.1).
            tainted: true,
            duration: start.elapsed(),
        })
    }

    /// The app's `CODEX_HOME` for this provider (Q10): Codex keeps its login
    /// and its state there; the core never opens it, and the instance data
    /// folder is on the deny list of the app's tools (§8.3, rule 1).
    pub(crate) fn codex_home(&self, provider_id: &str) -> Result<PathBuf, ApiError> {
        let dir = self.data_dir.join("cli").join("codex").join(provider_id);
        crate::agents::private_dir(&dir).map_err(|_| ApiError::new("internal"))?;
        Ok(dir)
    }

    async fn claude_turn(
        &self,
        t: &CliTurn,
        mut resume: Option<String>,
        sent: &Sent,
        topic: &str,
        cancel: &CancellationToken,
    ) -> Result<(Collect, RunEnd), ApiError> {
        loop {
            let args = claude::turn_args(&claude::TurnArgs {
                system: &t.system,
                model: t.model.as_deref(),
                resume: resume.as_deref(),
                bridge_url: Some(&t.bridge_url),
                env_zero: &t.env_zero,
                no_shell: !t.exec,
                foreign_folder: t.project,
            });
            let proc = CliProcess {
                exe: t.exe.clone(),
                args,
                cwd: t.work.clone(),
                policy: t.policy.clone(),
                stdin_lines: vec![claude::user_line(&sent.text)],
            };
            let mut c = Collect::default();
            let end = run_lines(proc, claude::parse_line, cancel, |ev| {
                self.on_cli_event(&mut c, ev, sent, topic);
            })
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "cli spawn failed");
                ApiError::new("cli_failed")
            })?;
            self.flush_cli(&mut c, sent, topic);
            // A session the CLI no longer has: start a new one, once.
            let lost = resume.is_some()
                && c.session.is_none()
                && !matches!(end, RunEnd::Cancelled | RunEnd::TurnEnded);
            if !lost {
                return Ok((c, end));
            }
            tracing::info!("cli session lost; starting a new one");
            resume = None;
        }
    }

    /// `codex app-server`: initialize, start or resume the thread with the
    /// bridge as its MCP server, run one turn, and answer its approval
    /// requests through the policy (decide only).
    async fn codex_turn(
        &self,
        t: &CliTurn,
        host: &Arc<CoreToolHost>,
        resume: Option<String>,
        sent: &Sent,
        topic: &str,
        cancel: &CancellationToken,
    ) -> Result<(Collect, RunEnd), ApiError> {
        let proc = CliProcess {
            exe: t.exe.clone(),
            args: codex::server_args(t.project.then_some(t.work.as_path())),
            cwd: t.work.clone(),
            policy: t.policy.clone(),
            stdin_lines: vec![],
        };
        let mut rpc = Rpc::spawn(&proc).map_err(|e| {
            tracing::warn!(error = %e, "cli spawn failed");
            ApiError::new("cli_failed")
        })?;
        let mut c = Collect {
            sum_usage: true,
            ..Collect::default()
        };
        let end = self
            .codex_exchange(&mut rpc, t, host, resume, sent, topic, cancel, &mut c)
            .await;
        self.flush_cli(&mut c, sent, topic);
        rpc.close().await;
        Ok((c, end))
    }

    #[allow(clippy::too_many_arguments)]
    async fn codex_exchange(
        &self,
        rpc: &mut Rpc,
        t: &CliTurn,
        host: &Arc<CoreToolHost>,
        resume: Option<String>,
        sent: &Sent,
        topic: &str,
        cancel: &CancellationToken,
        c: &mut Collect,
    ) -> RunEnd {
        let closed = |e: Closed| match e {
            Closed::Stalled => RunEnd::Stalled,
            Closed::Exited { stderr } => RunEnd::Exited { code: None, stderr },
        };
        let hello =
            json!({"clientInfo": {"name": "optimuslyss", "version": env!("CARGO_PKG_VERSION")}});
        if let Err(e) = rpc.call("initialize", hello, STALL, |_| {}).await {
            return closed(e);
        }
        if rpc.notify("initialized", json!({})).await.is_err() {
            return RunEnd::Exited {
                code: None,
                stderr: String::new(),
            };
        }
        let level = oly_sandbox::isolation_status().level;
        let level = match level {
            oly_domain::policy::IsolationLevel::Full => oly_sandbox::Level::Full,
            oly_domain::policy::IsolationLevel::Partial => oly_sandbox::Level::Partial,
            _ => oly_sandbox::Level::Unavailable,
        };
        let mut params = codex::thread_start_params(&t.work.to_string_lossy(), level);
        // Every command asks; the owner's policy decides (EST-04).
        params["approvalPolicy"] = json!("untrusted");
        params["developerInstructions"] = json!(t.system);
        if let Some(m) = &t.model {
            params["model"] = json!(m);
        }
        params["config"] = json!({"mcp_servers": {oly_agents::bridge::SERVER_NAME: {
            "url": t.bridge_url, "bearer_token_env_var": claude::BRIDGE_TOKEN_ENV}}});
        let thread = match resume {
            Some(id) => {
                // The same settings again: a resumed thread keeps none of them
                // (approvals, sandbox, instructions, the bridge).
                let mut again = params.clone();
                again["threadId"] = json!(id);
                let r = rpc.call("thread/resume", again, STALL, |_| {}).await;
                match r {
                    Ok(Ok(_)) => Some(id),
                    // A thread Codex no longer has: start a new one.
                    Ok(Err(_)) => None,
                    Err(e) => return closed(e),
                }
            }
            None => None,
        };
        let thread = match thread {
            Some(id) => id,
            None => match rpc.call("thread/start", params, STALL, |_| {}).await {
                Ok(Ok(v)) => match v.pointer("/thread/id").and_then(Value::as_str) {
                    Some(id) => id.to_owned(),
                    None => {
                        return RunEnd::Exited {
                            code: None,
                            stderr: "thread/start without an id".into(),
                        };
                    }
                },
                Ok(Err(e)) => {
                    c.error = Some(self.redactor.redact(&e.to_string()));
                    c.end = Some(StopKind::Error);
                    return RunEnd::TurnEnded;
                }
                Err(e) => return closed(e),
            },
        };
        c.session = Some(thread.clone());
        let input = json!({"threadId": thread, "input": [{"type": "text", "text": sent.text}]});
        if rpc.send("turn/start", input).await.is_err() {
            return RunEnd::Exited {
                code: None,
                stderr: String::new(),
            };
        }
        loop {
            let msg = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    let _ = rpc.send("turn/interrupt", json!({"threadId": thread})).await;
                    return RunEnd::Cancelled;
                }
                m = rpc.next(STALL) => m,
            };
            match msg {
                Err(e) => return closed(e),
                Ok(Incoming::Notification { line }) => {
                    let mut ended = false;
                    if let Ok(events) = codex::parse_line(&line) {
                        for ev in events {
                            ended |= matches!(ev, AgentEvent::TurnEnd { .. });
                            if !matches!(ev, AgentEvent::SessionStarted { .. }) {
                                self.on_cli_event(c, ev, sent, topic);
                            }
                        }
                    }
                    if ended {
                        return RunEnd::TurnEnded;
                    }
                }
                Ok(Incoming::Response { result: Err(e), .. }) => {
                    c.error = Some(self.redactor.redact(&e.to_string()));
                    c.end = Some(StopKind::Error);
                    return RunEnd::TurnEnded;
                }
                Ok(Incoming::Response { .. }) => {}
                Ok(Incoming::Request { id, method, params }) => {
                    let decision = self.codex_approval(host, &method, &params, cancel).await;
                    if rpc.reply(id, json!({"decision": decision})).await.is_err() {
                        return RunEnd::Exited {
                            code: None,
                            stderr: String::new(),
                        };
                    }
                }
            }
        }
    }

    /// ACP (`opencode acp`, `agy acp --disable-telemetry`): initialize, new
    /// or loaded session with the bridge as its MCP server, one prompt, and
    /// the permission requests through the policy (decide only).
    #[allow(clippy::too_many_arguments)]
    async fn acp_turn(
        &self,
        vendor: Vendor,
        t: &CliTurn,
        host: &Arc<CoreToolHost>,
        token: &str,
        resume: Option<String>,
        sent: &Sent,
        topic: &str,
        cancel: &CancellationToken,
    ) -> Result<(Collect, RunEnd), ApiError> {
        let args: Vec<std::ffi::OsString> = match vendor {
            Vendor::Antigravity => vec!["acp".into(), "--disable-telemetry".into()],
            _ => vec!["acp".into()],
        };
        let proc = CliProcess {
            exe: t.exe.clone(),
            args,
            cwd: t.work.clone(),
            policy: t.policy.clone(),
            stdin_lines: vec![],
        };
        let mut rpc = Rpc::spawn(&proc).map_err(|e| {
            tracing::warn!(error = %e, "cli spawn failed");
            ApiError::new("cli_failed")
        })?;
        let mut c = Collect::default();
        let end = self
            .acp_exchange(
                &mut rpc, t, host, token, resume, sent, topic, cancel, &mut c,
            )
            .await;
        self.flush_cli(&mut c, sent, topic);
        rpc.close().await;
        Ok((c, end))
    }

    #[allow(clippy::too_many_arguments)]
    async fn acp_exchange(
        &self,
        rpc: &mut Rpc,
        t: &CliTurn,
        host: &Arc<CoreToolHost>,
        token: &str,
        resume: Option<String>,
        sent: &Sent,
        topic: &str,
        cancel: &CancellationToken,
        c: &mut Collect,
    ) -> RunEnd {
        let closed = |e: Closed| match e {
            Closed::Stalled => RunEnd::Stalled,
            Closed::Exited { stderr } => RunEnd::Exited { code: None, stderr },
        };
        let hello = json!({"protocolVersion": 1,
            "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
            "clientInfo": {"name": "optimuslyss", "version": env!("CARGO_PKG_VERSION")}});
        if let Err(e) = rpc.call("initialize", hello, STALL, |_| {}).await {
            return closed(e);
        }
        // The token travels on stdin, never in argv (A-27); ACP takes headers inline.
        let mcp = json!([{"type": "http", "name": oly_agents::bridge::SERVER_NAME,
            "url": t.bridge_url, "headers": [{"name": "Authorization", "value": format!("Bearer {token}")}]}]);
        let cwd = t.work.to_string_lossy().into_owned();
        let mut session = None;
        if let Some(id) = resume {
            let p = json!({"sessionId": id, "cwd": cwd, "mcpServers": mcp});
            match rpc.call("session/load", p, STALL, |_| {}).await {
                Ok(Ok(_)) => session = Some(id),
                Ok(Err(_)) => {} // a session the CLI no longer has: a new one
                Err(e) => return closed(e),
            }
        }
        let session = match session {
            Some(s) => s,
            None => {
                let p = json!({"cwd": cwd, "mcpServers": mcp});
                match rpc.call("session/new", p, STALL, |_| {}).await {
                    Ok(Ok(v)) => match v["sessionId"].as_str() {
                        Some(id) => id.to_owned(),
                        None => {
                            return RunEnd::Exited {
                                code: None,
                                stderr: "session/new without an id".into(),
                            };
                        }
                    },
                    Ok(Err(e)) => {
                        c.error = Some(self.redactor.redact(&e.to_string()));
                        c.end = Some(StopKind::Error);
                        return RunEnd::TurnEnded;
                    }
                    Err(e) => return closed(e),
                }
            }
        };
        c.session = Some(session.clone());
        let mut prompt_text = sent.text.clone();
        if !t.system.is_empty() {
            // ACP has no system prompt: the instructions go first, marked.
            prompt_text = format!(
                "<instructions>\n{}\n</instructions>\n\n{}",
                t.system, sent.text
            );
        }
        let prompt =
            json!({"sessionId": session, "prompt": [{"type": "text", "text": prompt_text}]});
        let id = match rpc.send("session/prompt", prompt).await {
            Ok(id) => id,
            Err(_) => {
                return RunEnd::Exited {
                    code: None,
                    stderr: String::new(),
                };
            }
        };
        loop {
            let msg = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    let _ = rpc.notify("session/cancel", json!({"sessionId": session})).await;
                    return RunEnd::Cancelled;
                }
                m = rpc.next(STALL) => m,
            };
            match msg {
                Err(e) => return closed(e),
                Ok(Incoming::Notification { line }) => {
                    if let Ok(events) = oly_agents::cli::acp::parse_line(&line) {
                        for ev in events {
                            if !matches!(ev, AgentEvent::SessionStarted { .. }) {
                                self.on_cli_event(c, ev, sent, topic);
                            }
                        }
                    }
                }
                Ok(Incoming::Response { id: got, result }) if got == id => {
                    match result {
                        Ok(r) => {
                            let line =
                                json!({"jsonrpc": "2.0", "id": got, "result": r}).to_string();
                            if let Ok(events) = oly_agents::cli::acp::parse_line(&line) {
                                for ev in events {
                                    if !matches!(ev, AgentEvent::SessionStarted { .. }) {
                                        self.on_cli_event(c, ev, sent, topic);
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            c.error = Some(self.redactor.redact(&e.to_string()));
                            c.end = Some(StopKind::Error);
                        }
                    }
                    return RunEnd::TurnEnded;
                }
                Ok(Incoming::Response { .. }) => {}
                Ok(Incoming::Request { id, method, params }) => {
                    let result = if method == "session/request_permission" {
                        self.acp_permission(host, &params, cancel).await
                    } else {
                        // Not offered (fs, terminal): refused.
                        json!({"outcome": {"outcome": "cancelled"}})
                    };
                    if rpc.reply(id, result).await.is_err() {
                        return RunEnd::Exited {
                            code: None,
                            stderr: String::new(),
                        };
                    }
                }
            }
        }
    }

    /// `session/request_permission`: the ACP tool call as the app's own tool,
    /// decided by the policy; the answer picks the CLI's allow or reject option.
    async fn acp_permission(
        &self,
        host: &Arc<CoreToolHost>,
        params: &Value,
        cancel: &CancellationToken,
    ) -> Value {
        let tc = &params["toolCall"];
        let option = |kind: &str| {
            params["options"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|o| o["kind"].as_str() == Some(kind))
                .and_then(|o| o["optionId"].as_str())
                .map(str::to_owned)
        };
        let pick = |allow: bool| match option(if allow { "allow_once" } else { "reject_once" }) {
            Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
            None => json!({"outcome": {"outcome": "cancelled"}}),
        };
        let allowed = match acp_call(tc) {
            AcpAsk::Allow => true,
            AcpAsk::Deny => false,
            AcpAsk::Ask(call) => {
                !host
                    .permit(&call, TurnFlags { tainted: true }, cancel)
                    .await
                    .is_error
            }
        };
        pick(allowed)
    }

    /// An approval request of Codex through the policy (decide only):
    /// `accept` or `decline`. Only commands are understood; file changes
    /// and wider permissions are declined (the sandbox already bounds them).
    async fn codex_approval(
        &self,
        host: &Arc<CoreToolHost>,
        method: &str,
        params: &Value,
        cancel: &CancellationToken,
    ) -> &'static str {
        if method != "item/commandExecution/requestApproval" {
            return "decline";
        }
        let id = params["itemId"].as_str().unwrap_or("codex").to_owned();
        let command = params["command"].as_str().unwrap_or_default();
        let mut input = json!({"argv": ["sh", "-c", command], "network": true});
        if let Some(r) = params["reason"].as_str() {
            input["reason"] = json!(r);
        }
        let call = ToolCall {
            id,
            name: "shell_run".into(),
            input: Ok(input),
            state: None,
        };
        let out = host
            .permit(&call, TurnFlags { tainted: true }, cancel)
            .await;
        if out.is_error { "decline" } else { "accept" }
    }

    fn on_cli_event(&self, c: &mut Collect, ev: AgentEvent, sent: &Sent, topic: &str) {
        match ev {
            AgentEvent::SessionStarted { session_id } => c.session = Some(session_id),
            AgentEvent::TextDelta(t) => {
                let t = self.redactor.redact(&t);
                c.text.push_str(&t);
                self.push_delta(c, StreamKind::Text, t, None, sent, topic);
            }
            AgentEvent::ReasoningDelta(t) => {
                let t = self.redactor.redact(&t);
                c.reasoning.push_str(&t);
                self.push_delta(c, StreamKind::Reasoning, t, None, sent, topic);
            }
            AgentEvent::ToolCall { id, name, input } => {
                let call = claude_call(&id, &name, &input);
                let step = tool_step(&self.redactor, &call, ToolStatus::Running, None);
                c.steps.push(step.clone());
                self.push_delta(c, StreamKind::Tool, String::new(), Some(step), sent, topic);
            }
            AgentEvent::ToolResult {
                id,
                output,
                is_error,
            } => {
                let Some(i) = c.steps.iter().position(|s| s.call_id == id) else {
                    return;
                };
                let out = ToolOutput {
                    text: self.redactor.redact(&output),
                    is_error,
                    provenance: Provenance::Policy,
                    taints: false,
                    info: StepInfo::default(),
                };
                let prev = c.steps[i].clone();
                let call = ToolCall {
                    id: prev.call_id.clone(),
                    name: prev.name.clone(),
                    input: Ok(Value::Null),
                    state: None,
                };
                let status = if is_error {
                    ToolStatus::Failed
                } else {
                    ToolStatus::Done
                };
                let step = ToolStep {
                    target: prev.target.clone(),
                    input_preview: prev.input_preview.clone(),
                    ..tool_step(&self.redactor, &call, status, Some(&out))
                };
                c.steps[i] = step.clone();
                self.push_delta(c, StreamKind::Tool, String::new(), Some(step), sent, topic);
            }
            AgentEvent::Usage(u) => {
                let now = TokenUsage {
                    input: u32_of(u.input_tokens),
                    output: u32_of(u.output_tokens),
                    cache_read: u32_of(u.cache_read_tokens),
                    cache_write: u32_of(u.cache_write_tokens),
                    reasoning: 0,
                };
                c.usage = Some(match (c.sum_usage, c.usage.take()) {
                    (true, Some(was)) => TokenUsage {
                        input: was.input.saturating_add(now.input),
                        output: was.output.saturating_add(now.output),
                        cache_read: was.cache_read.saturating_add(now.cache_read),
                        cache_write: was.cache_write.saturating_add(now.cache_write),
                        reasoning: 0,
                    },
                    _ => now,
                });
            }
            AgentEvent::TurnEnd { reason, .. } => c.end = Some(reason.kind),
            AgentEvent::Error(e) => c.error = Some(self.redactor.redact(&e.message)),
            _ => {}
        }
    }

    /// Text arrives token by token: sent in small batches, as the native stream does.
    fn push_delta(
        &self,
        c: &mut Collect,
        kind: StreamKind,
        text: String,
        tool: Option<ToolStep>,
        sent: &Sent,
        topic: &str,
    ) {
        let flush = tool.is_some();
        c.pending.push(StreamDelta { kind, text, tool });
        let size: usize = c.pending.iter().map(|d| d.text.len()).sum();
        if flush || size >= 64 {
            self.flush_cli(c, sent, topic);
        }
    }

    fn flush_cli(&self, c: &mut Collect, sent: &Sent, topic: &str) {
        if c.pending.is_empty() {
            return;
        }
        self.set_partial(&sent.task_id, &c.text, &c.reasoning);
        self.hub.publish(
            topic,
            now_iso(),
            EventData::TaskStream(StreamBatch {
                task_id: sent.task_id.clone(),
                deltas: std::mem::take(&mut c.pending),
            }),
        );
    }
}

/// Removes a folder when dropped.
pub(crate) struct RemoveDir(pub(crate) PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A stable code for what the CLI said went wrong; never its text.
fn cli_error_code(message: Option<&str>) -> &'static str {
    let m = message.unwrap_or_default().to_ascii_lowercase();
    if m.contains("login")
        || m.contains("logged in")
        || m.contains("authenticat")
        || m.contains("oauth")
    {
        "cli_logged_out"
    } else if m.contains("rate limit") || m.contains("usage limit") || m.contains("limit reached") {
        "waiting_quota"
    } else {
        "cli_failed"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_tools_take_the_shape_of_the_app_tools() {
        let c = claude_call(
            "t1",
            "Bash",
            &json!({"command": "ls -la", "description": "list"}),
        );
        assert_eq!(c.name, "shell_run");
        assert_eq!(c.input.unwrap()["argv"], json!(["sh", "-c", "ls -la"]));
        let c = claude_call(
            "t2",
            "Edit",
            &json!({"file_path": "/w/a.txt", "old_string": "a", "new_string": "b"}),
        );
        assert_eq!(
            (c.name.as_str(), c.input.unwrap()["old"].clone()),
            ("fs_edit", json!("a"))
        );
        let c = claude_call("t3", "Glob", &json!({"pattern": "*.rs"}));
        assert_eq!(c.input.unwrap(), json!({}), "no path: the work folder");
        let c = claude_call("t4", "WebSearch", &json!({"query": "x"}));
        assert_eq!(c.name, "WebSearch");
    }

    #[test]
    fn acp_requests_take_the_shape_of_the_app_tools() {
        let agy = json!({"toolCallId": "id7", "kind": "execute", "title": "touch x",
            "args": {"CommandLine": "touch x"}, "rawInput": {"CommandLine": "touch x"}});
        let AcpAsk::Ask(c) = acp_call(&agy) else {
            panic!("asks")
        };
        assert_eq!(
            (c.name.as_str(), c.input.unwrap()["argv"][2].clone()),
            ("shell_run", json!("touch x"))
        );
        let edit = json!({"toolCallId": "e1", "kind": "edit", "rawInput": {"filePath": "/w/a", "newText": "b"}});
        let AcpAsk::Ask(c) = acp_call(&edit) else {
            panic!("asks")
        };
        assert_eq!(c.name, "fs_write");
        // OpenCode 2.0.5 sends the replacement, and the card shows it.
        let edit = json!({"toolCallId": "e2", "kind": "edit", "rawInput": {"path": "/w/a",
            "filePath": "/w/a", "oldString": "um", "newString": "dois"}});
        let AcpAsk::Ask(c) = acp_call(&edit) else {
            panic!("asks")
        };
        assert_eq!(
            (c.name.as_str(), c.input.unwrap()),
            (
                "fs_edit",
                json!({"path": "/w/a", "old": "um", "new": "dois"})
            )
        );
        assert!(matches!(acp_call(&json!({"kind": "think"})), AcpAsk::Allow));
        assert!(
            matches!(
                acp_call(&json!({"kind": "edit", "rawInput": {}})),
                AcpAsk::Deny
            ),
            "no path: refused"
        );
        assert!(matches!(
            acp_call(&json!({"kind": "other", "title": "x"})),
            AcpAsk::Deny
        ));
    }

    #[test]
    fn cli_errors_become_stable_codes() {
        assert_eq!(
            cli_error_code(Some("Invalid API key · Please run /login")),
            "cli_logged_out"
        );
        assert_eq!(
            cli_error_code(Some("Claude AI usage limit reached|1767225600")),
            "waiting_quota"
        );
        assert_eq!(cli_error_code(Some("boom")), "cli_failed");
        assert_eq!(cli_error_code(None), "cli_failed");
    }
}
