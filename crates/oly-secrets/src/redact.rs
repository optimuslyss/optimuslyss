//! Redactor (SRS ADR-08, S-08, S-09, req. 8): every loaded secret in its raw,
//! base64, base64url, URL-encoded and JSON-escaped forms, plus the known key
//! shapes of each vendor and keys in headers and URLs.

use std::io::Write;
use std::ops::Range;
use std::sync::{Arc, LazyLock, RwLock};

use aho_corasick::{AhoCorasick, MatchKind};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use oly_domain::ApiError;
use regex::Regex;
use regex_automata::hybrid::dfa::{Cache, DFA};
use regex_automata::util::start;
use regex_automata::{Anchored, MatchKind as DfaMatchKind};
use zeroize::Zeroizing;

use crate::envelope::SecretValue;

/// What every hidden span becomes.
pub const REDACTED: &str = "[REDACTED]";

/// Secrets shorter than this are refused: they would hide ordinary words (S-08).
pub const MIN_SECRET_LEN: usize = 8;

/// A match still growing past this size is sent as one `[REDACTED]` and the
/// rest of that token is dropped, so a stream cannot make the redactor hold
/// unbounded text nor leak the tail of a long key.
const MAX_PENDING: usize = 64 * 1024;

/// Known shapes (S-09). The `s` group, when present, is the part hidden; the
/// rest (header name, `?key=`) stays readable.
static PATTERNS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        ("anthropic", r"sk-ant-[a-z0-9]+-[A-Za-z0-9_-]{20,}"),
        ("openrouter", r"sk-or-v1-[0-9a-f]{64}"),
        ("openai", r"sk-(?:proj-|svcacct-|admin-)?[A-Za-z0-9_-]{20,}"),
        ("google", r"AIza[0-9A-Za-z_-]{35}"),
        ("bearer", r#"(?i)bearer\s+(?P<s>[^\s"']+)"#),
        (
            "header",
            r#"(?i)(?:x-api-key|x-goog-api-key|authorization)["']?\s*[:=]\s*["']?(?P<s>[^\s"']+)"#,
        ),
        (
            "url_param",
            r#"(?i)[?&](?:key|api_key|apikey|token|access_token)=(?P<s>[^&\s"']+)"#,
        ),
    ]
    .into_iter()
    .map(|(name, re)| (name, Regex::new(re).expect("valid pattern")))
    .collect()
});

/// [`PATTERNS`] as one anchored lazy DFA that keeps every thread (`All`): a
/// stream tail that has not hit a dead state may still grow into a match
/// (header name and `Bearer` included).
static SHAPES: LazyLock<DFA> = LazyLock::new(|| {
    let res: Vec<&str> = PATTERNS.iter().map(|(_, re)| re.as_str()).collect();
    DFA::builder()
        .configure(DFA::config().match_kind(DfaMatchKind::All))
        .build_many(&res)
        .expect("valid pattern")
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretTooShort;

impl std::fmt::Display for SecretTooShort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "secret shorter than {MIN_SECRET_LEN} characters")
    }
}

impl std::error::Error for SecretTooShort {}

/// Shared redactor: clone it freely (one `Arc` inside). Register each secret
/// when it is loaded or saved and forget it when it is removed.
#[derive(Clone, Default)]
pub struct Redactor {
    inner: Arc<RwLock<Inner>>,
}

#[derive(Default)]
struct Inner {
    /// Registered secrets, so the automaton can be rebuilt on change.
    secrets: Vec<Zeroizing<String>>,
    /// Every form of every secret, leftmost-longest. `None` when empty.
    forms: Option<AhoCorasick>,
    /// The same forms, for the prefix test of [`StreamRedactor`].
    form_list: Vec<Zeroizing<String>>,
    longest_form: usize,
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Hides `secret` from now on. Registering twice is harmless.
    pub fn add(&self, secret: &SecretValue) -> Result<(), SecretTooShort> {
        let value = secret.expose();
        if value.chars().count() < MIN_SECRET_LEN {
            return Err(SecretTooShort);
        }
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        if !inner.secrets.iter().any(|s| s.as_str() == value) {
            inner.secrets.push(Zeroizing::new(value.to_owned()));
            inner.rebuild();
        }
        Ok(())
    }

