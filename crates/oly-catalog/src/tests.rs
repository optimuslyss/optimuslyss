use minisign::{KeyAlgorithm, KeyPair};

use super::*;

struct Signer {
    pair: KeyPair,
    pk: String,
}

fn signer() -> Signer {
    let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let pk = pair.pk.to_base64();
    Signer { pair, pk }
}

impl Signer {
    fn sign(&self, json: &[u8], trusted: &str) -> String {
        minisign::sign(
            Some(&self.pair.pk),
            &self.pair.sk,
            json,
            Some(trusted),
            None,
        )
        .unwrap()
        .into_string()
    }
}

/// The embedded JSON with `seq` replaced and signed with a matching comment.
fn catalog_with_seq(seq: u64) -> Vec<u8> {
    let mut doc: serde_json::Value = serde_json::from_slice(EMBEDDED_JSON).unwrap();
    doc["seq"] = seq.into();
    serde_json::to_vec(&doc).unwrap()
}

fn comment_for(json: &[u8]) -> String {
    let doc: serde_json::Value = serde_json::from_slice(json).unwrap();
    format!(
        "seq:{} published_at:{}",
        doc["seq"],
        doc["published_at"].as_str().unwrap()
    )
}

fn check(s: &Signer, json: &[u8], sig: &str, floor: u64) -> Result<Catalog, CatalogError> {
    verify(json, sig, floor, &[s.pk.as_str()])
}

/// Build check of m1-plano §5: the embedded copy verifies with the keys of
/// this build (CI runs it on every PR).
#[test]
fn embedded_catalog_verifies() {
    let c = Catalog::embedded();
    assert_eq!(c.source(), Source::Embedded);
    assert!(c.seq() >= 1);
    assert_eq!(Catalog::load(None, 0).0.version(), c.version());
}

#[test]
fn valid_catalog_with_a_higher_seq_is_accepted() {
    let s = signer();
    let json = catalog_with_seq(5);
    let c = check(&s, &json, &s.sign(&json, &comment_for(&json)), 4).unwrap();
    assert_eq!((c.seq(), c.source()), (5, Source::Downloaded));
}

#[test]
fn tampered_foreign_old_mismatched_or_huge_catalogs_are_refused() {
    let s = signer();
    let other = signer();
    let json = catalog_with_seq(5);
    let sig = s.sign(&json, &comment_for(&json));

    let mut flipped = json.clone();
    let at = flipped.iter().position(|&b| b == b'5').unwrap();
    flipped[at] = b'6';
    assert_eq!(
        check(&s, &flipped, &sig, 0).err(),
        Some(CatalogError::Signature)
    );

    let foreign = other.sign(&json, &comment_for(&json));
    assert_eq!(
        check(&s, &json, &foreign, 0).err(),
        Some(CatalogError::Signature)
    );

    assert_eq!(
        check(&s, &json, &sig, 5).err(),
        Some(CatalogError::Rollback { seq: 5, floor: 5 })
    );

    let lying = s.sign(&json, "seq:9 published_at:2026-12-16T00:00:00Z");
    assert_eq!(
        check(&s, &json, &lying, 0).err(),
        Some(CatalogError::TrustedComment)
    );
    let silent = s.sign(&json, "timestamp:1 file:catalog.json");
    assert_eq!(
        check(&s, &json, &silent, 0).err(),
        Some(CatalogError::TrustedComment)
    );

    let mut huge = json.clone();
    huge.resize(3 * 1024 * 1024, b' ');
    let huge_sig = s.sign(&huge, &comment_for(&json));
    assert_eq!(
        check(&s, &huge, &huge_sig, 0).err(),
        Some(CatalogError::TooLarge)
    );

    assert_eq!(
        check(&s, &json, "garbage", 0).err(),
        Some(CatalogError::Signature)
    );
}

#[test]
fn bad_stored_catalog_falls_back_to_the_embedded_one() {
    let embedded = Catalog::embedded();
    let json = catalog_with_seq(embedded.seq() + 1);
    // Signed by a key this build does not trust, e.g. an edited `catalog_state`.
    let s = signer();
    let sig = s.sign(&json, &comment_for(&json));
    let (c, err) = Catalog::load(Some((&json, &sig)), 0);
    assert_eq!(c.source(), Source::Embedded);
    assert_eq!(err, Some(CatalogError::Signature));
    assert_eq!(
        ApiError::from(&err.unwrap()).code,
        "catalog_signature_invalid"
    );
}

