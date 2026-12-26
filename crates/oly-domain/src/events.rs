//! Events from the core to the interface (SRS §7.3). They live here, not in
//! `oly-api`, because the core publishes them and never depends on `oly-api`
//! (SRS §4). The hosts carry them over a Tauri `Channel` or WebSocket notifications.

use std::sync::Arc;

use crate::policy::{Approval, McpState};
use crate::{ApiError, Billing, ModelRef, ProviderStatus, TokenUsage};
use serde::{Deserialize, Serialize};
use specta::Type;

/// Envelope of every event: `{topic, seq, at, data}` (SRS §7.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct CoreEvent {
    /// `task.stream:<task_id>`, `task.updated`, `usage.recorded`, `provider.status`,
    /// `vault.status`, `approval.requested`, `approval.decided`, `mcp.status`,
    /// `mcp.log:<server_id>`, `memory.changed`, `thread.context`.
    pub topic: String,
    /// Per topic (each `task.stream:<id>` is its own topic): the first event of a
    /// topic has `seq == 1` and each next one adds 1. A gap means events were
    /// dropped and the interface reloads the state with the matching command.
    pub seq: u32,
    /// UTC, ISO-8601 with milliseconds. For `task.stream`, when the core received the
    /// batch's first delta, so the interface can measure delta-to-paint (SRS §12.2).
    pub at: String,
    pub data: EventData,
}

/// Payload, tagged by `kind` so the interface can switch on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum EventData {
    /// Topic `task.stream:<task_id>`: deltas coalesced every 16–33 ms (SRS §12.2).
    TaskStream(StreamBatch),
    /// Topic `task.updated`.
    TaskUpdated(TaskUpdate),
    /// Topic `usage.recorded`: one per model turn (CUS-01).
    UsageRecorded(UsageRecord),
    /// Topic `provider.status`.
    ProviderStatus(ProviderStatusChange),
    /// Topic `vault.status`: the master key became available, locked or lost.
    VaultStatus(VaultStatus),
    /// Topic `approval.requested`: a tool call waits for the owner (EST-04).
    ApprovalRequested(Approval),
    /// Topic `approval.decided`: approved, denied, expired or cancelled.
    ApprovalDecided(Approval),
    /// Topic `mcp.status`.
    McpStatus(McpStatusChange),
    /// Topic `mcp.log:<server_id>`: new log lines, already redacted (C-20).
    McpLog(McpLogBatch),
    /// Topic `memory.changed`: an agent (or the user) changed a memory (C-9).
    MemoryChanged(MemoryChange),
    /// Topic `thread.context`: window use after each turn, and compactions (C-10).
    ThreadContext(ThreadContext),
    /// M3: agents running on a subscription and waiting for a slot (HUB-06).
    SlotUsage(SlotUsage),
}

/// `slot.usage`: how many agents run on one subscription, its limit, and how
/// many wait (SRS §8.3, HUB-06).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct SlotUsage {
    pub vendor: crate::Vendor,
    pub running: u32,
    pub limit: u32,
    pub queued: u32,
}