    pub fn remove(&self, secret: &SecretValue) {
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        inner.secrets.retain(|s| s.as_str() != secret.expose());
        inner.rebuild();
    }

    pub fn redact(&self, text: &str) -> String {
        apply(text, &self.spans(text))
    }

    /// Hides only the registered secrets, not the known shapes. For text the
    /// model reads back (hiding `Authorization: ...` in a source file would make
    /// it write `[REDACTED]` into the file) and for what the owner approves (an
    /// agent could dress a command as a token to hide it).
    pub fn redact_known(&self, text: &str) -> String {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        match &inner.forms {
            Some(ac) => {
                let spans: Vec<_> = ac.find_iter(text).map(|m| m.range()).collect();
                apply(text, &spans)
            }
            None => text.to_owned(),
        }
    }

    /// The same error with every param redacted; for the single boundary
    /// function that serialises errors (`to_wire`, S-08 item 3).
    pub fn redact_error(&self, mut err: ApiError) -> ApiError {
        for value in err.params.values_mut() {
            *value = self.redact(value);
        }
        err
    }

    /// One redactor per stream of deltas (text and reasoning apart).
    pub fn stream(&self) -> StreamRedactor {
        StreamRedactor {
            redactor: self.clone(),
            pending: Zeroizing::new(String::new()),
            swallowing: false,
            cache: SHAPES.create_cache(),
        }
    }

    /// An `io::Write` that redacts what it buffered on flush or drop. For
    /// `tracing_subscriber::fmt().with_writer(move || r.writer(std::io::stderr()))`:
    /// the formatter makes one writer per event, so each line is whole.
    pub fn writer<W: Write>(&self, inner: W) -> RedactingWriter<W> {
        RedactingWriter {
            redactor: self.clone(),
            inner,
            buf: Zeroizing::new(Vec::new()),
        }
    }

    /// Replaces the panic hook with one that prints the redacted message to
    /// stderr (S-08 item 2). Call once at start, after the logger.
    pub fn install_panic_hook(&self) {
        let redactor = self.clone();
        std::panic::set_hook(Box::new(move |info| {
            let line = redactor.redact(&info.to_string());
            let _ = writeln!(std::io::stderr(), "{line}");
        }));
    }

    /// Sorted, disjoint byte ranges to hide.
    fn spans(&self, text: &str) -> Vec<Range<usize>> {
        merge(
            self.matches(text)
                .into_iter()
                .map(|(hide, _)| hide)
                .collect(),
        )
    }

    /// Every range to hide, with where its whole match (its context) starts.
    fn matches(&self, text: &str) -> Vec<(Range<usize>, usize)> {
        let mut found = Vec::new();
        {
            let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
            if let Some(ac) = &inner.forms {
                found.extend(ac.find_iter(text).map(|m| (m.range(), m.start())));
            }
        }
        for (_, re) in PATTERNS.iter() {
            for caps in re.captures_iter(text) {
                let whole = caps.get(0).expect("group 0");
                let hide = caps.name("s").unwrap_or(whole);
                found.push((hide.range(), whole.start()));
            }
        }
        found
    }

    /// Start of the earliest tail of `text` that may still grow into a secret:
    /// a proper prefix of a registered form or of a known shape. `text.len()`
    /// when none can, so ordinary text is never held.
    fn may_grow_from(&self, text: &str, cache: &mut Cache) -> usize {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let bytes = text.as_bytes();
        (0..text.len())
            .filter(|&at| text.is_char_boundary(at))
            .find(|&at| {
                let tail = &bytes[at..];
                (tail.len() < inner.longest_form
                    && inner
                        .form_list
                        .iter()
                        .any(|f| f.len() > tail.len() && f.as_bytes().starts_with(tail)))
                    || shape_may_grow(cache, tail)
            })
            .unwrap_or(text.len())
    }
}

