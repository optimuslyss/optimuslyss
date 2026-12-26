//! Signed catalog: models, prices, terms (SRS §8.4, `docs/arquitetura/m1-plano.md` §5).
//!
//! The JSON is verified (minisign, Ed25519, pre-hashed) on its **bytes** before
//! any parsing; the signed trusted comment must repeat `seq` and `published_at`.
//! A copy is embedded in the binary and is the floor: a stored catalog that
//! fails verification or is not newer never replaces it (S-17, req. 18).

use std::collections::HashMap;

use oly_domain::{ApiError, CliIntegrity, Price, ReasoningEffort, TokenUsage, Vendor};
use serde::Deserialize;

mod keys {
    include!(concat!(env!("OUT_DIR"), "/keys.rs"));
}

const EMBEDDED_JSON: &[u8] = include_bytes!("../catalog/catalog.json");
const EMBEDDED_SIG: &str = include_str!(concat!(env!("OUT_DIR"), "/catalog.json.minisig"));

/// Largest catalog accepted (req. 18).
pub const MAX_CATALOG_BYTES: usize = 2 * 1024 * 1024;
/// Largest accepted price, µUSD per million tokens (US$ 1,000 / Mtok).
pub const MAX_PRICE: u32 = 1_000_000_000;

/// Why a catalog was refused. All map to `catalog_signature_invalid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    TooLarge,
    /// Bad signature, unknown key, legacy signature or malformed `.minisig`.
    Signature,
    /// The signed trusted comment does not repeat `seq`/`published_at`.
    TrustedComment,
    /// `seq` not above the floor (rollback).
    Rollback {
        seq: u64,
        floor: u64,
    },
    /// Signed but not a valid catalog (schema, price over the cap...).
    Invalid(String),
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge => write!(f, "catalog over {MAX_CATALOG_BYTES} bytes"),
            Self::Signature => f.write_str("catalog signature invalid"),
            Self::TrustedComment => f.write_str("trusted comment does not match the catalog"),
            Self::Rollback { seq, floor } => write!(f, "catalog seq {seq} is not above {floor}"),
            Self::Invalid(why) => write!(f, "invalid catalog: {why}"),
        }
    }
}

impl std::error::Error for CatalogError {}

impl From<&CatalogError> for ApiError {
    fn from(err: &CatalogError) -> Self {
        let reason = match err {
            CatalogError::TooLarge => "too_large",
            CatalogError::Signature => "signature",
            CatalogError::TrustedComment => "trusted_comment",
            CatalogError::Rollback { .. } => "rollback",
            CatalogError::Invalid(_) => "invalid",
        };
        ApiError::new("catalog_signature_invalid").with_param("reason", reason)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The copy compiled into this build.
    Embedded,
    /// A signed copy stored after a download (M2).
    Downloaded,
}

/// Terms state of a vendor for a use case (SRS §8.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermsState {
    Allowed,
    Uncertain,
    Blocked,
    /// A state newer than this build: never a parse error. `Catalog::terms`
    /// returns it as `Blocked`, so callers never see this variant.
    #[serde(other)]
    Unknown,
}

/// `vendors.<vendor>` (L8).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VendorMeta {
    /// `metered` or `local`.
    pub billing: String,
    /// Where the user creates an API key.
    pub console_url: Option<String>,
}

/// One catalog model (HUB-05).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ModelMeta {
    pub id: String,
    pub label: String,
    pub context_window: Option<u32>,
    /// Sent as `max_tokens`; 8,192 when absent (m1-plano §4).
    pub max_output: Option<u32>,
    pub reasoning: Option<Reasoning>,
    pub price: Option<PriceEntry>,
}