#[test]
fn negative_or_huge_prices_are_refused() {
    let s = signer();
    for value in [
        serde_json::json!(-1),
        serde_json::json!(u64::from(MAX_PRICE) + 1),
    ] {
        let mut doc: serde_json::Value = serde_json::from_slice(&catalog_with_seq(2)).unwrap();
        doc["models"]["anthropic"][0]["price"]["output"] = value;
        let json = serde_json::to_vec(&doc).unwrap();
        let sig = s.sign(&json, &comment_for(&json));
        assert!(matches!(
            check(&s, &json, &sig, 0),
            Err(CatalogError::Invalid(_))
        ));
    }
}

#[test]
fn unknown_vendors_and_fields_from_newer_catalogs_are_ignored() {
    let s = signer();
    let mut doc: serde_json::Value = serde_json::from_slice(&catalog_with_seq(2)).unwrap();
    doc["vendors"]["claude_code"] = serde_json::json!({"billing": "subscription"});
    doc["cli_releases"] = serde_json::json!([]);
    let json = serde_json::to_vec(&doc).unwrap();
    let sig = s.sign(&json, &comment_for(&json));
    assert!(check(&s, &json, &sig, 0).is_ok());
}

#[test]
fn embedded_models_are_complete() {
    let c = Catalog::embedded();
    for vendor in [Vendor::Anthropic, Vendor::Openai, Vendor::Gemini] {
        assert!(!c.models(vendor).is_empty(), "{vendor:?}");
        assert!(c.vendor(vendor).unwrap().console_url.is_some());
        for m in c.models(vendor) {
            let p = m
                .price
                .as_ref()
                .unwrap_or_else(|| panic!("{} has no price", m.id));
            assert!(p.source.starts_with("https://") && p.as_of == c.prices_as_of());
            assert!(m.context_window.is_some() && m.max_output.is_some());
            for e in m.reasoning_levels() {
                assert!(m.reasoning_wire(e).is_some_and(|w| !w.is_empty()));
            }
        }
    }
}

#[test]
fn price_and_meta_lookups() {
    let c = Catalog::embedded();
    let p = c.price(Vendor::Anthropic, "claude-opus-5-5").unwrap();
    assert_eq!((p.input, p.output), (4_000_000, 20_000_000));
    assert_eq!(c.price(Vendor::Anthropic, "claude-unknown"), None);
    assert_eq!(c.price(Vendor::Openrouter, "any/model"), None);
    let local = c.price(Vendor::Ollama, "llama3.2:3b").unwrap();
    assert_eq!(cost_musd(&usage(1000, 1000, 10, 10), &local), Some(0));
    assert!(
        c.model_meta(Vendor::Gemini, "models/gemini-4-carbon")
            .is_some()
    );

    let opus = c.model_meta(Vendor::Anthropic, "claude-opus-5-5").unwrap();
    assert_eq!(opus.default_reasoning(), Some(ReasoningEffort::Medium));
    assert!(!opus.reasoning_levels().contains(&ReasoningEffort::Off));
    assert_eq!(
        opus.reasoning_wire(ReasoningEffort::Low).unwrap()["output_config"]["effort"],
        "low"
    );
    let luna = c.model_meta(Vendor::Openai, "gpt-6-luna").unwrap();
    assert_eq!(
        luna.reasoning_wire(ReasoningEffort::Off).unwrap()["reasoning_effort"],
        "none"
    );
}

#[test]
fn terms_lookup() {
    let c = Catalog::embedded();
    assert_eq!(
        c.terms("anthropic", "api_key", "desktop_interactive"),
        Some(TermsState::Allowed)
    );
    assert_eq!(c.terms("anthropic", "api_key", "webhook"), None);
    assert_eq!(c.terms("nobody", "api_key", "desktop_interactive"), None);
}

fn usage(input: u32, output: u32, cache_read: u32, cache_write: u32) -> TokenUsage {
    TokenUsage {
        input,
        output,
        cache_read,
        cache_write,
        reasoning: output,
    }
}