/// Whether `tail` is still alive in [`SHAPES`]; a DFA that gives up counts as alive.
fn shape_may_grow(cache: &mut Cache, tail: &[u8]) -> bool {
    let Ok(mut state) = SHAPES.start_state(cache, &start::Config::new().anchored(Anchored::Yes))
    else {
        return true;
    };
    for &b in tail {
        match SHAPES.next_state(cache, state, b) {
            Ok(next) if next.is_dead() => return false,
            Ok(next) => state = next,
            Err(_) => return true,
        }
    }
    // Matches are delayed one byte: a match state may only say that a match
    // ended before the last byte, so it is alive only if some byte goes on.
    !state.is_match()
        || (0..=u8::MAX).any(|b| {
            SHAPES
                .next_state(cache, state, b)
                .map_or(true, |next| !next.is_dead())
        })
}

impl Inner {
    fn rebuild(&mut self) {
        let mut forms: Vec<String> = Vec::new();
        for s in &self.secrets {
            for form in forms_of(s) {
                if !forms.contains(&form) {
                    forms.push(form);
                }
            }
        }
        self.longest_form = forms.iter().map(String::len).max().unwrap_or(0);
        self.forms = (!forms.is_empty()).then(|| {
            AhoCorasick::builder()
                .match_kind(MatchKind::LeftmostLongest)
                .build(&forms)
                .expect("literal patterns build")
        });
        self.form_list = forms.into_iter().map(Zeroizing::new).collect();
    }
}

/// Raw, base64 (padded and not), base64url, URL-encoded and JSON-escaped.
fn forms_of(secret: &str) -> Vec<String> {
    let bytes = secret.as_bytes();
    vec![
        secret.to_owned(),
        STANDARD.encode(bytes),
        STANDARD_NO_PAD.encode(bytes),
        URL_SAFE_NO_PAD.encode(bytes),
        url_encode(secret),
        json_escape(secret),
    ]
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn json_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

fn merge(mut spans: Vec<Range<usize>>) -> Vec<Range<usize>> {
    spans.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    let mut out: Vec<Range<usize>> = Vec::with_capacity(spans.len());
    for s in spans {
        match out.last_mut() {
            Some(last) if s.start <= last.end => last.end = last.end.max(s.end),
            _ => out.push(s),
        }
    }
    out
}

fn apply(text: &str, spans: &[Range<usize>]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for s in spans {
        out.push_str(&text[at..s.start]);
        out.push_str(REDACTED);
        at = s.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Redacts a stream whose secrets may be split across chunks (S-08 item 4).
/// Holds back only the tail that may still grow into a secret (a prefix of a
/// registered form or of a known shape, with its context) and any match that
/// is not released whole, until the next chunk or [`Self::finish`].
pub struct StreamRedactor {
    redactor: Redactor,
    pending: Zeroizing<String>,
    /// Dropping the rest of an over-long match until the token ends.
    swallowing: bool,
    cache: Cache,
}

/// Ends every pattern body (`[A-Za-z0-9_-]`, `[^\s"']`). Not `&`: it ends a URL
/// parameter, but a `Bearer` token may hold one, and its tail would leak.
fn ends_token(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'')
}

impl StreamRedactor {
    /// Text safe to send now; may be empty.
    pub fn push(&mut self, mut chunk: &str) -> String {
        if self.swallowing {
            match chunk.find(ends_token) {
                Some(end) => {
                    self.swallowing = false;
                    chunk = &chunk[end..];
                }
                None => return String::new(),
            }
        }
        self.pending.push_str(chunk);
        let text = self.pending.as_str();
        let found = self.redactor.matches(text);
        let mut cut = self.redactor.may_grow_from(text, &mut self.cache);
        // A match reaching the end or past the cut is held from its context
        // on, so it is matched again, whole, with what comes next.
        while let Some(start) = found
            .iter()
            .filter(|(hide, _)| hide.end > cut || hide.end == text.len())
            .map(|&(_, start)| start)
            .min()
            .filter(|&start| start < cut)
        {
            cut = start;
        }
        let spans = merge(found.into_iter().map(|(hide, _)| hide).collect());
        let done: Vec<Range<usize>> = spans.into_iter().filter(|s| s.end <= cut).collect();
        let mut out = apply(&text[..cut], &done);
        if text.len() - cut > MAX_PENDING {
            out.push_str(REDACTED);
            self.swallowing = true;
            self.pending = Zeroizing::new(String::new());
        } else {
            self.pending = Zeroizing::new(text[cut..].to_owned());
        }
        out
    }

    /// Bytes held back for the next chunk.
    pub fn held(&self) -> usize {
        self.pending.len()
    }

    /// The rest, redacted; call at the end of the turn (done, failed or cancelled).
    pub fn finish(&mut self) -> String {
        self.swallowing = false;
        let rest = std::mem::take(&mut *self.pending);
        self.redactor.redact(&Zeroizing::new(rest))
    }
}

/// See [`Redactor::writer`].
pub struct RedactingWriter<W: Write> {
    redactor: Redactor,
    inner: W,
    buf: Zeroizing<Vec<u8>>,
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            let text = self.redactor.redact(&String::from_utf8_lossy(&self.buf));
            self.buf.clear();
            self.inner.write_all(text.as_bytes())?;
        }
        self.inner.flush()
    }
}