/// Levels the model takes and what each one becomes on the wire (D11).
/// Levels this build does not know (`xhigh`, `max`...) are skipped, not an
/// error, so a newer catalog still loads.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "RawReasoning")]
pub struct Reasoning {
    /// `None`: the vendor default is not one of our levels (or not published).
    pub default: Option<ReasoningEffort>,
    pub levels: Vec<ReasoningLevel>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReasoningLevel {
    pub effort: ReasoningEffort,
    /// JSON object deep-merged into the request body by the provider, e.g.
    /// `{"output_config": {"effort": "low"}, "thinking": {...}}`.
    pub wire: serde_json::Map<String, serde_json::Value>,
}

#[derive(Deserialize)]
struct RawReasoning {
    default: Option<String>,
    levels: Vec<RawLevel>,
}

#[derive(Deserialize)]
struct RawLevel {
    effort: String,
    wire: serde_json::Map<String, serde_json::Value>,
}

fn known_effort(name: &str) -> Option<ReasoningEffort> {
    serde_json::from_value(serde_json::Value::String(name.to_owned())).ok()
}

impl From<RawReasoning> for Reasoning {
    fn from(raw: RawReasoning) -> Self {
        Self {
            default: raw.default.as_deref().and_then(known_effort),
            levels: raw
                .levels
                .into_iter()
                .filter_map(|l| {
                    Some(ReasoningLevel {
                        effort: known_effort(&l.effort)?,
                        wire: l.wire,
                    })
                })
                .collect(),
        }
    }
}

/// Catalog price with its source; µUSD per million tokens (D16).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PriceEntry {
    pub input: u32,
    pub output: u32,
    pub cache_read: Option<u32>,
    pub cache_write: Option<u32>,
    /// Official page the price came from.
    pub source: String,
    /// Date the page was read (`YYYY-MM-DD`).
    pub as_of: String,
}

impl PriceEntry {
    pub fn price(&self) -> Price {
        Price {
            input: self.input,
            output: self.output,
            cache_read: self.cache_read,
            cache_write: self.cache_write,
        }
    }
}

impl ModelMeta {
    /// Levels for the selector; empty hides it.
    pub fn reasoning_levels(&self) -> Vec<ReasoningEffort> {
        self.reasoning
            .iter()
            .flat_map(|r| r.levels.iter().map(|l| l.effort))
            .collect()
    }

    pub fn default_reasoning(&self) -> Option<ReasoningEffort> {
        self.reasoning.as_ref().and_then(|r| r.default)
    }

    /// Body fragment for `effort`; `None` if the model does not take it.
    pub fn reasoning_wire(
        &self,
        effort: ReasoningEffort,
    ) -> Option<&serde_json::Map<String, serde_json::Value>> {
        self.reasoning
            .as_ref()?
            .levels
            .iter()
            .find(|l| l.effort == effort)
            .map(|l| &l.wire)
    }
}

/// One `terms` entry: a vendor's terms for one way of paying (SRS §8.4).
#[derive(Debug, Clone, Deserialize)]
pub struct TermsEntry {
    pub vendor: String,
    /// `api_key` or `subscription`.
    pub auth: String,
    /// The day the terms were read; the owner sees it when connecting (HUB-03).
    #[serde(default)]
    pub read_at: String,
    /// Where they were read (a URL, or the policy report for API keys).
    #[serde(default)]
    pub source: String,
    /// Interface string with the one-sentence summary.
    #[serde(default)]
    pub summary_key: String,
    cases: HashMap<String, TermsState>,
    /// Server mode with an `uncertain` case needs the owner's recorded ack (§8.5).
    #[serde(default)]
    pub server_requires_ack: bool,
}

impl TermsEntry {
    /// The state of a use case; an unknown state from a newer catalog is `Blocked`.
    pub fn case(&self, case: &str) -> Option<TermsState> {
        self.cases.get(case).copied().map(|t| {
            if t == TermsState::Unknown {
                TermsState::Blocked
            } else {
                t
            }
        })
    }

    /// Every use case, sorted by name, with unknown states as `Blocked`.
    pub fn cases(&self) -> Vec<(&str, TermsState)> {
        let mut v: Vec<_> = self
            .cases
            .keys()
            .filter_map(|k| Some((k.as_str(), self.case(k)?)))
            .collect();
        v.sort_by_key(|(k, _)| *k);
        v
    }
}

