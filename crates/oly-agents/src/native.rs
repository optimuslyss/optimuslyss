//! Native agent runtime (M1): one model turn over a [`ModelProvider`], with the
//! deltas coalesced into batches and redacted before they leave (plan §3, req. 8).
//!
//! The runtime knows nothing of the store or the event hub: the core gives it the
//! request, a cancellation token and a sink for the batches, and saves the outcome.

use std::time::{Duration, Instant, SystemTime};

use futures_util::StreamExt;
use oly_domain::TokenUsage;
use oly_domain::events::{StreamDelta, StreamKind};
use oly_providers::{
    FinishReason, ModelProvider, ProviderError, ProviderErrorKind, ProviderEvent, ToolCall,
    TurnRequest, UntrustedDetail, WireState,
};
use oly_secrets::{Redactor, StreamRedactor};
use tokio_util::sync::CancellationToken;

mod agent;
pub use agent::{AgentEnd, AgentOutcome, run_agent, tool_step};

/// A batch opens with its first delta and goes out this long after (SRS §12.2: 16–33 ms).
pub const BATCH_WINDOW: Duration = Duration::from_millis(16);
/// A batch past this many bytes goes out before its window ends.
pub const BATCH_MAX_BYTES: usize = 8 * 1024;

/// Deltas ready for the interface, already redacted.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    /// Consecutive deltas of the same kind are merged.
    pub deltas: Vec<StreamDelta>,
    /// When the first delta of the batch arrived (`CoreEvent.at`, delta-to-paint).
    pub first_at: SystemTime,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TurnEnd {
    Done,
    /// `task.cancel`: the provider stream was dropped, which closes the HTTP request.
    Cancelled,
    /// The vendor's safety filter stopped the answer (D14).
    ContentBlocked,
    Failed {
        error: ProviderError,
        /// Something had arrived before the error: the partial text stays (`stream_interrupted`).
        after_first_byte: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurnOutcome {
    /// Everything that was sent as text deltas, redacted.
    pub text: String,
    pub reasoning: String,
    /// The last usage the provider reported; `None` if it reported none.
    pub usage: Option<TokenUsage>,
    pub end: TurnEnd,
    pub duration: Duration,
    /// Tool calls of this turn (M2), in order; run only when `end` is `Done`.
    pub calls: Vec<ToolCall>,
    /// Vendor state to send back with this assistant message (M2).
    pub state: Option<WireState>,
}

/// Runs one turn. `emit` gets every batch, in order, the last one before this returns.
pub async fn run_turn(
    provider: &dyn ModelProvider,
    req: TurnRequest,
    cancel: &CancellationToken,
    redactor: &Redactor,
    emit: impl FnMut(Batch),
) -> TurnOutcome {
    run_turn_with_clock(provider, req, cancel, redactor, emit, SystemTime::now).await
}

/// [`run_turn`] with the wall clock injected (tests).
async fn run_turn_with_clock(
    provider: &dyn ModelProvider,
    req: TurnRequest,
    cancel: &CancellationToken,
    redactor: &Redactor,
    mut emit: impl FnMut(Batch),
    clock: impl Fn() -> SystemTime,
) -> TurnOutcome {
    let start = Instant::now();
    let mut stream = provider.stream(req);
    let (mut text_r, mut reasoning_r) = (Held::new(redactor), Held::new(redactor));
    let mut acc = Acc::default();
    let mut usage = None;
    let mut got_any = false;
    let mut arrived = clock();
    let mut in_reasoning = false;
    let mut calls = Vec::new();
    let mut state = None;
    let end = loop {
        let deadline = acc.deadline;
        let window = async move {
            match deadline {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => break TurnEnd::Cancelled,
            _ = window => acc.flush(&mut emit),
            ev = stream.next() => match ev {
                None => break TurnEnd::Failed {
                    error: ProviderError {
                        kind: ProviderErrorKind::Protocol,
                        status: None,
                        detail: UntrustedDetail::new("stream ended without a finish"),
                        retry_after_ms: None,
                    },
                    after_first_byte: got_any,
                },
                Some(Err(error)) => break TurnEnd::Failed { error, after_first_byte: got_any },
                Some(Ok(ev)) => {
                    got_any = true;
                    arrived = clock();
                    match ev {
                        ProviderEvent::TextDelta(t) => {
                            // The answer starts: the whole reasoning goes out now, not at the end.
                            if std::mem::take(&mut in_reasoning) {
                                let (out, at) = reasoning_r.finish(arrived);
                                acc.push(StreamKind::Reasoning, out, at, &mut emit);
                                acc.flush(&mut emit);
                            }
                            let (out, at) = text_r.push(&t, arrived);
                            acc.push(StreamKind::Text, out, at, &mut emit)
                        }
                        ProviderEvent::ReasoningDelta(t) => {
                            in_reasoning = true;
                            let (out, at) = reasoning_r.push(&t, arrived);
                            acc.push(StreamKind::Reasoning, out, at, &mut emit)
                        }
                        ProviderEvent::Usage(u) => usage = Some(u),
                        ProviderEvent::ToolCall(c) => calls.push(c),
                        ProviderEvent::State(s) => state = Some(s),
                        ProviderEvent::Finish(FinishReason::ContentFilter) => break TurnEnd::ContentBlocked,
                        ProviderEvent::Finish(_) => break TurnEnd::Done,
                        _ => {}
                    }
                }
            },
        }
    };
    drop(stream);
    let (out, at) = text_r.finish(arrived);
    acc.push(StreamKind::Text, out, at, &mut emit);
    let (out, at) = reasoning_r.finish(arrived);
    acc.push(StreamKind::Reasoning, out, at, &mut emit);
    acc.flush(&mut emit);
    TurnOutcome {
        text: acc.text,
        reasoning: acc.reasoning,
        usage,
        end,
        duration: start.elapsed(),
        calls,
        state,
    }
}

/// A stream redactor and the arrival of the oldest byte it holds back, which
/// may be older than the last batch.
struct Held {
    redactor: StreamRedactor,
    since: Option<SystemTime>,
}

impl Held {
    fn new(redactor: &Redactor) -> Self {
        Self {
            redactor: redactor.stream(),
            since: None,
        }
    }

    /// What is safe to send, and the arrival of its first byte: the oldest
    /// held one if any, else this delta's.
    fn push(&mut self, delta: &str, arrived: SystemTime) -> (String, SystemTime) {
        let at = self.since.unwrap_or(arrived);
        let out = self.redactor.push(delta);
        // What is still held is a suffix: within this delta, or it keeps the older time.
        self.since = match self.redactor.held() {
            0 => None,
            n if n <= delta.len() => Some(arrived),
            _ => Some(at),
        };
        (out, at)
    }

    fn finish(&mut self, arrived: SystemTime) -> (String, SystemTime) {
        let at = self.since.take().unwrap_or(arrived);
        (self.redactor.finish(), at)
    }
}

#[derive(Default)]
struct Acc {
    text: String,
    reasoning: String,
    batch: Vec<StreamDelta>,
    bytes: usize,
    first_at: Option<SystemTime>,
    deadline: Option<tokio::time::Instant>,
}

impl Acc {
    /// The batch's `at` is the earliest arrival of the bytes in it
    /// (`CoreEvent.at`, delta-to-paint), held ones included.
    fn push(
        &mut self,
        kind: StreamKind,
        text: String,
        at: SystemTime,
        emit: &mut impl FnMut(Batch),
    ) {
        if text.is_empty() {
            return;
        }
        if self.first_at.is_none() {
            self.deadline = Some(tokio::time::Instant::now() + BATCH_WINDOW);
        }
        self.first_at = Some(self.first_at.map_or(at, |first| first.min(at)));
        match kind {
            StreamKind::Reasoning => self.reasoning.push_str(&text),
            _ => self.text.push_str(&text),
        }
        self.bytes += text.len();
        match self.batch.last_mut() {
            Some(last) if last.kind == kind => last.text.push_str(&text),
            _ => self.batch.push(StreamDelta {
                kind,
                text,
                tool: None,
            }),
        }
        if self.bytes >= BATCH_MAX_BYTES {
            self.flush(emit);
        }
    }

    fn flush(&mut self, emit: &mut impl FnMut(Batch)) {
        self.deadline = None;
        self.bytes = 0;
        if let Some(first_at) = self.first_at.take()
            && !self.batch.is_empty()
        {
            emit(Batch {
                deltas: std::mem::take(&mut self.batch),
                first_at,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use oly_providers::RemoteModel;
    use oly_secrets::SecretValue;
    use std::sync::Mutex;

    /// Plays `events` (`None` = wait 20 ms), then hangs.
    struct Script(Mutex<Vec<Option<Result<ProviderEvent, ProviderError>>>>);

    impl ModelProvider for Script {
        fn list_models(
            &self,
        ) -> futures_util::future::BoxFuture<'_, Result<Vec<RemoteModel>, ProviderError>> {
            Box::pin(async { Ok(vec![]) })
        }
        fn stream(
            &self,
            _req: TurnRequest,
        ) -> futures_util::stream::BoxStream<'static, Result<ProviderEvent, ProviderError>>
        {
            let events = std::mem::take(&mut *self.0.lock().unwrap());
            stream::iter(events)
                .then(|e| async move {
                    if e.is_none() {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    e
                })
                .filter_map(|e| async move { e })
                .chain(stream::pending())
                .boxed()
        }
    }

    fn text(t: &str) -> Option<Result<ProviderEvent, ProviderError>> {
        Some(Ok(ProviderEvent::TextDelta(t.into())))
    }

    fn req() -> TurnRequest {
        TurnRequest {
            model: "m".into(),
            system: None,
            messages: vec![],
            max_output_tokens: None,
            reasoning: None,
            tools: vec![],
        }
    }

    async fn run(
        events: Vec<Option<Result<ProviderEvent, ProviderError>>>,
        cancel: &CancellationToken,
        redactor: &Redactor,
    ) -> (TurnOutcome, Vec<Batch>) {
        let mut batches = Vec::new();
        let p = Script(Mutex::new(events));
        let out = run_turn(&p, req(), cancel, redactor, |b| batches.push(b)).await;
        (out, batches)
    }

    #[tokio::test(start_paused = true)]
    async fn batches_merge_by_kind_and_close_with_the_window() {
        let (r, a, b, c) = (
            "r".repeat(200),
            "a".repeat(200),
            "b".repeat(200),
            "c".repeat(200),
        );
        let usage = TokenUsage {
            input: 3,
            output: 2,
            ..Default::default()
        };
        let (out, batches) = run(
            vec![
                Some(Ok(ProviderEvent::ReasoningDelta(r.clone()))),
                text(&a),
                text(&b),
                None, // 20 ms: past the 16 ms window
                text(&c),
                Some(Ok(ProviderEvent::Usage(usage))),
                Some(Ok(ProviderEvent::Finish(FinishReason::EndTurn))),
            ],
            &CancellationToken::new(),
            &Redactor::new(),
        )
        .await;
        assert_eq!(out.end, TurnEnd::Done);
        assert_eq!(out.text, format!("{a}{b}{c}"));
        assert_eq!(out.reasoning, r);
        assert_eq!(out.usage, Some(usage));
        // Reasoning alone (cut when the answer starts), then the window, then the end.
        assert_eq!(batches.len(), 3);
        let kinds = |b: &Batch| b.deltas.iter().map(|d| d.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&batches[0]), [StreamKind::Reasoning]);
        assert_eq!(kinds(&batches[1]), [StreamKind::Text], "a and b merged");
        let sent: String = batches
            .iter()
            .flat_map(|b| b.deltas.iter().filter(|d| d.kind == StreamKind::Text))
            .map(|d| d.text.as_str())
            .collect();
        assert_eq!(sent, out.text, "nothing lost or doubled across batches");
    }

    #[tokio::test(start_paused = true)]
    async fn reasoning_goes_out_whole_when_the_answer_starts() {
        let r = "r".repeat(300);
        let (_, batches) = run(
            vec![
                Some(Ok(ProviderEvent::ReasoningDelta(r.clone()))),
                text(&"a".repeat(300)),
                Some(Ok(ProviderEvent::Finish(FinishReason::EndTurn))),
            ],
            &CancellationToken::new(),
            &Redactor::new(),
        )
        .await;
        // Without the cut the held-back reasoning tail would only leave with the turn's end.
        assert_eq!(batches[0].deltas.len(), 1);
        assert_eq!(batches[0].deltas[0].kind, StreamKind::Reasoning);
        assert_eq!(batches[0].deltas[0].text, r);
        assert!(
            batches[1..]
                .iter()
                .flat_map(|b| &b.deltas)
                .all(|d| d.kind == StreamKind::Text)
        );
    }

    /// Runs `events` with a clock that ticks one second per call: call 0 is
    /// the start, call `n` the arrival of the `n`th event.
    async fn run_ticking(events: Vec<Option<Result<ProviderEvent, ProviderError>>>) -> Vec<Batch> {
        let n = std::sync::atomic::AtomicU64::new(0);
        let clock = || {
            let i = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::time::UNIX_EPOCH + Duration::from_secs(1000 + i)
        };
        let mut batches = Vec::new();
        let p = Script(Mutex::new(events));
        run_turn_with_clock(
            &p,
            req(),
            &CancellationToken::new(),
            &Redactor::new(),
            |b| batches.push(b),
            clock,
        )
        .await;
        batches
    }

    fn tick(n: u64) -> SystemTime {
        std::time::UNIX_EPOCH + Duration::from_secs(1000 + n)
    }

    #[tokio::test(start_paused = true)]
    async fn batch_at_is_the_arrival_of_the_first_held_delta() {
        // "Bear" may become `Bearer <token>`: held until "ish " rules it out.
        let batches = run_ticking(vec![
            text("Bear"),
            text("ish "),
            Some(Ok(ProviderEvent::Finish(FinishReason::EndTurn))),
        ])
        .await;
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].deltas[0].text, "Bearish ");
        assert_eq!(batches[0].first_at, tick(1));
    }

    #[tokio::test(start_paused = true)]
    async fn batch_at_counts_bytes_held_across_a_batch() {
        // "a" may begin `authorization:`; the window closes the first batch
        // while it is held, and the next batch starts with it.
        let batches = run_ticking(vec![
            text("Hello "),
            text("a"),
            None, // 20 ms: past the 16 ms window
            text("nd more "),
            Some(Ok(ProviderEvent::Finish(FinishReason::EndTurn))),
        ])
        .await;
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].deltas[0].text, "Hello ");
        assert_eq!(batches[0].first_at, tick(1));
        assert_eq!(batches[1].deltas[0].text, "and more ");
        assert_eq!(batches[1].first_at, tick(2), "arrival of the held \"a\"");
    }

    #[tokio::test(start_paused = true)]
    async fn large_batches_go_out_early() {
        let big = "x".repeat(BATCH_MAX_BYTES + 200);
        let (_, batches) = run(
            vec![
                text(&big),
                text(&"y".repeat(200)),
                Some(Ok(ProviderEvent::Finish(FinishReason::EndTurn))),
            ],
            &CancellationToken::new(),
            &Redactor::new(),
        )
        .await;
        assert_eq!(batches.len(), 2);
        assert!(batches[0].deltas[0].text.len() >= BATCH_MAX_BYTES);
    }

    #[tokio::test(start_paused = true)]
    async fn cancel_keeps_the_partial_text_and_last_usage() {
        let cancel = CancellationToken::new();
        let usage = TokenUsage {
            input: 10,
            output: 1,
            ..Default::default()
        };
        let c = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            c.cancel();
        });
        // The script hangs after its events, like a slow model.
        let (out, batches) = run(
            vec![text("part"), Some(Ok(ProviderEvent::Usage(usage)))],
            &cancel,
            &Redactor::new(),
        )
        .await;
        assert_eq!(out.end, TurnEnd::Cancelled);
        assert_eq!(out.text, "part");
        assert_eq!(out.usage, Some(usage));
        assert_eq!(batches.iter().map(|b| b.deltas.len()).sum::<usize>(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn errors_say_whether_anything_arrived() {
        let err = ProviderError {
            kind: ProviderErrorKind::Network,
            status: None,
            detail: UntrustedDetail::new(""),
            retry_after_ms: None,
        };
        let (out, _) = run(
            vec![Some(Err(err.clone()))],
            &CancellationToken::new(),
            &Redactor::new(),
        )
        .await;
        assert!(matches!(
            out.end,
            TurnEnd::Failed {
                after_first_byte: false,
                ..
            }
        ));
        let (out, _) = run(
            vec![text("a"), Some(Err(err))],
            &CancellationToken::new(),
            &Redactor::new(),
        )
        .await;
        assert!(matches!(
            out.end,
            TurnEnd::Failed {
                after_first_byte: true,
                ..
            }
        ));
        assert_eq!(out.text, "a");
        let (out, _) = run(
            vec![Some(Ok(ProviderEvent::Finish(FinishReason::ContentFilter)))],
            &CancellationToken::new(),
            &Redactor::new(),
        )
        .await;
        assert_eq!(out.end, TurnEnd::ContentBlocked);
    }

    /// A local model (Ollama on a laptop) sends ~4-byte deltas at ~50 B/s: the
    /// first text must leave with its own delta, not ~2.5 s later.
    #[tokio::test(start_paused = true)]
    async fn first_text_leaves_with_its_delta_at_50_bytes_per_second() {
        let answer = "O céu é azul porque a atmosfera espalha mais a luz azul. ".repeat(4);
        let chars: Vec<char> = answer.chars().collect();
        let mut events = Vec::new();
        for piece in chars.chunks(4) {
            events.extend(std::iter::repeat_with(|| None).take(4)); // 80 ms
            events.push(text(&piece.iter().collect::<String>()));
        }
        events.push(Some(Ok(ProviderEvent::Finish(FinishReason::EndTurn))));
        let p = Script(Mutex::new(events));
        let start = tokio::time::Instant::now();
        let mut first = None;
        let out = run_turn(
            &p,
            req(),
            &CancellationToken::new(),
            &Redactor::new(),
            |_| {
                first.get_or_insert(start.elapsed());
            },
        )
        .await;
        let first = first.unwrap();
        eprintln!("first text after {first:?} (first delta at 80ms)");
        assert_eq!(out.text, answer);
        assert!(first < Duration::from_millis(200), "{first:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_secret_split_across_deltas_never_leaves() {
        let redactor = Redactor::new();
        let secret = "sk-canary-0123456789abcdef";
        redactor.add(&SecretValue::new(secret.into())).unwrap();
        let (out, batches) = run(
            vec![
                text("key: sk-canary-01"),
                None,
                text("23456789abcdef done"),
                Some(Ok(ProviderEvent::Finish(FinishReason::EndTurn))),
            ],
            &CancellationToken::new(),
            &redactor,
        )
        .await;
        let sent: String = batches
            .iter()
            .flat_map(|b| b.deltas.iter().map(|d| d.text.as_str()))
            .collect();
        assert_eq!(sent, out.text);
        assert!(!sent.contains("canary") && sent.contains("done"), "{sent}");
    }
}
