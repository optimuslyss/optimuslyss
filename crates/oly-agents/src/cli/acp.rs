//! Agent Client Protocol (`opencode acp`, `agy acp`): JSON-RPC 2.0 over stdio.
//!
//! Host flow: `initialize` -> `session/new` (or `session/load`) -> `session/prompt`,
//! whose response carries `stopReason` (and `usage`, when the agent reports it).

use super::{
    AgentEvent, Result, StopReason, Usage, required, rpc_error, rpc_kind, str_at, text_at, u64_at,
};
use serde_json::{Value, json};

/// `OPENCODE_CONFIG_CONTENT` of a turn: OpenCode allows commands and edits by
/// default, so here they ask, and the owner's policy decides (EST-04). The last
/// rule that matches wins, and an agent's own come after the global ones: they
/// are repeated per agent, or the owner's configuration could loosen them. It
/// only holds with the repository's configuration off, which is read later.
pub fn opencode_config(exec: bool) -> String {
    let mut rules = vec![("*", "*", "ask")];
    rules.extend(
        [
            "read",
            "glob",
            "grep",
            "skill",
            "subagent",
            "webfetch",
            "websearch",
        ]
        .map(|a| (a, "*", "allow")),
    );
    // Its own defaults, which the rule above would undo.
    rules.extend([
        ("read", "*.env", "deny"),
        ("read", "*.env.*", "deny"),
        ("read", "*.env.example", "allow"),
        // Nobody would answer it.
        ("question", "*", "deny"),
    ]);
    if !exec {
        rules.push(("shell", "*", "deny"));
    }
    let bridge = format!("{}_*", crate::bridge::SERVER_NAME);
    rules.push((&bridge, "*", "allow"));
    let rules: Vec<Value> = rules
        .iter()
        .map(|(a, r, e)| json!({"action": a, "resource": r, "effect": e}))
        .collect();
    let agents: serde_json::Map<String, Value> = ["build", "plan", "general", "explore"]
        .into_iter()
        .map(|a| (a.to_owned(), json!({"permissions": rules})))
        .collect();
    json!({"default_agent": "build", "permissions": rules, "agents": agents}).to_string()
}

/// Kinds: the method, `session/update:<sessionUpdate>` for updates, or "response".
pub const HANDLED: &[&str] = &[
    "response",
    "session/request_permission",
    "session/update:agent_message_chunk",
    "session/update:agent_thought_chunk",
    "session/update:tool_call",
    "session/update:tool_call_update",
    "session/update:usage_update",
];
/// UI hints with nothing for the core to act on.
pub const IGNORED: &[&str] = &[
    "session/update:available_commands_update",
    "session/update:session_info_update",
];

pub fn kind(msg: &Value) -> String {
    match rpc_kind(msg).as_str() {
        "session/update" => format!(
            "session/update:{}",
            str_at(msg, "/params/update/sessionUpdate").unwrap_or_default()
        ),
        k => k.to_owned(),
    }
}

/// Parses one line received from the agent. Responses are recognised by shape
/// (`sessionId` from `session/new`, `stopReason` from `session/prompt`).
pub fn parse_line(line: &str) -> Result<Vec<AgentEvent>> {
    let msg: Value = serde_json::from_str(line)?;
    let mut out = Vec::new();
    let kind = kind(&msg);
    let u = &msg["params"]["update"];
    match kind.as_str() {
        "response" => {
            if let Some(err) = msg.get("error") {
                out.push(rpc_error(err));
            }
            let r = &msg["result"];
            if let Some(id) = str_at(r, "/sessionId") {
                out.push(AgentEvent::SessionStarted {
                    session_id: id.to_owned(),
                });
            }
            if let Some(stop) = str_at(r, "/stopReason") {
                if let Some(u) = r.get("usage") {
                    out.push(AgentEvent::Usage(Usage {
                        input_tokens: u64_at(u, "/inputTokens"),
                        output_tokens: u64_at(u, "/outputTokens"),
                        cache_read_tokens: u64_at(u, "/cachedReadTokens"),
                        cache_write_tokens: u64_at(u, "/cachedWriteTokens"),
                    }));
                }
                out.push(AgentEvent::TurnEnd {
                    reason: StopReason::from_raw(stop),
                    cost_usd: None,
                });
            }
        }
        "session/request_permission" => out.push(AgentEvent::PermissionRequest {
            request_id: msg["id"].clone(),
            tool: str_at(&msg, "/params/toolCall/title")
                .or(str_at(&msg, "/params/toolCall/name"))
                .unwrap_or_default()
                .to_owned(),
        }),
        "session/update:agent_message_chunk" => {
            out.push(AgentEvent::TextDelta(text_at(u, "/content/text")))
        }
        "session/update:agent_thought_chunk" => {
            out.push(AgentEvent::ReasoningDelta(text_at(u, "/content/text")))
        }
        "session/update:tool_call" => out.push(AgentEvent::ToolCall {
            id: required(u, "/toolCallId", &kind, "toolCallId")?,
            name: str_at(u, "/title")
                .or(str_at(u, "/name"))
                .unwrap_or_default()
                .to_owned(),
            input: u
                .get("rawInput")
                .or(u.get("args"))
                .cloned()
                .unwrap_or_default(),
        }),
        "session/update:tool_call_update" => {
            if let Some(status @ ("completed" | "failed")) = str_at(u, "/status") {
                out.push(AgentEvent::ToolResult {
                    id: required(u, "/toolCallId", &kind, "toolCallId")?,
                    output: u["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|c| c.pointer("/content/text").and_then(Value::as_str))
                        .collect(),
                    is_error: status == "failed",
                });
            }
        }
        "session/update:usage_update" => out.push(AgentEvent::ContextWindow {
            used: u64_at(u, "/used"),
            size: u64_at(u, "/size"),
        }),
        _ => {}
    }
    Ok(out)
}
