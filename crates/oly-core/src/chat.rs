//! Conversations and the turn (HUB-01, HUB-05, CUS-01, CUS-02).

use std::sync::{Arc, Mutex};

use oly_agents::context::{self, PromptInputs, PromptMemory};
use oly_agents::native::{self, AgentEnd, AgentOutcome, TurnEnd};
use oly_agents::tools::{ToolHost, TurnFlags};
use oly_agents::transcript;
use oly_catalog::cost_musd;
use oly_domain::events::{EventData, StreamBatch, StreamKind, TaskStatus, TaskUpdate, UsageRecord};
use oly_domain::{ApiError, ModelRef, ProviderKind, ProviderStatus, ReasoningEffort};
use oly_providers::{ChatMessage, Role, TurnRequest};
use oly_store::repo::{Page, agents, messages, tasks, threads, usage};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::connector::{provider_error, vendor_label};
use crate::{Core, iso, new_id, now_iso, store_err};

/// What `chat.send` returns.
#[derive(Debug, Clone)]
pub struct Sent {
    pub task_id: String,
    pub thread_id: String,
    /// The user message.
    pub message_id: String,
    /// The agent message, saved now with status `running` and filled at the end.
    pub agent_message_id: String,
    /// The user text as saved (redacted).
    pub text: String,
    /// The thread's agent.
    pub agent_id: String,
    /// The project of the thread, if any (M3).
    pub project_id: Option<String>,
}

/// A turn in flight: its thread, its cancel token and what was sent so far
/// (redacted), so `chat.history` shows the partial answer.
pub(crate) struct Running {
    thread_id: String,
    token: CancellationToken,
    partial: Arc<Mutex<(String, String)>>,
}

impl Core {
    /// The partial answer `chat.history` shows while a turn streams.
    pub(crate) fn set_partial(&self, task_id: &str, text: &str, reasoning: &str) {
        if let Some(r) = self
            .turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(task_id)
        {
            let mut p = r.partial.lock().unwrap_or_else(|e| e.into_inner());
            p.0 = text.to_owned();
            p.1 = reasoning.to_owned();
        }
    }

    /// A turn of one of these threads is running or waiting.
    pub(crate) fn any_turn_in(&self, threads: &[String]) -> bool {
        self.turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|r| threads.contains(&r.thread_id))
    }

    /// Cancels the running turns of these threads (archiving an agent).
    pub(crate) fn cancel_turns_of(&self, threads: &std::collections::HashSet<String>) {
        for r in self
            .turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            if threads.contains(&r.thread_id) {
                r.token.cancel();
            }
        }
    }
}

/// A thread as the model sees it (see `Core::history`).
#[derive(Default)]
pub(crate) struct Thread {
    /// `(stored message id, message)`, oldest first, after the last compaction.
    pub messages: Vec<(String, ChatMessage)>,
    pub summary: Option<context::Summary>,
    /// The last compaction cut less than 20 % (two in a row stall, §3.4).
    pub last_low_gain: bool,
    /// What is replayed holds outside content: the turn starts tainted (A-01).
    pub tainted: bool,
}

/// `max_tokens` when the catalog has none for the model (plan §4: always sent).
const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 8_192;

/// Longest user message accepted (characters).
const MAX_TEXT: usize = 100_000;

impl Core {
    /// `chat.send`: saves the user message and a running task, then runs the
    /// turn in its own task; the answer arrives as events (plan §3).
    pub async fn chat_send(
        self: &Arc<Self>,
        thread_id: Option<String>,
        text: String,
        model: ModelRef,
        reasoning: Option<ReasoningEffort>,
    ) -> Result<Sent, ApiError> {
        self.chat_send_with(thread_id, None, text, Some(model), reasoning)
            .await
    }

    /// `chat.send` (M2): a new thread belongs to `agent_id` (the default agent
    /// when `None`); an existing one keeps its agent, and naming another is
    /// `agent_mismatch` (C-24). No model: the agent's default, else `agent_no_model`.
    pub async fn chat_send_with(
        self: &Arc<Self>,
        thread_id: Option<String>,
        agent_id: Option<String>,
        text: String,
        model: Option<ModelRef>,
        reasoning: Option<ReasoningEffort>,
    ) -> Result<Sent, ApiError> {
        self.start_turn(
            thread_id,
            agent_id,
            text,
            model,
            reasoning,
            tasks::TaskOrigin::default(),
            "app",
        )
        .await
    }

