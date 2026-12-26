//! Conversation with the native agent runtime (M1).

use oly_domain::events::ToolStep;
use oly_domain::{Billing, ModelRef, ReasoningEffort, TokenUsage};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ApiError, CallContext, Empty, TaskStatus};

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ChatSendParams {
    /// `None` starts a new thread.
    pub thread_id: Option<String>,
    /// Agent of a new thread; `None` is the default agent. Ignored with
    /// `thread_id`: the agent is fixed after the first message (C-24); a different
    /// one is `agent_mismatch`. Archived: `agent_archived`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub agent_id: Option<String>,
    pub text: String,
    /// Model for this message; switching it mid-thread keeps the history
    /// (HUB-05). `None` (M2): the agent's default model, else `agent_no_model`.
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
}

/// The turn runs in the background; its deltas arrive on `task.stream:<task_id>`
/// and its end on `task.updated`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ChatSent {
    pub task_id: String,
    pub thread_id: String,
    /// The user message just saved.
    pub message_id: String,
    /// Its text as saved: a known key pasted into it is already `[REDACTED]`.
    /// Always sent by the core; optional in the type so older clients and the
    /// interface's mock keep compiling (additive change).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ChatHistoryParams {
    pub thread_id: String,
    /// Opaque; `None` for the newest page.
    pub cursor: Option<String>,
    /// Default 50, max 200 (SRS §7.1).
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    User,
    Agent,
    /// A compaction summary (M2): the interface shows a divider with "Ver resumo".
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Message {
    pub id: String,
    pub role: MessageRole,
    /// For a stopped or failed turn, what arrived before the end.
    pub text: String,
    /// Reasoning text, when the vendor sends it (summarised by most).
    pub reasoning_text: Option<String>,
    /// Agent messages only.
    pub turn: Option<Turn>,
    /// `system` messages only (M2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub compaction: Option<Compaction>,
    pub created_at: String,
}

/// A compaction of the thread's context (SRS §10.1, C-10). The messages it
/// covers stay in the history; only the model stops receiving them.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Compaction {
    pub tokens_before: u32,
    pub tokens_after: u32,
    /// The summary came from untrusted content and goes to the model as such (A-03).
    pub untrusted: bool,
}

