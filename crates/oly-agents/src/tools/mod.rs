//! Tools the app gives to the native runtime (SRS §7.6, M2 plan §3).
//!
//! The runtime knows nothing of grants, approvals, the audit log or the store:
//! it hands the [`ToolCall`]s of one model round to a [`ToolHost`] (the core),
//! which checks the policy, asks one grouped approval when needed, runs the
//! tools, audits them and answers with one [`ToolOutput`] per call. The runtime
//! wraps each output in the origin envelope (`<data source=... trust="untrusted">`)
//! before the model sees it.

use futures_util::future::BoxFuture;
pub use oly_providers::{ToolCall, ToolSpec};
use tokio_util::sync::CancellationToken;

pub mod fs;
#[cfg(windows)]
pub mod fs_windows;
pub mod memory;
pub mod shell;

/// Tool rounds (model turn -> tool calls -> results) in one task before it stops
/// with `tool_rounds_exceeded` (brake against loops, T11).
pub const MAX_TOOL_ROUNDS: u32 = 25;
/// Ceiling of one tool output sent to the model; each tool cuts lower (`fs_read`
/// 256 KiB, `shell_run` 64 KiB; A-05, A-08), with a note (`[... N bytes cut]`).
pub const MAX_TOOL_OUTPUT_BYTES: usize = 256 * 1024;
/// At most this many tool definitions go to the model; MCP tools past it are
/// left out and the agent screen says so (`tools_find` arrives later).
pub const MAX_TOOLS: usize = 64;

/// Where a tool output came from: the `source` of the origin envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Provenance {
    /// `file:<canonical path>`.
    File(String),
    /// `shell:<program>`.
    Shell(String),
    /// `memory`: the agent's own memories (still data, never instructions).
    Memory,
    /// `mcp:<server name>/<tool>`.
    Mcp(String),
    /// The core refused, the approval was denied or expired, the task was
    /// cancelled, or the arguments were not valid JSON.
    Policy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    /// Redacted, at most [`MAX_TOOL_OUTPUT_BYTES`]. This exact text is what the
    /// model sees and what `transcript` saves for the next turns.
    pub text: String,
    pub is_error: bool,
    pub provenance: Provenance,
    /// The output is outside content (any MCP result, a file outside the agent's
    /// work folder; D-8): from now on the task is tainted (A-01).
    pub taints: bool,
    pub info: StepInfo,
}

/// What only the host knows about a call, for its step in the chat.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StepInfo {
    pub approval_id: Option<String>,
    pub duration_ms: Option<u32>,
    /// `shell_run` only.
    pub exit_code: Option<i32>,
}

/// What the runtime knows about the task when it calls tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TurnFlags {
    /// An earlier output of this task tainted it.
    pub tainted: bool,
}

/// Implemented by the core.
pub trait ToolHost: Send + Sync {
    /// The tools of this agent, built-in first, then its MCP tools (at most [`MAX_TOOLS`]).
    fn specs(&self) -> Vec<ToolSpec>;

    /// Runs the calls of one model round, in order, and returns exactly one
    /// output per call, in the same order. Calls that need an approval are asked
    /// together: same action in one grouped card, with the hash of each action
    /// saved in `approvals.action_hashes` (plan §5); the runs wait for the answer.
    /// Never fails: a refusal, an expired approval or a tool error is an output
    /// with `is_error`, so the model can react.
    ///
    /// When `cancel` fires, pending approvals become `cancelled`, running
    /// processes are killed with their tree, each unfinished call gets an
    /// output `cancelled` (`ToolStatus::Cancelled` in its step) and its
    /// `*.done` audit record is written with `reason = cancelled`; then it returns.
    fn call_batch<'a>(
        &'a self,
        calls: &'a [ToolCall],
        flags: TurnFlags,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Vec<ToolOutput>>;

    /// A brake went off (A-01, A-12): the task ends after this round with this
    /// error code, whatever the model wants next.
    fn stopped(&self) -> Option<&'static str> {
        None
    }
}