    /// A turn of an agent with its origin (M3): a chat, a project request or
    /// a delegated task. A new thread is created in `origin.project_id` on
    /// `channel`; an existing thread gives its project to the task.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start_turn(
        self: &Arc<Self>,
        thread_id: Option<String>,
        agent_id: Option<String>,
        text: String,
        model: Option<ModelRef>,
        reasoning: Option<ReasoningEffort>,
        mut origin: tasks::TaskOrigin,
        channel: &'static str,
    ) -> Result<Sent, ApiError> {
        if text.trim().is_empty() || text.chars().count() > MAX_TEXT {
            return Err(ApiError::new("invalid_params").with_param("field", "text"));
        }
        let agent_id = match &thread_id {
            Some(t) => {
                let t = t.clone();
                let owner = self
                    .store
                    .read(move |c| threads::agent_of(c, &t))
                    .await
                    .map_err(store_err)?
                    .ok_or_else(thread_not_found)?
                    .unwrap_or_else(|| agents::DEFAULT_ID.to_owned());
                if agent_id.as_ref().is_some_and(|a| *a != owner) {
                    return Err(ApiError::new("agent_mismatch"));
                }
                owner
            }
            None => agent_id.unwrap_or_else(|| agents::DEFAULT_ID.to_owned()),
        };
        let agent = self.agent_row(&agent_id).await?;
        if agent.archived_at.is_some() {
            return Err(ApiError::new("agent_archived"));
        }
        let model = model
            .or(agent.model)
            .ok_or_else(|| ApiError::new("agent_no_model"))?;
        let reasoning = reasoning.or(agent.reasoning);
        // A known key pasted into the chat is neither stored nor sent to a model (req. 8).
        let text = self.redactor.redact(&text);
        let saved_text = text.clone();
        let p = self.provider(&model.provider_id).await?;
        // The policy gate (§8.5): the principal is the root task's.
        self.gate(&p, &origin.principal, crate::gate::DESKTOP)?;
        match p.status {
            ProviderStatus::Detected => return Err(ApiError::new("local_unconfirmed")),
            ProviderStatus::KeyLost => return Err(ApiError::new("key_lost")),
            _ => {}
        }
        if p.secret_id.is_some() {
            self.vault.keys()?;
        }
        let (task_id, message_id, agent_message_id) = (new_id("tsk"), new_id("msg"), new_id("msg"));
        let new_thread = thread_id.is_none();
        if let Some(t) = thread_id.clone() {
            origin.project_id = self
                .store
                .read(move |c| threads::project_of(c, &t))
                .await
                .map_err(store_err)?;
        }
        let thread_id = thread_id.unwrap_or_else(|| new_id("thr"));
        let token = CancellationToken::new();
        {
            let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
            if turns.values().any(|r| r.thread_id == thread_id) {
                return Err(ApiError::new("thread_busy"));
            }
            turns.insert(
                task_id.clone(),
                Running {
                    thread_id: thread_id.clone(),
                    token: token.clone(),
                    partial: Arc::default(),
                },
            );
        }
        let saved = {
            let (thr, tsk, msg, agent_msg) = (
                thread_id.clone(),
                task_id.clone(),
                message_id.clone(),
                agent_message_id.clone(),
            );
            let title: String = text.chars().take(80).collect();
            let input = json!({"model": &model, "reasoning": reasoning});
            let running = turn_json(&task_id, &model, reasoning, TaskStatus::Running, p.billing);
            let owner = agent_id.clone();
            let origin = origin.clone();
            self.store
                .write(move |tx| {
                    if new_thread {
                        threads::create_in(
                            tx,
                            &thr,
                            &owner,
                            origin.project_id.as_deref(),
                            channel,
                        )?;
                        if let Some(parent) = &origin.parent_id {
                            oly_store::repo::workspaces::inherit(tx, &thr, parent)?;
                        }
                    } else {
                        let exists: bool = tx.query_row(
                            "SELECT EXISTS (SELECT 1 FROM threads WHERE id = ?1)",
                            [&thr],
                            |r| r.get(0),
                        )?;
                        if !exists {
                            return Err(rusqlite::Error::InvalidParameterName("thread_id".into()));
                        }
                    }
                    messages::insert(
                        tx,
                        &messages::NewMessage {
                            id: msg,
                            thread_id: thr.clone(),
                            role: messages::Role::User,
                            body: messages::MessageBody {
                                tainted: origin.tainted.then_some(true),
                                ..messages::MessageBody::text(saved_text)
                            },
                        },
                    )?;
                    messages::insert(
                        tx,
                        &messages::NewMessage {
                            id: agent_msg,
                            thread_id: thr.clone(),
                            role: messages::Role::Agent,
                            body: messages::MessageBody {
                                turn: Some(running),
                                ..messages::MessageBody::text("")
                            },
                        },
                    )?;
                    if let Some(project) = &origin.project_id {
                        let kind = if origin.parent_id.is_some() {
                            "delegation"
                        } else {
                            "task.started"
                        };
                        oly_store::repo::projects::timeline_add(
                            tx,
                            project,
                            kind,
                            Some(&owner),
                            &tsk,
                            &title,
                        )?;
                    }
                    tasks::insert_with(
                        tx,
                        &tasks::NewTask {
                            id: tsk,
                            agent_id: owner.clone(),
                            thread_id: Some(thr),
                            title,
                            input,
                            status: TaskStatus::Running,
                        },
                        &origin,
                    )
                })
                .await
        };
        if let Err(e) = saved {
            self.turns
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&task_id);
            return Err(match e {
                oly_store::StoreError::Sqlite(rusqlite::Error::InvalidParameterName(f))
                    if f == "thread_id" =>
                {
                    thread_not_found()
                }
                e => store_err(e),
            });
        }
        let core = self.clone();
        let sent = Sent {
            task_id,
            thread_id,
            message_id,
            agent_message_id,
            text,
            agent_id: agent_id.clone(),
            project_id: origin.project_id.clone(),
        };
        let s = sent.clone();
        let turn = tokio::spawn(async move { core.run(s, model, reasoning, token).await });
        // A panic in the turn must not leave the thread busy until a restart.
        let (core, s) = (self.clone(), sent.clone());
        tokio::spawn(async move {
            if turn.await.is_err() {
                core.crashed(s).await;
            }
        });
        Ok(sent)
    }

    /// The turn task died (panic): fail the task and its message, free the thread.
    pub(crate) async fn crashed(&self, sent: Sent) {
        tracing::error!(task_id = %sent.task_id, "turn task panicked");
        self.turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&sent.task_id);
        self.hub.forget(&format!("task.stream:{}", sent.task_id));
        let error = ApiError::new("internal");
        let (tsk, msg, e) = (
            sent.task_id.clone(),
            sent.agent_message_id.clone(),
            serde_json::to_string(&error).unwrap_or_default(),
        );
        // Only a turn still `running`: a panic after `finish` committed must not
        // turn `done` into `failed` nor send a second `task.updated`.
        let saved = self
            .store
            .write(move |tx| {
                let status: String =
                    tx.query_row("SELECT status FROM tasks WHERE id = ?1", [&tsk], |r| {
                        r.get(0)
                    })?;
                if status != "running" {
                    return Ok(false);
                }
                tasks::set_status(tx, &tsk, TaskStatus::Failed, Some("internal"), None)?;
                tx.execute(
                    "UPDATE messages SET body = json_set(body, '$.turn.status', 'failed',
                         '$.turn.error', json(?2))
                     WHERE id = ?1 AND json_extract(body, '$.turn.status') = 'running'",
                    [&msg, &e],
                )?;
                Ok(true)
            })
            .await;
        match saved {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                let _ = store_err(e);
            }
        }
        self.hub.publish(
            "task.updated",
            now_iso(),
            EventData::TaskUpdated(TaskUpdate {
                task_id: sent.task_id,
                thread_id: sent.thread_id,
                status: TaskStatus::Failed,
                message_id: Some(sent.agent_message_id),
                error: Some(error),
            }),
        );
    }

    pub async fn chat_history(
        &self,
        thread_id: String,
        cursor: Option<String>,
        limit: Option<u32>,
    ) -> Result<Page<messages::MessageRow>, ApiError> {
        let limit = oly_store::repo::page_limit(limit);
        let mut page = self
            .store
            .read(move |c| messages::page(c, &thread_id, cursor.as_deref(), limit))
            .await
            .map_err(store_err)?;
        let turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        for m in &mut page.items {
            let task = m.body.turn.as_ref().and_then(|t| t["task_id"].as_str());
            if let Some(r) = task.and_then(|t| turns.get(t)) {
                let partial = r.partial.lock().unwrap_or_else(|e| e.into_inner());
                m.body.text.clone_from(&partial.0);
                m.body.reasoning_text = (!partial.1.is_empty()).then(|| partial.1.clone());
            }
        }
        drop(turns);
        Ok(page)
    }

    pub async fn thread_list(
        &self,
        cursor: Option<String>,
        limit: Option<u32>,
    ) -> Result<Page<threads::ThreadRow>, ApiError> {
        let limit = oly_store::repo::page_limit(limit);
        self.store
            .read(move |c| threads::list_page(c, cursor.as_deref(), limit))
            .await
            .map_err(store_err)
    }

    pub async fn thread_rename(&self, id: String, title: String) -> Result<(), ApiError> {
        let title = title.trim().to_owned();
        if title.is_empty() || title.chars().count() > 100 {
            return Err(ApiError::new("invalid_params").with_param("field", "title"));
        }
        let found = self
            .store
            .write(move |tx| threads::rename(tx, &id, &title))
            .await
            .map_err(store_err)?;
        found.then_some(()).ok_or_else(thread_not_found)
    }

    /// Refused while a turn runs (`thread_busy`); usage records stay.
    pub async fn thread_delete(&self, id: String) -> Result<(), ApiError> {
        if self
            .turns
            .lock()
            .unwrap()
            .values()
            .any(|r| r.thread_id == id)
        {
            return Err(ApiError::new("thread_busy"));
        }
        let found = self
            .store
            .write(move |tx| threads::delete(tx, &id))
            .await
            .map_err(store_err)?;
        found.then_some(()).ok_or_else(thread_not_found)
    }

    /// `task.cancel`: a finished or unknown task is a no-op.
    pub fn task_cancel(&self, task_id: &str) {
        if let Some(r) = self
            .turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(task_id)
        {
            r.token.cancel();
        }
    }

    pub async fn usage_summary(
        &self,
        group_by: Vec<usage::Group>,
        from: String,
        to: String,
        utc_offset_minutes: i32,
    ) -> Result<usage::Summary, ApiError> {
        self.store
            .read(move |c| usage::summary(c, &group_by, &from, &to, utc_offset_minutes))
            .await
            .map_err(store_err)
    }

    /// The turn: history, provider, stream, then one transaction with the agent
    /// message, the task status and the usage event; events last.
    async fn run(
        self: Arc<Self>,
        sent: Sent,
        model: ModelRef,
        reasoning: Option<ReasoningEffort>,
        token: CancellationToken,
    ) {
        let topic = format!("task.stream:{}", sent.task_id);
        let p = self.provider(&model.provider_id).await;
        // Before the slot: whoever holds one never waits for a folder.
        let folder = self.folder_turn(&sent.thread_id, &token).await;
        // A slot of the subscription first; waiting for it can be cancelled (§8.3).
        let slot = match &p {
            Ok(pp) => {
                self.acquire_slot(pp, (&sent.task_id, &sent.thread_id), &token)
                    .await
            }
            Err(_) => Some(None),
        };
        let outcome = match &p {
            _ if slot.is_none() || folder.is_none() => Ok(AgentOutcome {
                rounds: vec![],
                text: String::new(),
                reasoning: String::new(),
                usage: None,
                steps: vec![],
                end: AgentEnd::Turn(TurnEnd::Cancelled),
                tainted: false,
                duration: std::time::Duration::ZERO,
            }),
            Ok(p) if p.kind == ProviderKind::Cli => {
                self.stream_cli_turn(p, &sent, &model, &token, &topic).await
            }
            Ok(p) => {
                self.stream_turn(p, &sent, &model, reasoning, &token, &topic)
                    .await
            }
            Err(e) => Err(e.clone()),
        };
        let (out, status, error) = match outcome {
            Ok(out) => {
                let (end, brake) = match &out.end {
                    AgentEnd::Turn(t) => (t.clone(), None),
                    AgentEnd::ToolRoundsExceeded => (TurnEnd::Done, Some("tool_rounds_exceeded")),
                    AgentEnd::Stopped(code) => (TurnEnd::Done, Some(*code)),
                };
                let (status, error) = match &end {
                    _ if brake.is_some() => (TaskStatus::Failed, brake.map(ApiError::new)),
                    TurnEnd::Done => (TaskStatus::Done, None),
                    TurnEnd::Cancelled => (TaskStatus::Cancelled, None),
                    TurnEnd::ContentBlocked => {
                        let vendor = p
                            .as_ref()
                            .map(|p| vendor_label(p.vendor))
                            .unwrap_or_default();
                        let e = ApiError::new("content_blocked").with_param("vendor", vendor);
                        (TaskStatus::Failed, Some(e))
                    }
                    TurnEnd::Failed {
                        error,
                        after_first_byte,
                    } => {
                        let p = p.as_ref().expect("streamed, so the provider exists");
                        let mut cx = self.error_context(p);
                        cx.after_first_byte = *after_first_byte;
                        tracing::warn!(
                            status = ?error.status,
                            detail = %error.detail.redact_with(|t| self.redactor.redact(t)),
                            "turn failed"
                        );
                        let mut e = provider_error(error, &cx);
                        if e.code == "model_not_found" {
                            e = e.with_param("model", &model.model_id);
                        }
                        (TaskStatus::Failed, Some(e))
                    }
                };
                (Some(out), status, error)
            }
            Err(e) => (None, TaskStatus::Failed, Some(e)),
        };
        let error = error.map(|e| self.redactor.redact_error(e));
        if let (Some(e), Ok(p)) = (&error, &p)
            && e.code == "local_unreachable"
        {
            let _ = self
                .set_status(&p.id, ProviderStatus::Error, Some(e.code.clone()))
                .await;
        }
        self.publish_after_turn(&sent.thread_id).await;
        drop(folder);
        self.finish(sent, model, reasoning, p.ok(), out, status, error)
            .await;
        self.hub.forget(&topic);
    }

    async fn stream_turn(
        self: &Arc<Self>,
        p: &oly_store::repo::providers::Provider,
        sent: &Sent,
        model: &ModelRef,
        reasoning: Option<ReasoningEffort>,
        token: &CancellationToken,
        topic: &str,
    ) -> Result<AgentOutcome, ApiError> {
        // D6: the socket owner is checked again before every local turn.
        if p.kind == ProviderKind::Local {
            let owner = self
                .connector
                .local_owner(p.base_url.as_deref().unwrap_or_default())
                .await;
            if !self.owner_ok(p, owner, true) {
                self.set_status(&p.id, ProviderStatus::Detected, None)
                    .await?;
                return Err(ApiError::new("local_unconfirmed"));
            }
        }
        let (client, _) = self.client(p).await?;
        let agent = self.agent_row(&sent.agent_id).await?;
        let mut thread = self.history(&sent.thread_id, &sent.message_id).await?;
        let window = self
            .catalog
            .model_meta(p.vendor, &model.model_id)
            .and_then(|m| m.context_window);
        let mut inputs = self
            .prompt_inputs(&agent, &sent.thread_id, &thread, &sent.text)
            .await?;
        let mut built = context::build(&inputs);
        let mut compacted = None;
        if let Some(w) = window
            && u64::from(built.tokens) * 100
                > u64::from(w) * u64::from(context::COMPACT_ABOVE_PERCENT)
        {
            if self
                .compact(sent, &mut thread, w, built.tokens, token)
                .await?
            {
                compacted = thread.summary.as_ref().map(|s| s.message_id.clone());
                inputs = self
                    .prompt_inputs(&agent, &sent.thread_id, &thread, &sent.text)
                    .await?;
                // The system is rebuilt whole after a compaction (§3.4).
                inputs.snapshot = None;
                built = context::build(&inputs);
            }
            if built.tokens > w {
                return Err(ApiError::new("context_length_exceeded"));
            }
        }
        // Outside content already in the prompt taints the turn from its start.
        let tainted = thread.tainted || inputs.core.iter().chain(&inputs.recall).any(|m| m.tainted);
        // The system stays as built until the instructions change, so the
        // provider's prompt cache keeps working (SRS §10.1).
        if inputs.snapshot.as_ref() != Some(&built.snapshot)
            && let Ok(v) = serde_json::to_value(&built.snapshot)
        {
            let thread = sent.thread_id.clone();
            self.store
                .write(move |tx| threads::context_set(tx, &thread, &v))
                .await
                .map_err(store_err)?;
        }
        self.hub.publish(
            "thread.context",
            now_iso(),
            EventData::ThreadContext(oly_domain::events::ThreadContext {
                thread_id: sent.thread_id.clone(),
                used_tokens: built.tokens,
                window,
                compacted_message_id: compacted,
            }),
        );
        let max_output_tokens = self
            .catalog
            .model_meta(p.vendor, &model.model_id)
            .and_then(|m| m.max_output)
            .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS);
        let (work_dir, session) = self.turn_folder(&sent.thread_id, &agent).await?;
        // In a repository the owner does not trust, the very first command could run
        // what the repository says (a build script, git's own configuration).
        let tainted = tainted || session.as_ref().is_some_and(|s| !s.trusted);
        let mut system = built.system;
        if let Some(s) = &session {
            system.push_str(&s.note);
        }
        let host = crate::tool_host::CoreToolHost {
            core: self.clone(),
            agent_id: agent.id.clone(),
            task_id: sent.task_id.clone(),
            thread_id: sent.thread_id.clone(),
            work_dir,
            session,
            direct: agent.direct,
            exec: agent.exec_enabled,
            budget: std::sync::Mutex::default(),
            denials: std::sync::atomic::AtomicU32::new(0),
            refused: Default::default(),
            stopped: Default::default(),
            mcp_tools: self.bound_tools(&agent.id).await,
            team: self.team_ctx(sent).await,
        };
        let req = TurnRequest {
            model: model.model_id.clone(),
            system: Some(system),
            messages: built.messages,
            max_output_tokens: Some(max_output_tokens),
            reasoning,
            tools: host.specs(),
        };
        let task_id = sent.task_id.clone();
        let partial = self
            .turns
            .lock()
            .unwrap()
            .get(&task_id)
            .map(|r| r.partial.clone())
            .unwrap_or_default();
        Ok(native::run_agent(
            &*client.model,
            req,
            &host,
            TurnFlags { tainted },
            token,
            &self.redactor,
            |b| {
                {
                    let mut partial = partial.lock().unwrap_or_else(|e| e.into_inner());
                    for d in &b.deltas {
                        match d.kind {
                            StreamKind::Reasoning => partial.1.push_str(&d.text),
                            _ => partial.0.push_str(&d.text),
                        }
                    }
                }
                self.hub.publish(
                    topic,
                    iso(b.first_at),
                    EventData::TaskStream(StreamBatch {
                        task_id: task_id.clone(),
                        deltas: b.deltas,
                    }),
                );
            },
        )
        .await)
    }

    /// The thread as the model sees it, without the message being answered:
    /// what comes after the last compaction (and its summary), agent turns with
    /// tools replayed from their saved rounds. Each message keeps the id of the
    /// stored message it comes from (a compaction cuts at one).
    pub(crate) async fn history(&self, thread_id: &str, skip: &str) -> Result<Thread, ApiError> {
        let (thread_id, skip) = (thread_id.to_owned(), skip.to_owned());
        self.store
            .read(move |c| {
                let mut pages = Vec::new();
                let mut cursor = None;
                loop {
                    let page = messages::page(c, &thread_id, cursor.as_deref(), 200)?;
                    pages.push(page.items);
                    match page.next_cursor {
                        Some(next) => cursor = Some(next),
                        None => break,
                    }
                }
                let mut thread = Thread::default();
                for m in pages.into_iter().rev().flatten() {
                    if m.id == skip {
                        // Written by a tainted coordinator: the member starts tainted.
                        thread.tainted |= m.body.tainted == Some(true);
                        continue;
                    }
                    if m.role == messages::Role::System {
                        let Some(cx) = &m.body.compaction else {
                            continue;
                        };
                        let covers = cx
                            .get("covers_until")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if let Some(at) = thread.messages.iter().rposition(|(id, _)| id == covers) {
                            thread.messages.drain(..=at);
                        }
                        let untrusted = cx
                            .get("untrusted")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(true);
                        thread.summary = Some(context::Summary {
                            message_id: m.id.clone(),
                            text: m.body.text.clone(),
                            trust: if untrusted {
                                context::Trust::Untrusted
                            } else {
                                context::Trust::User
                            },
                        });
                        thread.tainted |= untrusted;
                        thread.last_low_gain = cx
                            .get("low_gain")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        continue;
                    }
                    // Turns saved before the flag existed: any tool output counts.
                    thread.tainted |= m.body.tainted.unwrap_or(m.body.rounds.is_some());
                    if let Some(rounds) = m
                        .body
                        .rounds
                        .as_ref()
                        .and_then(|r| transcript::SavedRounds::decode(r).ok())
                    {
                        let id = m.id.clone();
                        thread.messages.extend(
                            transcript::to_messages(&rounds)
                                .into_iter()
                                .map(|x| (id.clone(), x)),
                        );
                        continue;
                    }
                    // A failed or empty turn has nothing to replay.
                    if m.body.text.is_empty() {
                        continue;
                    }
                    let role = match m.role {
                        messages::Role::User => Role::User,
                        _ => Role::Assistant,
                    };
                    thread
                        .messages
                        .push((m.id, ChatMessage::text(role, m.body.text)));
                }
                Ok(thread)
            })
            .await
            .map_err(store_err)
    }

    /// §3.4: above 75 % of the window, the oldest part goes to a summary by the
    /// utility model. `Ok(false)`: nothing done (no utility model, or nothing to cut).
    pub(crate) async fn compact(
        self: &Arc<Self>,
        sent: &Sent,
        thread: &mut Thread,
        window: u32,
        used: u32,
        token: &CancellationToken,
    ) -> Result<bool, ApiError> {
        let Some(utility) = self.settings_get().await?.utility_model else {
            return Ok(false);
        };
        // The previous summary is summarised again with what follows it.
        let mut seen: Vec<ChatMessage> = Vec::new();
        if let Some(sm) = &thread.summary {
            seen.push(ChatMessage::text(
                Role::User,
                context::envelope("compaction", sm.trust, &sm.text),
            ));
        }
        let offset = seen.len();
        seen.extend(thread.messages.iter().map(|(_, m)| m.clone()));
        let Some(plan) = context::plan_compaction(&seen, window, used) else {
            return Ok(false);
        };
        let cut = plan.keep_from.saturating_sub(offset);
        let Some(covers_until) = cut.checked_sub(1).map(|i| thread.messages[i].0.clone()) else {
            return Ok(false);
        };
        let p = self.provider(&utility.provider_id).await?;
        let (client, _) = self.client(&p).await?;
        let failed = || ApiError::new("utility_model_failed");
        let out = native::run_turn(
            &*client.model,
            context::compaction_request(&plan, &utility.model_id),
            token,
            &self.redactor,
            |_| {},
        )
        .await;
        if !matches!(out.end, TurnEnd::Done) || out.text.trim().is_empty() {
            return Err(failed());
        }
        self.record_usage(&p, &utility, out.usage, out.duration, sent)
            .await;
        let summary = self.redactor.redact(&out.text);
        let after = context::estimate_tokens(&summary);
        let low = context::low_gain(plan.tokens_before, after);
        if context::check_progress(plan.tokens_before, after, u32::from(thread.last_low_gain))
            .is_err()
        {
            return Err(ApiError::new("compaction_stalled"));
        }
        let untrusted = plan.trust == context::Trust::Untrusted;
        let id = new_id("msg");
        let body = messages::MessageBody {
            compaction: Some(json!({
                "tokens_before": plan.tokens_before, "tokens_after": after,
                "untrusted": untrusted, "covers_until": covers_until, "low_gain": low,
            })),
            ..messages::MessageBody::text(summary.clone())
        };
        let (mid, thr) = (id.clone(), sent.thread_id.clone());
        self.store
            .write(move |tx| {
                messages::insert(
                    tx,
                    &messages::NewMessage {
                        id: mid,
                        thread_id: thr,
                        role: messages::Role::System,
                        body,
                    },
                )
            })
            .await
            .map_err(store_err)?;
        thread.messages.drain(..cut);
        thread.summary = Some(context::Summary {
            message_id: id,
            text: summary,
            trust: plan.trust,
        });
        thread.last_low_gain = low;
        Ok(true)
    }

    /// Records a utility-model call (a compaction) under the turn's task.
    async fn record_usage(
        &self,
        p: &oly_store::repo::providers::Provider,
        model: &ModelRef,
        usage: Option<oly_domain::TokenUsage>,
        duration: std::time::Duration,
        sent: &Sent,
    ) {
        let Some(u) = usage else { return };
        let price = self.catalog.price(p.vendor, &model.model_id);
        let cost = price.and_then(|pr| cost_musd(&u, &pr));
        let row = usage::NewUsage {
            id: new_id("use"),
            at: now_iso(),
            provider_id: p.id.clone(),
            vendor: p.vendor,
            model_id: model.model_id.clone(),
            billing: p.billing,
            agent_id: Some(sent.agent_id.clone()),
            task_id: Some(sent.task_id.clone()),
            usage: u,
            duration_ms: u32::try_from(duration.as_millis()).unwrap_or(u32::MAX),
            est_cost_musd: cost,
            price_version: price.map(|_| self.catalog.version().to_owned()),
        };
        if let Err(e) = self.store.write(move |tx| usage::insert(tx, &row)).await {
            let _ = store_err(e);
        }
    }

    /// Identity, confirmed instructions, core memories in the budget and up to
    /// three recalls for the user's text (plan §3.3).
    pub(crate) async fn prompt_inputs(
        &self,
        agent: &agents::AgentRow,
        thread_id: &str,
        thread: &Thread,
        user_text: &str,
    ) -> Result<PromptInputs, ApiError> {
        let (id, budget, text) = (
            agent.id.clone(),
            agent.memory_budget_tokens,
            user_text.to_owned(),
        );
        let tid = thread_id.to_owned();
        let (instructions, core, recall, snapshot) = self
            .store
            .read(move |c| {
                let snapshot = threads::context_get(c, &tid)?;
                let instructions = agents::confirmed_instructions(c, &id)?;
                let (core, _) = oly_store::repo::memory::core_for_prompt(c, &id, budget)?;
                let hits = oly_store::repo::memory::search(c, &id, &text, None, 10)?;
                Ok((instructions, core, hits.items, snapshot))
            })
            .await
            .map_err(store_err)?;
        let prompt = |m: &oly_store::repo::memory::MemoryRow| PromptMemory {
            id: m.id.clone(),
            body: m.body.clone(),
            updated_at: m.updated_at.clone(),
            author_is_user: m.author == oly_store::repo::memory::Author::User,
            tainted: m.tainted,
        };
        let core_ids: Vec<&str> = core.iter().map(|m| m.id.as_str()).collect();
        let mut used = 0;
        let recall: Vec<PromptMemory> = recall
            .iter()
            .map(|(m, _)| m)
            .filter(|m| !core_ids.contains(&m.id.as_str()))
            .take_while(|m| {
                used += m.tokens;
                used <= context::RECALL_MAX_TOKENS
            })
            .take(context::RECALL_MAX)
            .map(prompt)
            .collect();
        Ok(PromptInputs {
            name: agent.name.clone(),
            role: agent.role.clone(),
            description: agent.description.clone(),
            instructions,
            core: core.iter().map(prompt).collect(),
            recall,
            // A snapshot of another version is ignored: the system is rebuilt.
            snapshot: snapshot.and_then(|v| serde_json::from_value(v).ok()),
            summary: thread.summary.clone(),
            history: thread.messages.iter().map(|(_, m)| m.clone()).collect(),
            user_text: user_text.to_owned(),
        })
    }

    fn error_context(
        &self,
        p: &oly_store::repo::providers::Provider,
    ) -> crate::connector::ErrorContext {
        crate::connector::ErrorContext {
            vendor: p.vendor,
            host: self
                .connector
                .endpoint(p.vendor, p.base_url.as_deref())
                .map(|e| e.host)
                .unwrap_or_default(),
            local: p.kind == ProviderKind::Local,
            adding: false,
            after_first_byte: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish(
        &self,
        sent: Sent,
        model: ModelRef,
        reasoning: Option<ReasoningEffort>,
        p: Option<oly_store::repo::providers::Provider>,
        out: Option<AgentOutcome>,
        status: TaskStatus,
        error: Option<ApiError>,
    ) {
        let usage = out.as_ref().and_then(|o| o.usage);
        let duration_ms = out.as_ref().map_or(0, |o| {
            u32::try_from(o.duration.as_millis()).unwrap_or(u32::MAX)
        });
        let billing = p
            .as_ref()
            .map_or(oly_domain::Billing::Metered, |p| p.billing);
        let price = p
            .as_ref()
            .and_then(|p| self.catalog.price(p.vendor, &model.model_id));
        // Never invented (CUS-02): no usage or no price → no cost.
        let cost = usage.zip(price).and_then(|(u, pr)| cost_musd(&u, &pr));
        let price_version = price.map(|_| self.catalog.version().to_owned());
        let at = now_iso();
        let usage_id = new_id("use");
        let agent_msg = sent.agent_message_id.clone();
        let mut turn = turn_json(&sent.task_id, &model, reasoning, status, billing);
        turn["error"] = json!(error);
        turn["usage"] = json!(usage);
        turn["est_cost_musd"] = json!(cost.and_then(|c| u32::try_from(c).ok()));
        turn["price_version"] = json!(price_version);
        turn["duration_ms"] = json!(duration_ms);
        if let Some(o) = out.as_ref().filter(|o| !o.steps.is_empty()) {
            turn["tools"] = json!(o.steps);
        }
        let tainted = out.as_ref().map(|o| o.tainted);
        let (text, reasoning_text, rounds) = out
            .map(|o| {
                // Saved only when the turn called tools: plain answers stay text.
                let rounds = o
                    .rounds
                    .iter()
                    .any(|r| !r.calls.is_empty())
                    .then(|| serde_json::to_value(transcript::SavedRounds::new(o.rounds)).ok())
                    .flatten();
                (
                    o.text,
                    (!o.reasoning.is_empty()).then_some(o.reasoning),
                    rounds,
                )
            })
            .unwrap_or_default();
        let new_usage = match (usage, &p) {
            (Some(u), Some(p)) => Some(usage::NewUsage {
                id: usage_id.clone(),
                at: at.clone(),
                provider_id: p.id.clone(),
                vendor: p.vendor,
                model_id: model.model_id.clone(),
                billing,
                agent_id: Some(sent.agent_id.clone()),
                task_id: Some(sent.task_id.clone()),
                usage: u,
                duration_ms,
                est_cost_musd: cost,
                price_version: price_version.clone(),
            }),
            _ => None,
        };
        let recorded = new_usage.is_some();
        let (tsk, msg, code) = (
            sent.task_id.clone(),
            agent_msg.clone(),
            error.as_ref().map(|e| e.code.clone()),
        );
        let body = messages::MessageBody {
            v: messages::BODY_VERSION,
            text,
            reasoning_text,
            turn: Some(turn),
            rounds,
            compaction: None,
            tainted,
        };
        let project = sent.project_id.clone();
        let agent = sent.agent_id.clone();
        let saved = self
            .store
            .write(move |tx| {
                set_body(tx, &msg, &body)?;
                tasks::set_status(tx, &tsk, status, code.as_deref(), None)?;
                if let Some(project) = &project {
                    let (kind, summary) = match status {
                        TaskStatus::Done => ("task.done", body.text.clone()),
                        TaskStatus::Cancelled => ("task.cancelled", String::new()),
                        _ => ("task.failed", code.clone().unwrap_or_default()),
                    };
                    oly_store::repo::projects::timeline_add(
                        tx,
                        project,
                        kind,
                        Some(&agent),
                        &tsk,
                        &summary,
                    )?;
                }
                if let Some(u) = &new_usage {
                    usage::insert(tx, u)?;
                }
                Ok(())
            })
            .await;
        self.turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&sent.task_id);
        let (status, message_id, error) = match saved {
            Ok(()) => (status, Some(agent_msg), error),
            Err(e) => (TaskStatus::Failed, None, Some(store_err(e))),
        };
        self.hub.publish(
            "task.updated",
            now_iso(),
            EventData::TaskUpdated(TaskUpdate {
                task_id: sent.task_id.clone(),
                thread_id: sent.thread_id,
                status,
                message_id,
                error,
            }),
        );
        if recorded && let (Some(u), Some(p)) = (usage, p) {
            self.hub.publish(
                "usage.recorded",
                at.clone(),
                EventData::UsageRecorded(UsageRecord {
                    id: usage_id,
                    at,
                    model,
                    billing: p.billing,
                    usage: u,
                    duration_ms,
                    est_cost_musd: cost.and_then(|c| u32::try_from(c).ok()),
                    price_version,
                }),
            );
        }
    }
}

