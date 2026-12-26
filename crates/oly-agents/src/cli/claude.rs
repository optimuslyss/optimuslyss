//! Claude Code: `claude -p --output-format stream-json --verbose` (one JSON object per line).

use super::{
    AgentEvent, CliError, Quota, Result, StopReason, Usage, required, str_at, text_at, u64_at,
};
use serde_json::{Value, json};
use std::ffi::OsString;

/// Message kinds (`type`, or `type/subtype` for `system`) turned into events.
pub const HANDLED: &[&str] = &[
    "system/init",
    "stream_event",
    "assistant",
    "user",
    "rate_limit_event",
    "result",
];
/// Kinds deliberately ignored: progress and retries only.
pub const IGNORED: &[&str] = &[
    "system/status",
    "system/api_retry",
    "system/session_state_changed",
];

pub fn kind(v: &Value) -> String {
    let t = str_at(v, "/type").unwrap_or_default();
    match (t, str_at(v, "/subtype")) {
        ("system", Some(sub)) => format!("system/{sub}"),
        _ => t.to_owned(),
    }
}

/// Parses one stdout line.
pub fn parse_line(line: &str) -> Result<Vec<AgentEvent>> {
    let v: Value = serde_json::from_str(line)?;
    let kind = kind(&v);
    let mut out = Vec::new();
    match kind.as_str() {
        "system/init" => out.push(AgentEvent::SessionStarted {
            session_id: required(&v, "/session_id", &kind, "session_id")?,
        }),
        // Only with --include-partial-messages.
        "stream_event" => match str_at(&v, "/event/delta/type") {
            Some("text_delta") => out.push(AgentEvent::TextDelta(text_at(&v, "/event/delta/text"))),
            Some("thinking_delta") => out.push(AgentEvent::ReasoningDelta(text_at(
                &v,
                "/event/delta/thinking",
            ))),
            _ => {}
        },
        "assistant" | "user" => {
            for block in content(&v) {
                match str_at(block, "/type").unwrap_or_default() {
                    "text" => out.push(AgentEvent::Text(text_at(block, "/text"))),
                    "tool_use" => out.push(AgentEvent::ToolCall {
                        id: required(block, "/id", &kind, "tool_use.id")?,
                        name: text_at(block, "/name"),
                        input: block.get("input").cloned().unwrap_or_default(),
                    }),
                    "tool_result" => out.push(AgentEvent::ToolResult {
                        id: required(block, "/tool_use_id", &kind, "tool_use_id")?,
                        output: tool_output(block),
                        is_error: block["is_error"].as_bool().unwrap_or(false),
                    }),
                    _ => {}
                }
            }
        }
        "rate_limit_event" => {
            let windows = v.pointer("/rate_limit_info/unifiedWindows");
            for (name, w) in windows.and_then(Value::as_object).into_iter().flatten() {
                out.push(AgentEvent::Quota(Quota {
                    window: name.clone(),
                    used_fraction: w["utilization"].as_f64().unwrap_or(0.0),
                    resets_at: w["resetsAt"].as_i64(),
                }));
            }
        }
        "result" => {
            let u = &v["usage"];
            out.push(AgentEvent::Usage(Usage {
                input_tokens: u64_at(u, "/input_tokens"),
                output_tokens: u64_at(u, "/output_tokens"),
                cache_read_tokens: u64_at(u, "/cache_read_input_tokens"),
                cache_write_tokens: u64_at(u, "/cache_creation_input_tokens"),
            }));
            let is_error = v["is_error"].as_bool() == Some(true);
            if is_error {
                out.push(AgentEvent::Error(CliError {
                    code: None,
                    message: text_at(&v, "/result"),
                }));
            }
            let raw = if is_error {
                required(&v, "/subtype", &kind, "subtype")?
            } else {
                required(&v, "/stop_reason", &kind, "stop_reason")?
            };
            let mut reason = StopReason::from_raw(&raw);
            if is_error {
                reason.kind = super::StopKind::Error;
            }
            out.push(AgentEvent::TurnEnd {
                reason,
                cost_usd: v["total_cost_usd"].as_f64(),
            });
        }
        _ => {}
    }
    Ok(out)
}

