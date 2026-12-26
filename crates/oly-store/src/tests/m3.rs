//! M3 repositories (docs/arquitetura/m3-plano.md).

use oly_domain::{Billing, CliAuthState, CliIntegrity, ProviderKind, ProviderStatus, Vendor};
use rusqlite::Connection;

use super::*;
use crate::repo::cli_runtimes::{self, CliRuntime};
use crate::repo::providers::{self, NewProvider};

fn db() -> (TempDir, Connection) {
    let dir = TempDir::new();
    fs::create_dir_all(dir.path()).unwrap();
    let mut c = open(&dir.path().join(DB_FILE)).unwrap();
    migrate::migrate(&mut c).unwrap();
    (dir, c)
}

fn cli_provider(id: &str, vendor: Vendor) -> NewProvider {
    NewProvider {
        id: id.into(),
        kind: ProviderKind::Cli,
        vendor,
        billing: Billing::Subscription,
        label: "Claude Code".into(),
        base_url: None,
        secret_id: None,
        status: ProviderStatus::Connected,
        status_detail: None,
        config: serde_json::json!({}),
    }
}

#[test]
fn a_cli_runtime_is_replaced_in_place_and_goes_with_its_provider() {
    let (_d, c) = db();
    providers::insert(&c, &cli_provider("p1", Vendor::ClaudeCode)).unwrap();
    let mut rt = CliRuntime {
        provider_id: "p1".into(),
        exe_path: "/h/.local/share/claude/versions/2.1.357".into(),
        version: Some("2.1.357".into()),
        sha256: Some("ab".into()),
        integrity: CliIntegrity::Unverifiable,
        auth_state: CliAuthState::Unknown,
        terms_read_at: Some("2026-12-03".into()),
        checked_at: String::new(),
    };
    cli_runtimes::put(&c, &rt).unwrap();
    rt.auth_state = CliAuthState::LoggedIn;
    cli_runtimes::put(&c, &rt).unwrap();
    let got = cli_runtimes::get(&c, "p1").unwrap().unwrap();
    assert_eq!(got.auth_state, CliAuthState::LoggedIn);
    assert!(!got.checked_at.is_empty());
    assert_eq!(cli_runtimes::list(&c).unwrap().len(), 1);
    providers::delete(&c, "p1").unwrap();
    assert!(cli_runtimes::get(&c, "p1").unwrap().is_none());
}

/// SRS §8.3 rule 4: one account per CLI per instance.
#[test]
fn a_second_subscription_of_the_same_cli_is_refused() {
    let (_d, c) = db();
    providers::insert(&c, &cli_provider("p1", Vendor::ClaudeCode)).unwrap();
    assert!(providers::insert(&c, &cli_provider("p2", Vendor::ClaudeCode)).is_err());
    providers::insert(&c, &cli_provider("p3", Vendor::Codex)).unwrap();
}