#[test]
fn cost_is_summed_exactly_and_rounded_once_half_up() {
    let p = Price {
        input: 3_000_000,
        output: 15_000_000,
        cache_read: Some(300_000),
        cache_write: Some(3_750_000),
    };
    // 1000×3 + 500×15 + 2000×0.3 + 100×3.75 µUSD = 3000 + 7500 + 600 + 375.
    assert_eq!(cost_musd(&usage(1000, 500, 2000, 100), &p), Some(11_475));
    // Reasoning is part of output, never added again (set to `output` above).
    // Half up: 1 token × 0.5 µUSD = 0.5 → 1; 0.4 → 0.
    let half = Price {
        input: 500_000,
        output: 400_000,
        cache_read: None,
        cache_write: None,
    };
    assert_eq!(cost_musd(&usage(1, 0, 0, 0), &half), Some(1));
    assert_eq!(cost_musd(&usage(0, 1, 0, 0), &half), Some(0));
    // Per-bucket rounding would give 0 + 0 = 0; exact sum 0.9 rounds to 1.
    assert_eq!(cost_musd(&usage(1, 1, 0, 0), &half), Some(1));
    // Missing cache prices bill cache tokens as input.
    assert_eq!(cost_musd(&usage(0, 0, 2, 2), &half), Some(2));
}

#[test]
fn cost_overflow_is_none() {
    let max = Price {
        input: u32::MAX,
        output: u32::MAX,
        cache_read: Some(u32::MAX),
        cache_write: Some(u32::MAX),
    };
    let all = usage(u32::MAX, u32::MAX, u32::MAX, u32::MAX);
    assert_eq!(cost_musd(&all, &max), None);
}

#[test]
fn development_key_never_verifies_a_downloaded_catalog() {
    if Catalog::embedded_is_dev_signed() {
        assert_eq!(
            Catalog::verify(EMBEDDED_JSON, EMBEDDED_SIG, 0).err(),
            Some(CatalogError::Signature)
        );
    }
}

#[test]
fn stored_catalog_below_the_highest_applied_seq_is_a_rollback() {
    let s = signer();
    let seq = Catalog::embedded().seq() + 2;
    let json = catalog_with_seq(seq);
    let sig = s.sign(&json, &comment_for(&json));
    let keys = [s.pk.as_str()];
    let (c, err) = load_with(Some((&json, &sig)), seq, &keys);
    assert_eq!((c.seq(), err), (seq, None));
    let (c, err) = load_with(Some((&json, &sig)), seq + 1, &keys);
    assert_eq!(c.source(), Source::Embedded);
    assert_eq!(
        err,
        Some(CatalogError::Rollback {
            seq,
            floor: seq + 1
        })
    );
}

#[test]
fn legacy_signature_is_refused() {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    let s = signer();
    let json = catalog_with_seq(5);
    let sig = s.sign(&json, &comment_for(&json));
    // Same bytes, algorithm id "ED" (pre-hashed) turned into legacy "Ed".
    let mut lines: Vec<String> = sig.lines().map(str::to_owned).collect();
    let mut raw = STANDARD.decode(&lines[1]).unwrap();
    assert_eq!(&raw[..2], b"ED");
    raw[..2].copy_from_slice(b"Ed");
    lines[1] = STANDARD.encode(raw);
    let legacy = lines.join("\n") + "\n";
    assert_eq!(
        check(&s, &json, &legacy, 0).err(),
        Some(CatalogError::Signature)
    );
}

#[test]
fn unknown_levels_and_terms_states_do_not_reject_the_catalog() {
    let s = signer();
    let mut doc: serde_json::Value = serde_json::from_slice(&catalog_with_seq(2)).unwrap();
    let opus = &mut doc["models"]["anthropic"][1];
    opus["reasoning"]["default"] = "xhigh".into();
    opus["reasoning"]["levels"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"effort": "max", "wire": {"output_config": {"effort": "max"}}}));
    doc["terms"][0]["cases"]["server_routine"] = "needs_review".into();
    let json = serde_json::to_vec(&doc).unwrap();
    let c = check(&s, &json, &s.sign(&json, &comment_for(&json)), 0).unwrap();
    let m = c.model_meta(Vendor::Anthropic, "claude-opus-5-5").unwrap();
    assert_eq!(m.default_reasoning(), None);
    assert_eq!(m.reasoning_levels().len(), 3);
    assert_eq!(
        c.terms("anthropic", "api_key", "server_routine"),
        Some(TermsState::Blocked)
    );
}