/// State of the instance's master key (SRS ADR-08, threat model M1 S-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum VaultState {
    /// The key is loaded; secrets can be opened.
    Unlocked,
    /// Password mode: waiting for `vault.unlock`.
    Locked,
    /// No OS vault on this desktop and no password yet: `vault.set_password` creates the key.
    NeedsPassword,
    /// The OS vault did not answer (locked keyring, service down). Retry; never a new key.
    KeyringUnavailable,
    /// Secrets exist but their key is gone. Nothing is deleted; keys are pasted again.
    KeyLost,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct VaultStatus {
    pub state: VaultState,
    /// `os_keyring`, `password`, `file` or `env`.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct StreamBatch {
    pub task_id: String,
    /// In arrival order; consecutive deltas of the same kind are already merged.
    pub deltas: Vec<StreamDelta>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct StreamDelta {
    pub kind: StreamKind,
    /// `text`/`reasoning`: the delta. `tool_call`/`tool_result`: one redacted
    /// line for the activity row (`fs_read docs/a.md`), never the whole output.
    pub text: String,
    /// Set on `tool` deltas only; never merged with a neighbour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub tool: Option<ToolStep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StreamKind {
    Text,
    Reasoning,
    /// A tool step started or changed state (M2): `text` is empty and `tool`
    /// carries the step; the interface replaces the step with the same `call_id`.
    Tool,
}

/// One tool call as the interface shows it, live in the stream and saved in
/// `Turn.tools` (design 5.10.3, C-23). Inputs and outputs are previews: cut to
/// 40 lines or 4 KiB and redacted by the core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ToolStep {
    pub call_id: String,
    /// `fs_read`, `shell_run`, `memory_save`, `mcp__<server>__<tool>`.
    pub name: String,
    pub kind: ToolKind,
    /// Path, command line, memory id or `<server>/<tool>`, for the step line.
    pub target: String,
    pub status: ToolStatus,
    pub input_preview: Option<String>,
    pub output_preview: Option<String>,
    /// Size of the whole output, when it was cut.
    pub output_bytes: Option<u32>,
    pub duration_ms: Option<u32>,
    /// `shell_run` only.
    pub exit_code: Option<i32>,
    /// Set while `waiting_approval`, and after, to link the card.
    pub approval_id: Option<String>,
    /// The audit record of this call ("Ver na auditoria").
    pub audit_seq: Option<u32>,
    /// Why it failed or was denied, as a stable code (`outside_grants`,
    /// `forbidden_path`, `mcp_tool_failed`...), already redacted.
    pub error: Option<ApiError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolKind {
    File,
    Command,
    Memory,
    Mcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolStatus {
    Running,
    WaitingApproval,
    Done,
    /// The tool ran and failed.
    Failed,
    /// Refused by the policy (audited as `deny`).
    Denied,
    /// Refused by the owner, or the approval expired.
    DeniedByUser,
    /// The user stopped the answer before it finished (`task.cancel`).
    Cancelled,
}

/// Task status (SRS §5 `tasks.status`, M1 subset).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TaskStatus {
    Queued,
    Running,
    /// A tool call waits for `approval.decide` (M2).
    WaitingApproval,
    /// All the slots of its subscription are taken: it waits its turn (M3, §8.3).
    WaitingSlot,
    /// The subscription's quota ran out: it waits for the reset (M3, §8.3 rule 4).
    WaitingQuota,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct TaskUpdate {
    pub task_id: String,
    pub thread_id: String,
    pub status: TaskStatus,
    /// The agent message saved when the turn ends (done, failed or cancelled with partial text).
    pub message_id: Option<String>,
    /// Why it failed; already redacted.
    pub error: Option<ApiError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct UsageRecord {
    pub id: String,
    pub at: String,
    pub model: ModelRef,
    pub billing: Billing,
    pub usage: TokenUsage,
    pub duration_ms: u32,
    /// Micro-USD; `None` when the catalog has no price for the model (never invented, CUS-02).
    pub est_cost_musd: Option<u32>,
    /// Catalog version whose prices were used.
    pub price_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct ProviderStatusChange {
    pub provider_id: String,
    pub status: ProviderStatus,
    /// Already redacted.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct McpStatusChange {
    pub server_id: String,
    pub state: McpState,
    /// `restarting`: attempt 1 to 3.
    pub attempt: Option<u32>,
    /// Already redacted.
    pub last_error: Option<ApiError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct McpLogBatch {
    pub server_id: String,
    pub lines: Vec<McpLogLine>,
}

/// One log line of an MCP server: its stderr, or an app event (started, exited).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct McpLogLine {
    /// Increases per server; `mcp.logs` pages by it.
    pub seq: u32,
    pub at: String,
    /// `stderr` or `app`.
    pub stream: String,
    /// The agent whose process wrote it (one process per agent and server,
    /// D-10); `None` for the probe started from the MCP screen.
    pub agent_id: Option<String>,
    /// Redacted, at most 1 KiB.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct MemoryChange {
    pub agent_id: String,
    pub memory_id: String,
    pub change: ChangeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Changed,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct ThreadContext {
    pub thread_id: String,
    /// Estimated prompt tokens the next turn sends.
    pub used_tokens: u32,
    /// Context window of the thread's model; `None` when unknown.
    pub window: Option<u32>,
    /// Set when this turn compacted the thread: the `system` message with the summary.
    pub compacted_message_id: Option<String>,
}

/// Where a subscription's events go; built by the host, never by the interface.
/// `send` must not block: it returns `false` once the other end is gone, and the
/// core then drops the subscription.
///
/// `key` names the subscriber: `tauri:<webview label>` or `ws:<connection id>`.
/// The hub keeps one subscription per key, so subscribing again (React StrictMode,
/// a webview reload, a reconnect) replaces the previous one instead of doubling events.
#[derive(Clone)]
pub struct EventSink {
    key: Arc<str>,
    send: Arc<dyn Fn(CoreEvent) -> bool + Send + Sync>,
}

impl EventSink {
    pub fn new(
        key: impl Into<Arc<str>>,
        f: impl Fn(CoreEvent) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            send: Arc::new(f),
        }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn send(&self, event: CoreEvent) -> bool {
        (self.send)(event)
    }
}

impl std::fmt::Debug for EventSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("EventSink").field(&self.key).finish()
    }
}