impl<W: Write> Drop for RedactingWriter<W> {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Fake key in the Anthropic shape; never a real one.
    const CANARY: &str = "sk-ant-api03-CANARY0e1f2a3b4c5d6e7f8a9b0c1d2e3f-zz";

    fn redactor() -> Redactor {
        let r = Redactor::new();
        r.add(&SecretValue::new(CANARY.into())).unwrap();
        r
    }

    /// #38: past the limit the rest of a token is dropped, `&` included.
    #[test]
    fn the_tail_of_a_huge_token_never_leaks_after_an_ampersand() {
        let mut s = Redactor::new().stream();
        let mut out = s.push(&format!("Bearer {}", "a".repeat(MAX_PENDING + 1)));
        out += &s.push("bbb&TAIL-OF-THE-TOKEN");
        out += &s.push(" fim");
        out += &s.finish();
        assert!(!out.contains("TAIL") && out.ends_with(" fim"), "{out}");
    }

    #[test]
    fn redact_known_hides_registered_secrets_and_no_shape() {
        let text = format!("k={CANARY} Authorization: getToken()");
        assert_eq!(
            redactor().redact_known(&text),
            "k=[REDACTED] Authorization: getToken()"
        );
    }

    fn leaks(text: &str) -> bool {
        forms_of(CANARY).iter().any(|f| text.contains(f.as_str())) || text.contains("CANARY0e1f")
    }

    #[test]
    fn hides_every_form_of_a_registered_secret() {
        let r = redactor();
        for form in forms_of(CANARY) {
            let out = r.redact(&format!("before {form} after"));
            assert!(!leaks(&out), "{out}");
            assert!(out.starts_with("before ") && out.ends_with(" after"));
        }
    }

    #[test]
    fn short_secret_is_refused() {
        assert_eq!(
            Redactor::new().add(&SecretValue::new("1234567".into())),
            Err(SecretTooShort)
        );
    }

    #[test]
    fn remove_stops_hiding_unknown_shapes() {
        let r = Redactor::new();
        let custom = SecretValue::new("hunter2-custom-token".into());
        r.add(&custom).unwrap();
        assert_eq!(r.redact("x hunter2-custom-token"), "x [REDACTED]");
        r.remove(&custom);
        assert_eq!(r.redact("x hunter2-custom-token"), "x hunter2-custom-token");
    }