/// The `oly_api::Turn` fields, as `messages.body.turn` (the store keeps it as JSON).
fn turn_json(
    task_id: &str,
    model: &ModelRef,
    reasoning: Option<ReasoningEffort>,
    status: TaskStatus,
    billing: oly_domain::Billing,
) -> serde_json::Value {
    json!({
        "task_id": task_id,
        "model": model,
        "reasoning": reasoning,
        "status": status,
        "error": null,
        "usage": null,
        "billing": billing,
        "est_cost_musd": null,
        "price_version": null,
        "duration_ms": 0,
    })
}

/// shortcut: `oly_store::repo::messages` has no update; move these two there.
fn set_body(
    tx: &rusqlite::Connection,
    id: &str,
    body: &messages::MessageBody,
) -> rusqlite::Result<()> {
    let body = serde_json::to_string(body)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    tx.execute(
        "UPDATE messages SET body = ?2 WHERE id = ?1",
        rusqlite::params![id, body],
    )
    .map(drop)
}

/// At start, before any turn: agent messages left `running` by a crash become
/// `failed` with `interrupted`, like their tasks (`fail_running_at_start`).
pub(crate) fn fail_running_messages(tx: &rusqlite::Connection) -> rusqlite::Result<usize> {
    tx.execute(
        "UPDATE messages SET body = json_set(body, '$.turn.status', 'failed',
             '$.turn.error', json(?1))
         WHERE role = 'agent' AND json_extract(body, '$.turn.status') = 'running'",
        [serde_json::to_string(&ApiError::new("interrupted")).unwrap_or_default()],
    )
}

fn thread_not_found() -> ApiError {
    ApiError::new("not_found").with_param("kind", "thread")
}