/// `claude auth status --json`: `Some(true)` when logged in. No credential file is read.
pub fn parse_auth_status(json: &str) -> Option<bool> {
    serde_json::from_str::<Value>(json).ok()?["loggedIn"].as_bool()
}

fn content(v: &Value) -> impl Iterator<Item = &Value> {
    v.pointer("/message/content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn tool_output(block: &Value) -> String {
    match &block["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => String::new(),
    }
}

/// Environment variable the bridge token travels in; the CLI expands it in the
/// MCP configuration, so the token never shows in argv (m3-plano §5).
pub const BRIDGE_TOKEN_ENV: &str = "OLY_BRIDGE_TOKEN";
/// The bridge tool that answers Claude's permission prompts.
pub const PERMISSION_TOOL: &str = "oly_permission";

/// What one `claude -p` turn needs (m3-plano §6.2).
#[derive(Debug, Clone, Default)]
pub struct TurnArgs<'a> {
    /// `AGENTS.md` and the core memories, as built by `context`.
    pub system: &'a str,
    pub model: Option<&'a str>,
    /// The session to continue (`threads.cli_session_ref`).
    pub resume: Option<&'a str>,
    /// The app's MCP bridge (`http://127.0.0.1:<port>/mcp`).
    pub bridge_url: Option<&'a str>,
    /// Variables zeroed in `--settings` (catalog `env_denylist`): project
    /// settings cannot point the CLI elsewhere (Q8, §8.3 rule 2).
    pub env_zero: &'a [String],
    /// The agent may not run commands: Claude's shell tools are removed.
    pub no_shell: bool,
    /// The folder is a repository, not the agent's own: nothing in its `.claude/`
    /// is loaded. Its hooks would run with no permission card (they run even in a
    /// folder Claude never trusted), and its rules could allow tools.
    pub foreign_folder: bool,
}

/// The arguments of one stream-json turn. The user's settings are left out
/// (`--setting-sources project,local`, Q8; none in a repository) and only the bridge's MCP server is
/// loaded (`--strict-mcp-config`).
pub fn turn_args(a: &TurnArgs<'_>) -> Vec<OsString> {
    let mut v: Vec<OsString> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--setting-sources",
        if a.foreign_folder {
            ""
        } else {
            "project,local"
        },
        "--strict-mcp-config",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let env: serde_json::Map<String, Value> = a
        .env_zero
        .iter()
        .map(|k| (k.clone(), Value::String(String::new())))
        .collect();
    // Every command asks, even the ones Claude deems read-only: the owner's
    // policy decides (EST-04), not the CLI's own list.
    v.push("--settings".into());
    v.push(
        json!({ "env": env, "permissions": { "ask": ["Bash"] },
                "disableAllHooks": a.foreign_folder })
        .to_string()
        .into(),
    );
    if a.no_shell {
        v.push("--disallowedTools".into());
        v.push("Bash BashOutput KillShell".into());
    }
    if let Some(url) = a.bridge_url {
        let mcp = json!({ "mcpServers": { crate::bridge::SERVER_NAME: {
            "type": "http",
            "url": url,
            "headers": { "Authorization": format!("Bearer ${{{BRIDGE_TOKEN_ENV}}}") },
        }}});
        v.push("--mcp-config".into());
        v.push(mcp.to_string().into());
        v.push("--permission-prompt-tool".into());
        v.push(format!("mcp__{}__{PERMISSION_TOOL}", crate::bridge::SERVER_NAME).into());
    }
    if !a.system.is_empty() {
        v.push("--append-system-prompt".into());
        v.push(a.system.into());
    }
    if let Some(id) = a.resume {
        v.push("--resume".into());
        v.push(id.into());
    }
    if let Some(m) = a.model {
        v.push("--model".into());
        v.push(m.into());
    }
    v
}

/// One user message on stdin (`--input-format stream-json`).
pub fn user_line(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
        .to_string()
}

/// The answer to a permission prompt, as the tool result Claude expects.
pub fn permission_answer(allow: bool, input: &Value, message: &str) -> String {
    if allow {
        json!({"behavior": "allow", "updatedInput": input}).to_string()
    } else {
        json!({"behavior": "deny", "message": message}).to_string()
    }
}