    /// Synthetic examples per pattern (S-09); none is a real key.
    #[test]
    fn known_shapes_are_hidden() {
        let r = Redactor::new();
        let cases = [
            (
                "anthropic",
                "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAA_-x",
                "[REDACTED]",
            ),
            ("openai", "sk-proj-BBBBBBBBBBBBBBBBBBBBBBBB", "[REDACTED]"),
            ("openai", "sk-CCCCCCCCCCCCCCCCCCCCCCCC", "[REDACTED]"),
            (
                "openrouter",
                &format!("sk-or-v1-{}", "0a".repeat(32)),
                "[REDACTED]",
            ),
            (
                "google",
                "AIzaDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD",
                "[REDACTED]",
            ),
            (
                "bearer",
                "Authorization: Bearer abc.def",
                "Authorization: [REDACTED] [REDACTED]",
            ),
            (
                "header",
                "x-goog-api-key: zzz123",
                "x-goog-api-key: [REDACTED]",
            ),
            ("header", "X-API-KEY=zzz123", "X-API-KEY=[REDACTED]"),
            (
                "header",
                r#"{"x-api-key":"zzz123","n":1}"#,
                r#"{"x-api-key":"[REDACTED]","n":1}"#,
            ),
            (
                "header",
                r#"{'Authorization': 'abc.def'}"#,
                r#"{'Authorization': '[REDACTED]'}"#,
            ),
            (
                "url_param",
                "https://h/cb?access_token=abc123&x=1",
                "https://h/cb?access_token=[REDACTED]&x=1",
            ),
            (
                "url_param",
                "GET https://h/v1/models?key=abc123&alt=sse",
                "GET https://h/v1/models?key=[REDACTED]&alt=sse",
            ),
        ];
        for (name, input, want) in cases {
            assert!(PATTERNS.iter().any(|(n, _)| *n == name));
            assert_eq!(r.redact(input), want, "{name}");
        }
        assert_eq!(r.redact("nothing to hide here"), "nothing to hide here");
    }

    #[test]
    fn redact_error_hides_params() {
        let err =
            ApiError::new("invalid_api_key").with_param("detail", format!("bad key {CANARY}"));
        let out = redactor().redact_error(err);
        assert!(!leaks(&out.params["detail"]));
    }

    /// Canary split at every position into three deltas, inside JSON and plain
    /// text: the concatenated output never holds it and keeps the rest (S-08).
    #[test]
    fn stream_hides_a_key_split_across_deltas() {
        let r = redactor();
        let text = format!("Your key is {CANARY}, ok? Done – ✓ ");
        for i in 0..text.len() {
            for j in i..text.len() {
                if !text.is_char_boundary(i) || !text.is_char_boundary(j) {
                    continue;
                }
                let mut s = r.stream();
                let mut out = String::new();
                for part in [&text[..i], &text[i..j], &text[j..]] {
                    let piece = s.push(part);
                    assert!(!leaks(&piece));
                    out.push_str(&piece);
                }
                out.push_str(&s.finish());
                assert_eq!(out, "Your key is [REDACTED], ok? Done – ✓ ");
            }
        }
    }

    #[test]
    fn stream_holds_a_pattern_match_that_may_still_grow() {
        let mut s = Redactor::new().stream();
        let mut out = s.push(&format!("{}sk-proj-{}", "a".repeat(300), "B".repeat(30)));
        out.push_str(&s.push(&"B".repeat(30)));
        out.push_str(&s.push(" end"));
        out.push_str(&s.finish());
        assert_eq!(out, format!("{}[REDACTED] end", "a".repeat(300)));
    }

    #[test]
    fn stream_never_releases_an_over_long_match() {
        let mut s = Redactor::new().stream();
        let mut out = s.push("x sk-proj-");
        for _ in 0..5 {
            out.push_str(&s.push(&"B".repeat(20_000)));
        }
        out.push_str(&s.push("BBBB"));
        out.push_str(&s.push("BB end"));
        out.push_str(&s.finish());
        assert_eq!(out, "x [REDACTED] end");
    }

