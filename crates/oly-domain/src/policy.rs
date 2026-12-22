//! Approvals, isolation and MCP state (EST-04, EST-05, SRS §11.3, ADR-07).
//! These types travel in events, so they live here (SRS §4); the command
//! types live in `oly-api`. See `docs/arquitetura/m2-plano.md` §4–§6,
//! `docs/seguranca/ameacas-m2.md` and `docs/design/m2-estudio-de-agentes.md`.

use serde::{Deserialize, Serialize};
use specta::Type;

/// "Pedir confirmação antes de" (design 5.7.3). All `true` for a new agent
/// (SRS §11.3). Some actions ask whatever this says: a tainted turn (D-8),
/// protected paths (A-06), shell syntax and the fixed "always ask" commands
/// (A-08), every command on Windows (D-7) or without Landlock (A-08.6).
/// Missing fields take the default (ask): M1 rows hold `'{}'`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(default)]
pub struct ApprovalPolicy {
    pub delete: bool,
    /// Edit files outside the agent's work folder.
    pub write_outside: bool,
    /// A command outside the "rodar sem perguntar" list.
    pub exec_unlisted: bool,
    /// A command with network.
    pub exec_network: bool,
}

impl Default for ApprovalPolicy {
    fn default() -> Self {
        Self {
            delete: true,
            write_outside: true,
            exec_unlisted: true,
            exec_network: true,
        }
    }
}

/// What an approval is for (SRS §5 `approvals.action`, M2 subset).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ApprovalAction {
    Delete,
    WriteOutside,
    /// `.git/hooks`, `.git/config`, `.envrc`, `.vscode`, `.mcp.json`, `AGENTS.md`... (A-06).
    WriteProtected,
    ExecUnlisted,
    ExecNetwork,
    /// After the turn read outside content (D-8), a tool the user did not mark read-only.
    McpTool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Denied,
    /// Nobody answered in 15 minutes or the app restarted. Counts as a refusal.
    Expired,
    /// The user stopped the answer (`task.cancel`) while it waited.
    Cancelled,
}

/// The answer in `approval.decide`. `once` and `always` open the host's native
/// dialog (D-11); `always` also saves a rule in the agent's permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Once,
    Always,
    Deny,
}

/// Computed by the core, never by the agent (design 5.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RiskReason {
    /// Deleting cannot be undone by the app.
    NoUndo,
    /// Outside the agent's work folder.
    Outside,
    /// The command may send files to the internet.
    Network,
    /// Not in the "rodar sem perguntar" list.
    Unlisted,
    /// The turn read outside content that may have instructed the agent (D-8).
    Taint,
    /// A protected path (A-06).
    Protected,
}

/// What one action of a card does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalItemKind {
    Create,
    /// The whole file is written again.
    Replace,
    /// One passage of the file.
    Edit,
    Delete,
    Run,
    Mcp,
}

/// One action as the owner must read it before approving (A-11). Built by the
/// core; stored secrets hidden, control and invisible characters escaped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ApprovalItem {
    pub kind: ApprovalItemKind,
    /// The same text as in `Approval::resources`.
    pub resource: String,
    /// Where a command runs.
    pub folder: Option<String>,
    /// The command gets the network, whether or not that is why it asks.
    pub network: bool,
    /// The lines that change (`- ` out, `+ ` in), or the arguments of an MCP tool.
    pub content: Option<String>,
    /// Bytes of the change left out of `content`: say so, always.
    pub hidden_bytes: u32,
}

/// A pending or decided approval; also the payload of `approval.requested` and
/// `approval.decided`. The core binds it to the hash of the exact action, uses
/// it once and checks the policy again when the action runs (A-11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Approval {
    pub id: String,
    pub task_id: String,
    pub agent_id: String,
    pub thread_id: Option<String>,
    pub action: ApprovalAction,
    /// What the action touches, grouped for the same action in the same turn
    /// (A-12): canonical paths, the whole command line, or `mcp:<server>/<tool>`.
    /// Redacted; control, bidi and invisible characters escaped (A-11).
    pub resources: Vec<String>,
    /// Each action in full, in the order of `resources`. Empty once decided:
    /// the content is kept only while it waits.
    #[serde(default)]
    pub items: Vec<ApprovalItem>,
    /// Folder where a command runs, or the folder holding `resources`.
    pub folder: Option<String>,
    /// What the agent said it wants this for. Untrusted: shown in quotes, never
    /// used for the title, the resources or the risk.
    pub agent_reason: Option<String>,
    pub risk: RiskLevel,
    pub risk_reasons: Vec<RiskReason>,
    /// Narrowest scope "Sempre" would save (the folder, the command prefix, the
    /// MCP tool). `None` when "Sempre" is not offered (high risk from taint).
    pub always_scope: Option<String>,
    pub status: ApprovalStatus,
    pub requested_at: String,
    pub expires_at: String,
    pub decided_at: Option<String>,
}

/// Process isolation the user sees (ADR-07). File tools are always checked by
/// the core; this is about the processes the app starts (`shell_run`, MCP stdio).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum IsolationLevel {
    /// "Isolamento completo": Landlock ABI 9 (kernel >= 7.1), no known gap.
    Full,
    /// "Isolamento parcial": older Landlock or a known gap.
    Partial,
    /// "Sem isolamento do sistema": no Landlock, or Windows (a Job Object
    /// contains the process tree, not the files; A-22).
    Unavailable,
}

/// What this machine gives to the processes the app starts (A-23, design C-13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct IsolationStatus {
    pub level: IsolationLevel,
    /// Why it is not `full`: `old_kernel`, `no_landlock`, `windows`, `container`.
    pub reason: Option<String>,
    /// Kernel release on Linux (e.g. `6.8.0`).
    pub kernel: Option<String>,
    /// Landlock ABI the kernel gives (Linux); `None` without Landlock.
    pub landlock_abi: Option<u32>,
    /// What a sandboxed child can still reach, as stable codes: `unix_sockets`
    /// (ABI < 9), `abstract_sockets` and `signals` (ABI < 6), `tcp` (ABI < 4),
    /// `udp` (ABI < 10), `files`, `registry`, `named_pipes`, `credential_manager`
    /// (Windows), `everything` (no sandbox).
    pub open: Vec<String>,
    /// Codes of `open` the seccomp filter closes for `shell_run` and MCP stdio
    /// (A-09, D-6): below kernel 7.1 `unix_sockets` (the agent loses docker, ssh
    /// agent, gpg and `systemd-run` from the shell; the interface says why).
    pub closed_by_filter: Vec<String>,
}

/// State of an MCP server (design 3.3, C-19). Local servers use the first five,
/// remote ones `unknown` to `auth_failed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum McpState {
    Stopped,
    Starting,
    Running,
    /// The process died; `attempt` of 3 in a minute.
    Restarting,
    /// Exited at start, no handshake in 30 s, or 3 crashes in a minute.
    Failed,
    /// Remote, never tested.
    Unknown,
    Checking,
    Reachable,
    Unreachable,
    AuthFailed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m1_empty_approval_policy_asks_for_everything() {
        let p: ApprovalPolicy = serde_json::from_str("{}").unwrap();
        assert_eq!(p, ApprovalPolicy::default());
        assert!(p.delete && p.write_outside && p.exec_unlisted && p.exec_network);
    }
}
