//! The agent loop (M2 plan §1, b3): model turn → tool calls → one batch to the
//! [`ToolHost`] → results back to the model, until the model ends, the task is
//! cancelled or [`MAX_TOOL_ROUNDS`] pass. Every call gets exactly one result.

use std::time::{Duration, Instant, SystemTime};

use oly_domain::events::{StreamDelta, StreamKind, ToolKind, ToolStatus, ToolStep};
use oly_domain::{ApiError, TokenUsage};
use oly_providers::{ChatMessage, ModelProvider, Role, ToolCall, ToolResult, TurnRequest};
use oly_secrets::Redactor;
use tokio_util::sync::CancellationToken;

use super::{Batch, TurnEnd, run_turn};
use crate::context::{Trust, envelope};
use crate::tools::{MAX_TOOL_ROUNDS, Provenance, ToolHost, ToolOutput, TurnFlags};
use crate::transcript::{AgentRound, SavedCall, SavedResult};

/// Bytes of the raw arguments quoted back when they are not valid JSON (c1).
const RAW_ARGS_QUOTE: usize = 1024;
/// Previews in the activity rows (design 5.10.3).
const PREVIEW_BYTES: usize = 4096;
const PREVIEW_LINES: usize = 40;

#[derive(Debug, Clone, PartialEq)]
pub enum AgentEnd {
    /// The last model turn ended; its `TurnEnd` tells how.
    Turn(TurnEnd),
    /// [`MAX_TOOL_ROUNDS`] passed (`tool_rounds_exceeded`).
    ToolRoundsExceeded,
    /// The host ended the task ([`ToolHost::stopped`]) with this error code.
    Stopped(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentOutcome {
    /// Every model round, the last one without calls (or with the calls that
    /// were never run, each answered). `transcript::SavedRounds::new(rounds)`.
    pub rounds: Vec<AgentRound>,
    /// Every round's text, as the interface showed it.
    pub text: String,
    pub reasoning: String,
    /// Summed over the rounds; `None` if no round reported usage.
    pub usage: Option<TokenUsage>,
    /// Every call that ran or was refused, as the chat shows it.
    pub steps: Vec<ToolStep>,
    pub end: AgentEnd,
    /// Some output was outside content (D-8).
    pub tainted: bool,
    pub duration: Duration,
}

/// Runs the whole task. `emit` gets the text batches and one tool step when a
/// call starts and one when it ends; the host may emit its own steps
/// (`waiting_approval`) in between.
pub async fn run_agent(
    provider: &dyn ModelProvider,
    mut req: TurnRequest,
    host: &dyn ToolHost,
    flags: TurnFlags,
    cancel: &CancellationToken,
    redactor: &Redactor,
    mut emit: impl FnMut(Batch),
) -> AgentOutcome {
    let start = Instant::now();
    let mut rounds = Vec::new();
    let mut steps = Vec::new();
    let (mut text, mut reasoning) = (String::new(), String::new());
    let mut usage: Option<TokenUsage> = None;
    let mut tainted = flags.tainted;
    let mut round = 0u32;
    let end = loop {
        let out = run_turn(provider, req.clone(), cancel, redactor, &mut emit).await;
        join_text(&mut text, &out.text);
        join_text(&mut reasoning, &out.reasoning);
        if let Some(u) = out.usage {
            usage = Some(add(usage.unwrap_or_default(), u));
        }
        let mut this = AgentRound {
            text: out.text.clone(),
            state: out.state.clone(),
            calls: out.calls.iter().map(SavedCall::from).collect(),
            results: Vec::new(),
        };
        if out.end != TurnEnd::Done || out.calls.is_empty() {
            // Calls of a turn that did not finish never run; each still gets a result.
            this.results = out
                .calls
                .iter()
                .map(|c| saved(c, "not_run: the answer did not finish", true))
                .collect();
            rounds.push(this);
            break AgentEnd::Turn(out.end);
        }
        if round == MAX_TOOL_ROUNDS {
            this.results = out
                .calls
                .iter()
                .map(|c| saved(c, "tool_rounds_exceeded", true))
                .collect();
            rounds.push(this);
            break AgentEnd::ToolRoundsExceeded;
        }
        round += 1;

        for c in &out.calls {
            emit_step(&mut emit, tool_step(redactor, c, ToolStatus::Running, None));
        }
        let valid: Vec<ToolCall> = out
            .calls
            .iter()
            .filter(|c| c.input.is_ok())
            .cloned()
            .collect();
        let mut outputs = if valid.is_empty() {
            Vec::new()
        } else {
            host.call_batch(&valid, TurnFlags { tainted }, cancel).await
        }
        .into_iter();
        let mut results = Vec::with_capacity(out.calls.len());
        for c in &out.calls {
            let output = match &c.input {
                Err(raw) => invalid_arguments(raw),
                Ok(_) => outputs.next().unwrap_or_else(|| ToolOutput {
                    text: "tool_host_error: no output for this call".into(),
                    is_error: true,
                    provenance: Provenance::Policy,
                    taints: false,
                    info: Default::default(),
                }),
            };
            tainted |= output.taints;
            let step = tool_step(redactor, c, status_of(&output, cancel), Some(&output));
            steps.push(step.clone());
            emit_step(&mut emit, step);
            results.push(ToolResult {
                call_id: c.id.clone(),
                name: c.name.clone(),
                // A stored key read from a file or a command stays here (S-08).
                output: redactor.redact_known(&for_model(&output)),
                is_error: output.is_error,
            });
        }
        this.results = results
            .iter()
            .map(|r| SavedResult {
                call_id: r.call_id.clone(),
                name: r.name.clone(),
                output: r.output.clone(),
                is_error: r.is_error,
            })
            .collect();
        rounds.push(this);

        let mut assistant = ChatMessage::text(Role::Assistant, out.text);
        assistant.state = out.state;
        assistant.tool_calls = out.calls;
        let mut answers = ChatMessage::text(Role::User, "");
        answers.tool_results = results;
        req.messages.push(assistant);
        req.messages.push(answers);
        if cancel.is_cancelled() {
            break AgentEnd::Turn(TurnEnd::Cancelled);
        }
        if let Some(code) = host.stopped() {
            break AgentEnd::Stopped(code);
        }
    };
    AgentOutcome {
        rounds,
        text,
        reasoning,
        usage,
        steps,
        end,
        tainted,
        duration: start.elapsed(),
    }
}

fn join_text(acc: &mut String, more: &str) {
    if more.is_empty() {
        return;
    }
    if !acc.is_empty() {
        acc.push_str("\n\n");
    }
    acc.push_str(more);
}

fn add(a: TokenUsage, b: TokenUsage) -> TokenUsage {
    TokenUsage {
        input: a.input.saturating_add(b.input),
        output: a.output.saturating_add(b.output),
        cache_read: a.cache_read.saturating_add(b.cache_read),
        cache_write: a.cache_write.saturating_add(b.cache_write),
        reasoning: a.reasoning.saturating_add(b.reasoning),
    }
}

fn saved(c: &ToolCall, output: &str, is_error: bool) -> SavedResult {
    SavedResult {
        call_id: c.id.clone(),
        name: c.name.clone(),
        output: output.into(),
        is_error,
    }
}

/// The model's own arguments were not a JSON object (c1): say why and quote
/// the start, so it can correct them.
fn invalid_arguments(raw: &str) -> ToolOutput {
    let quote = cut(raw, RAW_ARGS_QUOTE);
    ToolOutput {
        text: format!(
            "invalid_tool_arguments: the arguments must be one JSON object matching the tool's schema. They started with: {quote}"
        ),
        is_error: true,
        provenance: Provenance::Policy,
        taints: false,
        info: Default::default(),
    }
}

/// Tool output as the model sees it: outside content in an untrusted `<data>`
/// envelope (A-01); the core's own refusals as plain text.
fn for_model(o: &ToolOutput) -> String {
    let source = match &o.provenance {
        Provenance::File(p) => format!("file:{p}"),
        Provenance::Shell(p) => format!("shell:{p}"),
        Provenance::Memory => "memory".into(),
        Provenance::Mcp(t) => format!("mcp:{t}"),
        Provenance::Policy => return o.text.clone(),
    };
    envelope(&source, Trust::Untrusted, &o.text)
}

fn kind_of(name: &str) -> ToolKind {
    if name.starts_with("fs_") {
        ToolKind::File
    } else if name == "shell_run" {
        ToolKind::Command
    } else if name.starts_with("memory_") {
        ToolKind::Memory
    } else {
        ToolKind::Mcp
    }
}

/// The step line's target: path, command line, memory id or `server/tool`.
fn target_of(c: &ToolCall) -> String {
    let Ok(v) = &c.input else {
        return String::new();
    };
    let field = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    match kind_of(&c.name) {
        ToolKind::File => field("path").unwrap_or_default(),
        ToolKind::Command => v
            .get("argv")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default(),
        ToolKind::Memory => field("memory_id").unwrap_or_default(),
        _ => c
            .name
            .strip_prefix("mcp__")
            .map(|r| r.replacen("__", "/", 1))
            .unwrap_or_else(|| c.name.clone()),
    }
}

/// Refusals of the core that a permission or a limit explains; any other error
/// is a call that did not work.
const DENIALS: &[&str] = &[
    "outside_grants",
    "forbidden_path",
    "exec_disabled",
    "policy_abuse",
    "approval_limit",
    "too_many_requests",
    "request_too_long",
    "redacted_content",
];

/// The code of `error: <code>` or `error: <code>: <why>`. A tool's own text may
/// start the same way, so only what looks like a code counts.
fn error_code(o: &ToolOutput) -> Option<&str> {
    let rest = o.text.strip_prefix("error: ").filter(|_| o.is_error)?;
    let code = rest.split(':').next()?;
    (code.len() <= 40 && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')).then_some(code)
}

fn status_of(o: &ToolOutput, cancel: &CancellationToken) -> ToolStatus {
    if !o.is_error {
        return ToolStatus::Done;
    }
    if o.provenance != Provenance::Policy {
        return ToolStatus::Failed;
    }
    match error_code(o) {
        Some("denied_by_user" | "approval_expired") => ToolStatus::DeniedByUser,
        Some(c) if DENIALS.contains(&c) => ToolStatus::Denied,
        _ if cancel.is_cancelled() => ToolStatus::Cancelled,
        _ => ToolStatus::Failed,
    }
}

/// A call as the chat shows it, live and in the history; redacted.
pub fn tool_step(
    redactor: &Redactor,
    c: &ToolCall,
    status: ToolStatus,
    output: Option<&ToolOutput>,
) -> ToolStep {
    let input = match &c.input {
        Ok(v) => v.to_string(),
        Err(raw) => raw.clone(),
    };
    let target = redactor.redact(&cut(&target_of(c), 300));
    let info = output.map(|o| o.info.clone()).unwrap_or_default();
    ToolStep {
        call_id: c.id.clone(),
        name: c.name.clone(),
        kind: kind_of(&c.name),
        status,
        input_preview: Some(redactor.redact(&preview(&input))),
        output_preview: output.map(|o| redactor.redact(&preview(&o.text))),
        output_bytes: output
            .filter(|o| o.text.len() > PREVIEW_BYTES)
            .map(|o| u32::try_from(o.text.len()).unwrap_or(u32::MAX)),
        duration_ms: info.duration_ms,
        exit_code: info.exit_code,
        approval_id: info.approval_id,
        audit_seq: None,
        error: output
            .and_then(error_code)
            .map(|code| ApiError::new(code).with_param("path", &target)),
        target,
    }
}

fn emit_step(emit: &mut impl FnMut(Batch), step: ToolStep) {
    emit(Batch {
        deltas: vec![StreamDelta {
            kind: StreamKind::Tool,
            text: String::new(),
            tool: Some(step),
        }],
        first_at: SystemTime::now(),
    });
}

/// At most [`PREVIEW_LINES`] lines and [`PREVIEW_BYTES`] bytes.
fn preview(s: &str) -> String {
    let lines: String = s.lines().take(PREVIEW_LINES).collect::<Vec<_>>().join("\n");
    cut(&lines, PREVIEW_BYTES)
}

fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}[...]", &s[..end])
}

#[cfg(test)]
mod tests;