#[test]
fn console_url_must_be_https() {
    let s = signer();
    for url in [
        "http://evil.example/keys",
        "javascript:alert(1)",
        "https://a b",
    ] {
        let mut doc: serde_json::Value = serde_json::from_slice(&catalog_with_seq(2)).unwrap();
        doc["vendors"]["openai"]["console_url"] = url.into();
        let json = serde_json::to_vec(&doc).unwrap();
        let sig = s.sign(&json, &comment_for(&json));
        assert!(
            matches!(check(&s, &json, &sig, 0), Err(CatalogError::Invalid(_))),
            "{url}"
        );
    }
}

#[test]
fn local_vendors_are_free_even_without_catalog_entry() {
    let s = signer();
    let mut doc: serde_json::Value = serde_json::from_slice(&catalog_with_seq(2)).unwrap();
    doc["vendors"]["ollama"]["billing"] = "metered".into();
    doc["vendors"].as_object_mut().unwrap().remove("lmstudio");
    let json = serde_json::to_vec(&doc).unwrap();
    let c = check(&s, &json, &s.sign(&json, &comment_for(&json)), 0).unwrap();
    for vendor in [Vendor::Ollama, Vendor::Lmstudio] {
        let p = c.price(vendor, "qwen3:8b").unwrap();
        assert_eq!(cost_musd(&usage(10, 10, 10, 10), &p), Some(0));
    }
}

#[test]
fn every_cli_has_subscription_terms_and_a_minimum_version() {
    let c = Catalog::embedded();
    for v in [
        Vendor::ClaudeCode,
        Vendor::Codex,
        Vendor::Opencode,
        Vendor::Antigravity,
    ] {
        let meta = c.cli(v).expect("cli in the catalog");
        assert!(!meta.min_version.is_empty() && meta.install_url.starts_with("https://"));
        let t = c.terms_entry(&meta.vendor, "subscription").expect("terms");
        assert_eq!(t.case("desktop_interactive"), Some(TermsState::Allowed));
        // Rule 3: nobody but the owner, in every catalog.
        assert_eq!(t.case("channel_guest"), Some(TermsState::Blocked));
        assert_eq!(t.case("webhook"), Some(TermsState::Blocked));
        assert!(!t.read_at.is_empty() && t.source.starts_with("https://"));
    }
    // The app never starts the Claude login (HUB-03).
    let claude = c.terms_entry("claude_code", "subscription").unwrap();
    assert_eq!(
        claude.case("app_triggered_login"),
        Some(TermsState::Blocked)
    );
}

#[test]
fn cli_integrity_checks_version_then_hash() {
    let meta: crate::CliMeta = serde_json::from_value(serde_json::json!({
        "vendor": "claude_code", "exe": "claude", "install_url": "https://x",
        "min_version": "2.1.347", "blocked_versions": ["2.1.350"],
        "releases": [{"version": "2.1.357", "platform": "linux-x86_64", "sha256": "AB"}]
    }))
    .unwrap();
    use oly_domain::CliIntegrity::*;
    assert_eq!(
        meta.integrity(Some("2.1.357"), "ab", "linux-x86_64"),
        Verified
    );
    assert_eq!(
        meta.integrity(Some("2.1.357"), "cd", "linux-x86_64"),
        Mismatch
    );
    assert_eq!(
        meta.integrity(Some("2.1.357"), "ab", "windows-x86_64"),
        Unverifiable
    );
    assert_eq!(
        meta.integrity(Some("2.1.360"), "ab", "linux-x86_64"),
        Unverifiable
    );
    assert_eq!(
        meta.integrity(Some("2.1.350"), "ab", "linux-x86_64"),
        BlockedVersion
    );
    assert_eq!(
        meta.integrity(Some("2.1.9"), "ab", "linux-x86_64"),
        BlockedVersion
    );
    assert_eq!(meta.integrity(None, "ab", "linux-x86_64"), BlockedVersion);
}