/// One agent CLI the app knows how to run (`clis`, m3-plano §3).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CliMeta {
    /// snake_case vendor (`claude_code`, `codex`, `opencode`, `antigravity`).
    pub vendor: String,
    /// Executable name looked up on the machine.
    pub exe: String,
    /// The vendor's installer page; the app never installs (RNF-OSS-09).
    pub install_url: String,
    /// Lowest version with a recorded contract (S-04); below it: `blocked_version`.
    pub min_version: String,
    #[serde(default)]
    pub blocked_versions: Vec<String>,
    /// Official hashes, when the vendor publishes them.
    #[serde(default)]
    pub releases: Vec<CliRelease>,
    /// Variables removed from the CLI's environment and zeroed in its settings:
    /// they change where it connects or who it says it is (§8.3, rule 2).
    #[serde(default)]
    pub env_denylist: Vec<String>,
    /// Variables copied, by name and as opaque values, into this CLI's child
    /// only (§8.3, rule 1c).
    #[serde(default)]
    pub env_allow: Vec<String>,
    /// More paths (relative to the home) for the deny list of the app's tools;
    /// the built-in list is never shortened by the catalog.
    #[serde(default)]
    pub deny_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CliRelease {
    pub version: String,
    /// `<os>-<arch>` as Rust names them (`linux-x86_64`, `windows-x86_64`).
    pub platform: String,
    pub sha256: String,
}

impl CliMeta {
    /// Integrity of an installed copy (m3-plano §4): a blocked or too old
    /// version first, then the hash against the vendor's for this version and
    /// platform; no published hash is `Unverifiable`.
    pub fn integrity(&self, version: Option<&str>, sha256: &str, platform: &str) -> CliIntegrity {
        let Some(version) = version else {
            return CliIntegrity::BlockedVersion;
        };
        if self.blocked_versions.iter().any(|b| b == version)
            || version_lt(version, &self.min_version)
        {
            return CliIntegrity::BlockedVersion;
        }
        match self
            .releases
            .iter()
            .find(|r| r.version == version && r.platform == platform)
        {
            Some(r) if r.sha256.eq_ignore_ascii_case(sha256) => CliIntegrity::Verified,
            Some(_) => CliIntegrity::Mismatch,
            None => CliIntegrity::Unverifiable,
        }
    }
}

/// `a < b` for dotted numeric versions; missing parts count as 0.
fn version_lt(a: &str, b: &str) -> bool {
    let nums = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (nums(a), nums(b));
    let n = a.len().max(b.len());
    (0..n)
        .map(|i| a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0)))
        .find(|o| o.is_ne())
        .is_some_and(|o| o.is_lt())
}

#[derive(Debug, Clone, Deserialize)]
struct Doc {
    schema: u32,
    seq: u64,
    version: String,
    published_at: String,
    prices_as_of: String,
    /// Keyed by the snake_case vendor name; unknown vendors (newer catalogs)
    /// are kept and ignored, never a parse error.
    vendors: HashMap<String, VendorMeta>,
    models: HashMap<String, Vec<ModelMeta>>,
    #[serde(default)]
    terms: Vec<TermsEntry>,
    #[serde(default)]
    clis: Vec<CliMeta>,
}

/// A verified catalog.
#[derive(Debug, Clone)]
pub struct Catalog {
    doc: Doc,
    source: Source,
}

impl Catalog {
    /// The copy compiled in. It always verifies: a test in CI proves it, so a
    /// failure here is a broken build, not a runtime state (m1-plano §5).
    pub fn embedded() -> Self {
        // The throwaway development key, if any, is trusted here and only here.
        let trusted: Vec<&str> = keys::TRUSTED_KEYS
            .iter()
            .copied()
            .chain(keys::DEV_KEY)
            .collect();
        let mut c =
            verify(EMBEDDED_JSON, EMBEDDED_SIG, 0, &trusted).expect("embedded catalog verifies");
        c.source = Source::Embedded;
        c
    }

    /// Verifies a downloaded catalog: signature (production keys only, never
    /// the development key), trusted comment, size, schema and `seq > floor`,
    /// where `floor = max(highest seq ever applied, embedded seq)`.
    pub fn verify(json: &[u8], minisig: &str, floor: u64) -> Result<Self, CatalogError> {
        verify(json, minisig, floor, keys::TRUSTED_KEYS)
    }