/// How an agent message was produced (design L3).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Turn {
    pub task_id: String,
    pub model: ModelRef,
    pub reasoning: Option<ReasoningEffort>,
    /// `running` while the turn runs (its message is already in `chat.history`),
    /// then `done`, `failed` or `cancelled` ("parada por você").
    pub status: TaskStatus,
    /// Already redacted.
    pub error: Option<ApiError>,
    /// What the provider reported; `None` when it reported nothing (e.g. stopped early).
    pub usage: Option<TokenUsage>,
    /// `local` means free; `metered` with no cost means "sem preço" (CUS-02).
    pub billing: Billing,
    /// Micro-USD.
    pub est_cost_musd: Option<u32>,
    pub price_version: Option<String>,
    pub duration_ms: u32,
    /// Tool steps of the turn, in order (M2, C-23).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub tools: Option<Vec<ToolStep>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct MessagePage {
    /// Oldest first within the page.
    pub messages: Vec<Message>,
    /// Older messages; `None` at the start of the thread.
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ThreadListParams {
    pub cursor: Option<String>,
    pub limit: Option<u32>,
    /// Only this agent's threads (M2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub agent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ThreadSummary {
    pub id: String,
    /// Set by `thread.rename`, else the first user message cut to 80 characters.
    pub title: String,
    /// Time of the last message.
    pub updated_at: String,
    /// The first thread's is the default for a new one ("último usado").
    pub last_model: Option<ModelRef>,
    /// A turn is running.
    pub busy: bool,
    /// The thread's agent (M2); the interface joins name and icon from `agent.list`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub agent_id: Option<String>,
    /// A tool call of this thread waits for an approval (M2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub pending_approvals: Option<u32>,
    /// A project session (M3): its project and folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub workspace_id: Option<String>,
    /// The worktree's branch; absent in the project's own folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub branch: Option<String>,
    /// The session uses a model with no bot: its agent is in no list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub direct: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ThreadPage {
    /// Most recently updated first.
    pub threads: Vec<ThreadSummary>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ThreadRef {
    pub thread_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ThreadRenameParams {
    pub thread_id: String,
    /// 1 to 100 characters.
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TaskRef {
    pub task_id: String,
}

/// `chat.send`: saves the user message and starts a turn (SRS §7.2).
pub async fn chat_send(ctx: &CallContext, params: ChatSendParams) -> Result<ChatSent, ApiError> {
    let sent = ctx
        .core
        .chat_send_with(
            params.thread_id,
            params.agent_id,
            params.text,
            params.model,
            params.reasoning,
        )
        .await?;
    Ok(ChatSent {
        task_id: sent.task_id,
        thread_id: sent.thread_id,
        message_id: sent.message_id,
        text: Some(sent.text),
    })
}

/// `chat.history`. The agent message of a running turn comes with `turn.status`
/// `running` and the text sent so far.
pub async fn chat_history(
    ctx: &CallContext,
    params: ChatHistoryParams,
) -> Result<MessagePage, ApiError> {
    use oly_core::repo::messages::Role;
    let page = ctx
        .core
        .chat_history(params.thread_id, params.cursor, params.limit)
        .await?;
    let messages = page
        .items
        .into_iter()
        .map(|m| {
            Ok(Message {
                id: m.id,
                role: match m.role {
                    Role::User => MessageRole::User,
                    Role::Agent => MessageRole::Agent,
                    Role::System => MessageRole::System,
                },
                compaction: m.body.compaction.as_ref().map(|c| Compaction {
                    tokens_before: c["tokens_before"].as_u64().unwrap_or(0) as u32,
                    tokens_after: c["tokens_after"].as_u64().unwrap_or(0) as u32,
                    untrusted: c["untrusted"].as_bool().unwrap_or(true),
                }),
                text: m.body.text,
                reasoning_text: m.body.reasoning_text,
                turn: m
                    .body
                    .turn
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|_| ApiError::new("internal"))?,
                created_at: m.created_at,
            })
        })
        .collect::<Result<_, ApiError>>()?;
    Ok(MessagePage {
        messages,
        next_cursor: page.next_cursor,
    })
}

/// `thread.list`.
pub async fn thread_list(
    ctx: &CallContext,
    params: ThreadListParams,
) -> Result<ThreadPage, ApiError> {
    let page = ctx.core.thread_list(params.cursor, params.limit).await?;
    Ok(ThreadPage {
        threads: page
            .items
            .into_iter()
            .map(|t| ThreadSummary {
                id: t.id,
                title: t.title,
                updated_at: t.updated_at,
                last_model: t.last_model,
                busy: t.busy,
                agent_id: t.agent_id,
                pending_approvals: Some(t.pending_approvals),
                project_id: t.project_id,
                workspace_id: t.workspace_id,
                branch: t.branch,
                direct: Some(t.direct),
            })
            .collect(),
        next_cursor: page.next_cursor,
    })
}

/// `thread.rename`.
pub async fn thread_rename(
    ctx: &CallContext,
    params: ThreadRenameParams,
) -> Result<Empty, ApiError> {
    ctx.core
        .thread_rename(params.thread_id, params.title)
        .await?;
    Ok(Empty {})
}

/// `thread.delete`: deletes the thread, its messages and tasks; usage records stay
/// (CUS-01). Refused with `thread_busy` while a turn runs.
pub async fn thread_delete(ctx: &CallContext, params: ThreadRef) -> Result<Empty, ApiError> {
    ctx.core.thread_delete(params.thread_id).await?;
    Ok(Empty {})
}

/// `task.cancel`: stops the turn (the HTTP stream is dropped) and saves the
/// partial answer. Cancelling a finished task is a no-op.
pub async fn task_cancel(ctx: &CallContext, params: TaskRef) -> Result<Empty, ApiError> {
    // A cancelled task takes the tasks delegated under it along (PRJ-03).
    ctx.core.cancel_tree(&params.task_id).await;
    ctx.core.task_cancel(&params.task_id);
    Ok(Empty {})
}
