//! Codex: `codex app-server` (JSON-RPC 2.0 over stdio, one message per line).
//!
//! Host flow: `initialize` -> `initialized` (notification) -> `account/read` ->
//! `thread/start` ([`thread_start_params`]) -> `turn/start` ... until the
//! `turn/completed` notification.

use super::{
    AgentEvent, CliError, ParseError, Quota, Result, StopKind, StopReason, Usage, required,
    rpc_error, rpc_kind, str_at, text_at, u64_at,
};
use oly_sandbox::Level;
use serde_json::{Value, json};

pub const HANDLED: &[&str] = &[
    "response",
    "error",
    "thread/started",
    "item/agentMessage/delta",
    "item/reasoning/textDelta",
    "item/reasoning/summaryTextDelta",
    "item/started",
    "item/completed",
    "thread/tokenUsage/updated",
    "account/rateLimits/updated",
    "turn/completed",
    "item/commandExecution/requestApproval",
    "item/fileChange/requestApproval",
    "item/permissions/requestApproval",
];
/// Status and echo notifications with nothing for the host to act on.
pub const IGNORED: &[&str] = &[
    "configWarning",
    "account/updated",
    "thread/status/changed",
    "turn/started",
    "turn/diff/updated",
    "turn/plan/updated",
];

pub fn kind(msg: &Value) -> String {
    rpc_kind(msg)
}

/// The arguments of `codex app-server`. In a repository (`foreign`), its folder is
/// marked untrusted, so its `.codex/` (MCP servers, hooks) is not loaded: without
/// it Codex trusts the folder of a new thread by itself and starts what is there.
/// The whole table goes in one value; `projects."<path>".trust_level` has no effect.
pub fn server_args(foreign: Option<&std::path::Path>) -> Vec<std::ffi::OsString> {
    let mut args = vec!["app-server".into()];
    if let Some(folder) = foreign {
        // A JSON string is a valid TOML basic string.
        let key = Value::from(folder.to_string_lossy());
        args.push("-c".into());
        args.push(format!("projects={{{key}={{trust_level=\"untrusted\"}}}}").into());
    }
    args
}

/// `thread/start` sandbox settings for the isolation we got (S-03). Codex's own
/// sandbox is bubblewrap, which cannot run inside Landlock, so under Landlock it
/// is turned off; auto-approval is allowed only when Landlock is `Full`.
/// Without Landlock (Windows, macOS, old kernels) Codex's sandbox stays on.
pub fn thread_start_params(cwd: &str, level: Level) -> Value {
    let (sandbox, approval) = match level {
        Level::Full => ("danger-full-access", "never"),
        Level::Partial => ("danger-full-access", "on-request"),
        Level::Unavailable => ("workspace-write", "on-request"),
    };
    json!({ "cwd": cwd, "sandbox": sandbox, "approvalPolicy": approval })
}

/// Parses one line received from the app-server.
pub fn parse_line(line: &str) -> Result<Vec<AgentEvent>> {
    let msg: Value = serde_json::from_str(line)?;
    let kind = kind(&msg);
    let p = &msg["params"];
    let mut out = Vec::new();
    match kind.as_str() {
        "response" => {
            if let Some(err) = msg.get("error") {
                out.push(rpc_error(err));
            }
        }
        "error" => out.push(AgentEvent::Error(CliError {
            code: None,
            message: str_at(p, "/error/message")
                .map(str::to_owned)
                .unwrap_or_else(|| p.to_string()),
        })),
        "thread/started" => out.push(AgentEvent::SessionStarted {
            session_id: required(p, "/thread/id", &kind, "thread.id")?,
        }),
        "item/agentMessage/delta" => out.push(AgentEvent::TextDelta(text_at(p, "/delta"))),
        "item/reasoning/textDelta" | "item/reasoning/summaryTextDelta" => {
            out.push(AgentEvent::ReasoningDelta(text_at(p, "/delta")))
        }
        "item/started" => {
            if str_at(p, "/item/type") == Some("commandExecution") {
                out.push(AgentEvent::ToolCall {
                    id: required(p, "/item/id", &kind, "item.id")?,
                    name: "commandExecution".into(),
                    input: json!({ "command": p["item"]["command"] }),
                })
            }
        }
        "item/completed" => match str_at(p, "/item/type").unwrap_or_default() {
            "agentMessage" => out.push(AgentEvent::Text(text_at(p, "/item/text"))),
            "commandExecution" => out.push(AgentEvent::ToolResult {
                id: required(p, "/item/id", &kind, "item.id")?,
                output: text_at(p, "/item/aggregatedOutput"),
                is_error: p["item"]["exitCode"].as_i64().is_some_and(|c| c != 0),
            }),
            _ => {}
        },
        "thread/tokenUsage/updated" => {
            let last = &p["tokenUsage"]["last"];
            out.push(AgentEvent::Usage(Usage {
                input_tokens: u64_at(last, "/inputTokens"),
                output_tokens: u64_at(last, "/outputTokens"),
                cache_read_tokens: u64_at(last, "/cachedInputTokens"),
                cache_write_tokens: u64_at(last, "/cacheWriteInputTokens"),
            }));
        }
        "account/rateLimits/updated" => out.extend(rate_limits(&p["rateLimits"])?),
        "turn/completed" => {
            let turn = &p["turn"];
            if let Some(err) = turn.get("error").filter(|e| !e.is_null()) {
                out.push(AgentEvent::Error(CliError {
                    code: None,
                    message: str_at(err, "/message")
                        .map(str::to_owned)
                        .unwrap_or_else(|| err.to_string()),
                }));
            }
            let mut reason =
                StopReason::from_raw(&required(turn, "/status", &kind, "turn.status")?);
            if turn.get("error").is_some_and(|e| !e.is_null()) {
                reason.kind = StopKind::Error;
            }
            out.push(AgentEvent::TurnEnd {
                reason,
                cost_usd: None,
            });
        }
        "item/commandExecution/requestApproval"
        | "item/fileChange/requestApproval"
        | "item/permissions/requestApproval" => out.push(AgentEvent::PermissionRequest {
            request_id: msg["id"].clone(),
            tool: kind.clone(),
        }),
        _ => {}
    }
    Ok(out)
}

/// `account/read` result: logged in when an account is present.
pub fn is_logged_in(account_read_result: &Value) -> bool {
    !account_read_result["account"].is_null()
}

/// Windows of a `RateLimitSnapshot` (from `account/rateLimits/read` or its notification).
pub fn rate_limits(snapshot: &Value) -> Result<Vec<AgentEvent>> {
    ["primary", "secondary"]
        .iter()
        .filter_map(|k| snapshot.get(*k).filter(|w| !w.is_null()))
        .map(|w| {
            let mins = w["windowDurationMins"]
                .as_i64()
                .ok_or_else(|| ParseError::Missing {
                    kind: "rateLimits".into(),
                    field: "windowDurationMins",
                })?;
            Ok(AgentEvent::Quota(Quota {
                window: format!("{mins}min"),
                used_fraction: w["usedPercent"].as_f64().unwrap_or(0.0) / 100.0,
                resets_at: w["resetsAt"].as_i64(),
            }))
        })
        .collect()
}