    /// The catalog to use at start: the stored one (bytes and signature kept
    /// in `catalog_state`, verified again on every load) when it verifies, is
    /// newer than the embedded copy and is not below `max_applied_seq` (the
    /// highest `seq` ever applied, persisted apart); else the embedded copy.
    /// The error says why a stored copy was refused (`catalog.status`).
    pub fn load(
        stored: Option<(&[u8], &str)>,
        max_applied_seq: u64,
    ) -> (Self, Option<CatalogError>) {
        load_with(stored, max_applied_seq, keys::TRUSTED_KEYS)
    }

    /// Whether the embedded copy was signed by the throwaway build key
    /// (development builds; a release must ship the offline signature).
    pub fn embedded_is_dev_signed() -> bool {
        keys::DEV_KEY.is_some()
    }

    pub fn source(&self) -> Source {
        self.source
    }

    pub fn seq(&self) -> u64 {
        self.doc.seq
    }

    /// `price_version` of each usage event.
    pub fn version(&self) -> &str {
        &self.doc.version
    }

    pub fn published_at(&self) -> &str {
        &self.doc.published_at
    }

    /// Date of the price table (CUS-02).
    pub fn prices_as_of(&self) -> &str {
        &self.doc.prices_as_of
    }

    pub fn vendor(&self, vendor: Vendor) -> Option<&VendorMeta> {
        self.doc.vendors.get(&vendor_key(vendor))
    }

    pub fn models(&self, vendor: Vendor) -> &[ModelMeta] {
        self.doc
            .models
            .get(&vendor_key(vendor))
            .map_or(&[], Vec::as_slice)
    }

    /// Accepts the bare id or Gemini's `models/<id>`.
    pub fn model_meta(&self, vendor: Vendor, model: &str) -> Option<&ModelMeta> {
        let id = model.strip_prefix("models/").unwrap_or(model);
        self.models(vendor).iter().find(|m| m.id == id)
    }

    /// Ollama and LM Studio: always zero (HUB-02), whatever the catalog says.
    /// Metered: the catalog price or `None` ("sem preço", never invented, CUS-02).
    pub fn price(&self, vendor: Vendor, model: &str) -> Option<Price> {
        if matches!(vendor, Vendor::Ollama | Vendor::Lmstudio) {
            return Some(Price {
                input: 0,
                output: 0,
                cache_read: Some(0),
                cache_write: Some(0),
            });
        }
        self.model_meta(vendor, model)?
            .price
            .as_ref()
            .map(PriceEntry::price)
    }

    /// Terms for API-key use of `vendor` (`anthropic`, `claude_code`...) in
    /// `case` (`desktop_interactive`, `server_routine`...). `None`: not in the
    /// catalog; the caller decides (SRS §8.5).
    pub fn terms(&self, vendor: &str, auth: &str, case: &str) -> Option<TermsState> {
        self.terms_entry(vendor, auth)?.case(case)
    }

    /// The whole terms entry of `vendor` paid by `auth`.
    pub fn terms_entry(&self, vendor: &str, auth: &str) -> Option<&TermsEntry> {
        self.doc
            .terms
            .iter()
            .find(|t| t.vendor == vendor && t.auth == auth)
    }

    /// The agent CLIs of this catalog, in its order.
    pub fn clis(&self) -> &[CliMeta] {
        &self.doc.clis
    }

    pub fn cli(&self, vendor: Vendor) -> Option<&CliMeta> {
        let key = vendor_key(vendor);
        self.doc.clis.iter().find(|c| c.vendor == key)
    }
}

fn load_with(
    stored: Option<(&[u8], &str)>,
    max_applied_seq: u64,
    trusted: &[&str],
) -> (Catalog, Option<CatalogError>) {
    let embedded = Catalog::embedded();
    let Some((json, sig)) = stored else {
        return (embedded, None);
    };
    match verify(json, sig, embedded.seq(), trusted) {
        // A stored copy older than one already applied: rolled back.
        Ok(c) if c.seq() < max_applied_seq => (
            embedded,
            Some(CatalogError::Rollback {
                seq: c.seq(),
                floor: max_applied_seq,
            }),
        ),
        Ok(c) => (c, None),
        // Older than the embedded copy after an app update: normal.
        Err(CatalogError::Rollback { .. }) => (embedded, None),
        Err(e) => (embedded, Some(e)),
    }
}

fn vendor_key(vendor: Vendor) -> String {
    match serde_json::to_value(vendor) {
        Ok(serde_json::Value::String(s)) => s,
        _ => String::new(),
    }
}

