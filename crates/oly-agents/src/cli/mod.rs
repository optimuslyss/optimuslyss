//! Minimal parsers for the agent CLIs' wire formats (spike S-04).
//!
//! Every parser has the same entry: one stdout line in, `Result<Vec<AgentEvent>>`
//! out. Parsing works on `serde_json::Value` and only reads the fields it needs,
//! so fields added by newer CLI versions are ignored; a missing *required* field
//! is a [`ParseError`]. Each module lists the message kinds it handles and the
//! ones it deliberately ignores, and the contract tests (`tests/fixtures/<cli>/<version>/`)
//! fail when a recorded message is in neither list.

pub mod acp;
pub mod agy;
pub mod claude;
pub mod codex;
pub mod detect;
pub mod rpc;
pub mod run;

use oly_sandbox::Gap;
use serde_json::Value;

/// Known sandbox gaps per CLI (spike S-03), passed as `Policy::gaps`: any gap
/// caps the isolation level at `Partial`, even on a kernel with Landlock ABI 9.
pub const CLAUDE_GAPS: &[Gap] = &[];
pub const CODEX_GAPS: &[Gap] = &[Gap::WritableConfigRoot];
pub const OPENCODE_GAPS: &[Gap] = &[Gap::NoNetworkFilter, Gap::ProcVisible];
pub const AGY_GAPS: &[Gap] = &[Gap::SharedTerminals];

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AgentEvent {
    /// Id to resume the conversation later (Claude session, Codex thread, ACP session).
    SessionStarted {
        session_id: String,
    },
    TextDelta(String),
    /// A complete assistant text block (also sent after its deltas).
    Text(String),
    ReasoningDelta(String),
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        id: String,
        output: String,
        is_error: bool,
    },
    /// The CLI asks the host to approve a tool call; the JSON-RPC id must be answered.
    PermissionRequest {
        request_id: Value,
        tool: String,
    },
    Usage(Usage),
    /// Context window occupancy (ACP `usage_update`).
    ContextWindow {
        used: u64,
        size: u64,
    },
    /// Subscription quota as reported by the CLI itself (D5).
    Quota(Quota),
    TurnEnd {
        reason: StopReason,
        cost_usd: Option<f64>,
    },
    /// An error the CLI reported (API failure, JSON-RPC error, failed turn).
    Error(CliError),
}

/// Why a turn ended, normalised across CLIs; `raw` keeps the vendor's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopReason {
    pub kind: StopKind,
    pub raw: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StopKind {
    EndTurn,
    MaxTokens,
    /// The CLI hit its own turn/request limit.
    MaxTurns,
    ToolUse,
    Cancelled,
    Error,
    Other,
}

impl StopReason {
    pub fn from_raw(raw: &str) -> Self {
        let kind = match raw {
            "end_turn" | "completed" | "success" => StopKind::EndTurn,
            "max_tokens" => StopKind::MaxTokens,
            "max_turn_requests" | "error_max_turns" => StopKind::MaxTurns,
            "tool_use" => StopKind::ToolUse,
            "cancelled" | "interrupted" | "refusal" => StopKind::Cancelled,
            "failed" | "error" | "error_during_execution" => StopKind::Error,
            _ => StopKind::Other,
        };
        StopReason {
            kind,
            raw: raw.to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CliError {
    /// JSON-RPC error code, when there is one.
    pub code: Option<i64>,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Quota {
    /// Vendor window name ("five_hour", "seven_day", "300min", "gemini-weekly"...).
    pub window: String,
    /// 0.0 to 1.0.
    pub used_fraction: f64,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum ParseError {
    Json(serde_json::Error),
    /// A field the contract requires is absent (the CLI changed its format).
    Missing {
        kind: String,
        field: &'static str,
    },
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::Json(e) => write!(f, "invalid JSON: {e}"),
            ParseError::Missing { kind, field } => write!(f, "{kind}: missing field {field}"),
        }
    }
}

impl std::error::Error for ParseError {}

impl From<serde_json::Error> for ParseError {
    fn from(e: serde_json::Error) -> Self {
        ParseError::Json(e)
    }
}

pub type Result<T> = std::result::Result<T, ParseError>;

fn str_at<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(Value::as_str)
}

/// Optional text field; absent means empty.
fn text_at(v: &Value, ptr: &str) -> String {
    str_at(v, ptr).unwrap_or_default().to_owned()
}

fn required(v: &Value, ptr: &str, kind: &str, field: &'static str) -> Result<String> {
    str_at(v, ptr)
        .map(str::to_owned)
        .ok_or_else(|| ParseError::Missing {
            kind: kind.to_owned(),
            field,
        })
}

fn u64_at(v: &Value, ptr: &str) -> u64 {
    v.pointer(ptr).and_then(Value::as_u64).unwrap_or(0)
}

/// JSON-RPC message kind: the method, or "response" for a reply to our request.
fn rpc_kind(msg: &Value) -> String {
    match str_at(msg, "/method") {
        Some(m) => m.to_owned(),
        None => "response".to_owned(),
    }
}

fn rpc_error(err: &Value) -> AgentEvent {
    AgentEvent::Error(CliError {
        code: err["code"].as_i64(),
        message: text_at(err, "/message"),
    })
}

#[cfg(test)]
mod foreign_folder_tests {
    use super::{claude, codex};
    use std::path::Path;

    /// Checked against the real CLIs with `scripts/cli-trap.py`; here, that the
    /// arguments it proved are the ones a project session uses, and only it.
    #[test]
    fn a_repository_configures_neither_claude_nor_codex() {
        let args = |foreign_folder| {
            let a = claude::TurnArgs {
                system: "",
                model: None,
                resume: None,
                bridge_url: None,
                env_zero: &[],
                no_shell: false,
                foreign_folder,
            };
            let args: Vec<String> = claude::turn_args(&a)
                .into_iter()
                .map(|x| x.into_string().unwrap())
                .collect();
            let after = |k: &str| args[args.iter().position(|x| x == k).unwrap() + 1].clone();
            let settings: serde_json::Value = serde_json::from_str(&after("--settings")).unwrap();
            (
                after("--setting-sources"),
                settings["disableAllHooks"] == true,
            )
        };
        assert_eq!(args(true), (String::new(), true));
        assert_eq!(args(false), ("project,local".into(), false));

        assert_eq!(codex::server_args(None), ["app-server"]);
        assert_eq!(
            codex::server_args(Some(Path::new("/home/u/a \"b\""))),
            [
                "app-server",
                "-c",
                r#"projects={"/home/u/a \"b\""={trust_level="untrusted"}}"#
            ]
        );
    }
}