/// The built-in tools the model is offered, in this order; `shell_run` only
/// when the agent may run commands. Every schema refuses extra fields.
pub fn builtin_specs(exec: bool) -> Vec<ToolSpec> {
    use serde_json::json;
    let path = json!({"type": "string", "description": "Relative to your work folder, or absolute inside a folder you were granted."});
    let reason = json!({"type": "string", "description": "Why, in one sentence, for the owner."});
    let obj = |props: serde_json::Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required, "additionalProperties": false});
    let spec = |name: &str, description: &str, schema: serde_json::Value| ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema: schema,
    };
    let mut out = vec![
        spec(
            "fs_list",
            "List a folder (links are shown, never followed).",
            obj(json!({"path": path}), &[]),
        ),
        spec(
            "fs_read",
            "Read a text file (up to 1 MiB; the model gets 256 KiB).",
            obj(json!({"path": path}), &["path"]),
        ),
        spec(
            "fs_search",
            "Find lines containing a literal text in the files of a folder.",
            obj(
                json!({"query": {"type": "string"}, "path": path}),
                &["query"],
            ),
        ),
        spec(
            "fs_write",
            "Create or replace a whole text file (up to 10 MiB). The folder must exist.",
            obj(
                json!({"path": path, "content": {"type": "string"}, "reason": reason}),
                &["path", "content"],
            ),
        ),
        spec(
            "fs_edit",
            "Replace one exact piece of text that appears once in a file.",
            obj(
                json!({"path": path, "old": {"type": "string"}, "new": {"type": "string"}, "reason": reason}),
                &["path", "old", "new"],
            ),
        ),
        spec(
            "fs_delete",
            "Delete a file (not a folder).",
            obj(json!({"path": path, "reason": reason}), &["path"]),
        ),
    ];
    if exec {
        out.push(spec(
            "shell_run",
            "Run one program with its arguments, without a shell: pipes, ; and $() are not interpreted.",
            obj(
                json!({
                    "argv": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                    "cwd": path,
                    "network": {"type": "boolean", "description": "Needs ports 80/443."},
                    "timeout_s": {"type": "integer", "minimum": 1, "maximum": 1800},
                    "reason": reason
                }),
                &["argv"],
            ),
        ));
    }
    let tier = json!({"type": "string", "enum": ["core", "recall"], "description": "core: in every conversation; recall: found by search."});
    out.extend([
        spec(
            "memory_save",
            "Remember something for later conversations.",
            obj(json!({"body": {"type": "string", "maxLength": memory::BODY_MAX}, "tier": tier, "reason": reason}), &["body"]),
        ),
        spec("memory_find", "Search your memories.", obj(json!({"query": {"type": "string"}}), &["query"])),
        spec(
            "memory_fix",
            "Change one of your memories.",
            obj(json!({"memory_id": {"type": "string"}, "body": {"type": "string"}, "tier": tier}), &["memory_id"]),
        ),
        spec("memory_drop", "Forget one of your memories.", obj(json!({"memory_id": {"type": "string"}}), &["memory_id"])),
    ]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_specs_are_valid_and_refuse_extra_fields() {
        let all = builtin_specs(true);
        assert!(builtin_specs(false).iter().all(|s| s.name != "shell_run"));
        assert!(all.len() <= MAX_TOOLS);
        for s in &all {
            let ok = !s.name.is_empty()
                && s.name.len() <= 64
                && s.name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            assert!(ok, "{}", s.name);
            assert_eq!(s.input_schema["additionalProperties"], false, "{}", s.name);
        }
        // The schemas and the argument types agree on a sample call each.
        let parse = |json: &str| serde_json::from_str::<serde_json::Value>(json).unwrap();
        serde_json::from_value::<fs::WriteArgs>(parse(
            r#"{"path":"a","content":"b","reason":"c"}"#,
        ))
        .unwrap();
        serde_json::from_value::<fs::EditArgs>(parse(r#"{"path":"a","old":"b","new":"c"}"#))
            .unwrap();
        serde_json::from_value::<fs::SearchArgs>(parse(r#"{"query":"a","path":"b"}"#)).unwrap();
        serde_json::from_value::<fs::PathArgs>(parse(r#"{"path":"a"}"#)).unwrap();
        serde_json::from_value::<shell::ShellArgs>(parse(
            r#"{"argv":["ls"],"cwd":"a","network":false,"timeout_s":5}"#,
        ))
        .unwrap();
        serde_json::from_value::<memory::SaveArgs>(parse(r#"{"body":"a","tier":"core"}"#)).unwrap();
        serde_json::from_value::<memory::FixArgs>(parse(r#"{"memory_id":"m","tier":"recall"}"#))
            .unwrap();
    }
}