fn verify(
    json: &[u8],
    minisig: &str,
    floor: u64,
    trusted: &[&str],
) -> Result<Catalog, CatalogError> {
    if json.len() > MAX_CATALOG_BYTES || minisig.len() > 16 * 1024 {
        return Err(CatalogError::TooLarge);
    }
    let sig = minisign_verify::Signature::decode(minisig).map_err(|_| CatalogError::Signature)?;
    let verified = trusted.iter().any(|k| {
        minisign_verify::PublicKey::from_base64(k)
            .is_ok_and(|pk| pk.verify(json, &sig, false).is_ok())
    });
    if !verified {
        return Err(CatalogError::Signature);
    }
    // Only now is the JSON parsed (req. 18).
    let doc: Doc =
        serde_json::from_slice(json).map_err(|e| CatalogError::Invalid(e.to_string()))?;
    let (seq, published_at) =
        parse_trusted(sig.trusted_comment()).ok_or(CatalogError::TrustedComment)?;
    if seq != doc.seq || published_at != doc.published_at {
        return Err(CatalogError::TrustedComment);
    }
    if doc.schema != 1 {
        return Err(CatalogError::Invalid(format!("schema {}", doc.schema)));
    }
    if doc.seq <= floor {
        return Err(CatalogError::Rollback {
            seq: doc.seq,
            floor,
        });
    }
    validate(&doc)?;
    Ok(Catalog {
        doc,
        source: Source::Downloaded,
    })
}

/// `seq:<n> published_at:<rfc3339>` (other `key:value` words are ignored).
fn parse_trusted(comment: &str) -> Option<(u64, &str)> {
    let mut seq = None;
    let mut published_at = None;
    for word in comment.split_whitespace() {
        match word.split_once(':') {
            Some(("seq", v)) => seq = v.parse().ok(),
            Some(("published_at", v)) => published_at = Some(v),
            _ => {}
        }
    }
    Some((seq?, published_at?))
}

fn validate(doc: &Doc) -> Result<(), CatalogError> {
    let invalid = |why: String| Err(CatalogError::Invalid(why));
    for (vendor, meta) in &doc.vendors {
        let bad = |u: &str| {
            !u.starts_with("https://") || u.chars().any(|c| c.is_whitespace() || c.is_control())
        };
        if meta.console_url.as_deref().is_some_and(bad) {
            return invalid(format!("{vendor} console_url is not https"));
        }
    }
    for (vendor, models) in &doc.models {
        for (i, m) in models.iter().enumerate() {
            if models[..i].iter().any(|o| o.id == m.id) {
                return invalid(format!("{vendor}/{} twice", m.id));
            }
            if let Some(p) = &m.price {
                let all = [Some(p.input), Some(p.output), p.cache_read, p.cache_write];
                if all.into_iter().flatten().any(|v| v > MAX_PRICE) {
                    return invalid(format!("{vendor}/{} price over the cap", m.id));
                }
            }
            if let Some(r) = &m.reasoning {
                let has = |e| r.levels.iter().any(|l| l.effort == e);
                if r.default.is_some_and(|d| !has(d)) {
                    return invalid(format!("{vendor}/{} default level not listed", m.id));
                }
            }
        }
    }
    Ok(())
}

/// Cost of one turn in µUSD (D16): Σ tokens × price over the four disjoint
/// buckets (reasoning is already inside `output`), summed exactly, divided by
/// 1,000,000 once and rounded half up. A missing cache price bills the cache
/// tokens as input. Overflow gives `None` → `cost_unavailable` (req. 18).
pub fn cost_musd(usage: &TokenUsage, price: &Price) -> Option<u64> {
    let terms = [
        (usage.input, price.input),
        (usage.output, price.output),
        (usage.cache_read, price.cache_read.unwrap_or(price.input)),
        (usage.cache_write, price.cache_write.unwrap_or(price.input)),
    ];
    let mut total: u64 = 0;
    for (tokens, unit) in terms {
        total = total.checked_add(u64::from(tokens).checked_mul(u64::from(unit))?)?;
    }
    Some(total.checked_add(500_000)? / 1_000_000)
}

#[cfg(test)]
mod tests;