    #[test]
    fn stream_flushes_text_without_secrets() {
        let mut s = Redactor::new().stream();
        let long = "lorem ipsum ".repeat(40);
        assert_eq!(s.push(&long), long);
        assert_eq!(s.finish(), "");
    }

    /// Ordinary text leaves with its own delta; only a last token that may
    /// still become a secret waits for the next one.
    #[test]
    fn stream_releases_ordinary_text_delta_by_delta() {
        let mut s = redactor().stream();
        for delta in ["The ", "sky", " turned", " blue ", "and the", " end.\n"] {
            assert_eq!(s.push(delta), delta);
        }
        assert_eq!(s.push("Hello sk"), "Hello ");
        assert_eq!(s.push("ip it"), "skip it");
        assert_eq!(s.finish(), "");
    }

    /// Known shapes and registered secrets (every form) cut into 1-, 3- and
    /// 7-byte deltas at every offset, so cuts fall inside prefixes and bodies.
    #[test]
    fn stream_hides_keys_cut_into_small_pieces() {
        let r = redactor();
        let custom = "hunter2-custom-token";
        r.add(&SecretValue::new(custom.into())).unwrap();
        let mut texts = vec![
            "use sk-proj-BBBBBBBBBBBBBBBBBBBBBBBB now".to_owned(),
            format!("or sk-or-v1-{} then", "0a".repeat(32)),
            "AIzaDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD here".to_owned(),
            "Authorization: Bearer abc.def\n".to_owned(),
            r#"{"x-api-key":"zzz123","n":1}"#.to_owned(),
            "GET https://h/v1/models?key=abc123&alt=sse".to_owned(),
        ];
        for form in forms_of(CANARY).into_iter().chain(forms_of(custom)) {
            texts.push(format!("key {form} ok"));
        }
        for text in &texts {
            let want = r.redact(text);
            for size in [1, 3, 7] {
                for pad in 0..size {
                    let text = format!("{}{text}", " ".repeat(pad));
                    let mut s = r.stream();
                    let mut out = String::new();
                    for piece in text.as_bytes().chunks(size) {
                        let piece = s.push(std::str::from_utf8(piece).unwrap());
                        assert!(!leaks(&piece) && !piece.contains(custom), "{piece}");
                        out.push_str(&piece);
                    }
                    out.push_str(&s.finish());
                    assert_eq!(out, format!("{}{want}", " ".repeat(pad)), "{size}");
                }
            }
        }
    }

    /// A key prefix that a delimiter ends can no longer become a key: it leaves.
    /// `Bearer ` is the exception: its pattern spans the space, so it waits.
    #[test]
    fn stream_releases_a_key_prefix_followed_by_a_space() {
        let mut s = redactor().stream();
        for delta in [
            "try sk-ant- ",
            "sk- ",
            "AIza ",
            &format!("{} ", &CANARY[..10]),
        ] {
            assert_eq!(s.push(delta), delta);
        }
        assert_eq!(s.push("Bearer "), "");
        assert_eq!(s.push("abc "), "Bearer [REDACTED] ");
        assert_eq!(s.finish(), "");
    }

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn writer_redacts_whole_lines() {
        let sink = Sink::default();
        {
            let mut w = redactor().writer(sink.clone());
            write!(w, "INFO request key=").unwrap();
            write!(w, "{}", &CANARY[..10]).unwrap();
            writeln!(w, "{}", &CANARY[10..]).unwrap();
        }
        let out = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        assert!(!leaks(&out), "{out}");
        assert!(out.starts_with("INFO request key="));
    }

    #[test]
    fn panic_message_is_redacted() {
        let r = redactor();
        let captured = Arc::new(Mutex::new(String::new()));
        let sink = captured.clone();
        let hook_redactor = r.clone();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            *sink.lock().unwrap() = hook_redactor.redact(&info.to_string());
        }));
        let _ = std::panic::catch_unwind(|| panic!("boom with {CANARY}"));
        std::panic::set_hook(previous);
        let out = captured.lock().unwrap().clone();
        assert!(out.contains("boom with [REDACTED]"), "{out}");
    }
}
