//! Agent CLIs: detection, terms, connection and login check (HUB-03, m3-plano §4).
//!
//! The core never opens a CLI's credentials: it hashes the executable, asks the
//! CLI for its version and its login through `oly_agents::cli::detect` (inside
//! the sandbox), and keeps one boolean of the answer.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use oly_agents::cli::detect;
use oly_catalog::{CliMeta, TermsEntry, TermsState};
use oly_domain::policy::{IsolationLevel, IsolationStatus};
use oly_domain::{
    ApiError, Billing, CliAuthState, CliIntegrity, ProviderKind, ProviderStatus, Vendor,
};
use oly_sandbox::Gap;
use oly_store::repo::cli_runtimes::{self, CliRuntime};
use oly_store::repo::providers::{self, NewProvider};

use oly_agents::cli::rpc::{Incoming, Rpc};
use oly_agents::cli::run::CliProcess;

use crate::connector::vendor_label;
use crate::util::new_id;
use crate::{Core, ProviderView, store_err};

/// What the machine has of one CLI of the catalog.
#[derive(Debug, Clone)]
pub struct CliView {
    pub vendor: Vendor,
    pub meta: CliMeta,
    pub terms: Option<TermsEntry>,
    /// `None`: not installed (the interface shows `meta.install_url`).
    pub found: Option<Found>,
    /// The connected provider of this CLI, if any.
    pub provider: Option<ProviderView>,
    pub runtime: Option<CliRuntime>,
    /// What this machine gives the CLI's process, capped at `partial` by its gaps.
    pub isolation: IsolationStatus,
    /// Known holes of this CLI's sandbox (S-03), as stable codes.
    pub gaps: Vec<String>,
}

/// A device-code login the owner finishes in the browser.
#[derive(Debug, Clone)]
pub struct CliLogin {
    pub verification_url: String,
    pub user_code: String,
}

#[derive(Debug, Clone)]
pub struct Found {
    pub exe: PathBuf,
    pub version: Option<String>,
    pub sha256: String,
    pub integrity: CliIntegrity,
}

fn vendor_of(meta: &CliMeta) -> Option<Vendor> {
    serde_json::from_value(serde_json::Value::String(meta.vendor.clone())).ok()
}

fn gap_code(g: &Gap) -> &'static str {
    match g {
        Gap::WritableConfigRoot => "writable_config_root",
        Gap::SharedTerminals => "shared_terminals",
        Gap::NoNetworkFilter => "no_network_filter",
        Gap::ProcVisible => "proc_visible",
        _ => "unknown",
    }
}

/// The machine's isolation for `vendor`'s process, capped by the CLI's gaps.
fn cli_isolation(vendor: Vendor) -> (IsolationStatus, Vec<String>) {
    let mut iso = oly_sandbox::isolation_status();
    let gaps: Vec<String> = detect::profile(vendor)
        .map(|p| p.gaps.iter().map(|g| gap_code(g).to_owned()).collect())
        .unwrap_or_default();
    if !gaps.is_empty() && iso.level == IsolationLevel::Full {
        iso.level = IsolationLevel::Partial;
    }
    (iso, gaps)
}

fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Status and detail of a CLI provider from what was found.
fn status_of(
    integrity: CliIntegrity,
    auth: CliAuthState,
    third_party_login: bool,
) -> (ProviderStatus, Option<String>) {
    match (integrity, auth) {
        (CliIntegrity::Mismatch, _) => (ProviderStatus::Blocked, Some("cli_modified".into())),
        (CliIntegrity::BlockedVersion, _) => (ProviderStatus::Blocked, Some("cli_blocked".into())),
        _ if third_party_login => (
            ProviderStatus::Blocked,
            Some("cli_third_party_login".into()),
        ),
        (_, CliAuthState::LoggedIn) => (ProviderStatus::Connected, None),
        (_, CliAuthState::LoggedOut) => (ProviderStatus::Error, Some("cli_logged_out".into())),
        (_, CliAuthState::Unknown) => (ProviderStatus::Detected, None),
    }
}

impl Core {
    /// Finds `meta.exe`, hashes it and asks its version (sandboxed, no network).
    async fn find_cli(&self, vendor: Vendor, meta: &CliMeta) -> Option<Found> {
        let home = home()?;
        let path = std::env::var_os("PATH");
        let exe_name = meta.exe.clone();
        let (h, p) = (home.clone(), path.clone());
        let (exe, sha256) = tokio::task::spawn_blocking(move || {
            let exe = detect::find(&exe_name, p.as_deref(), &h)?;
            let sha = detect::sha256_file(&exe).ok()?;
            Some((exe, sha))
        })
        .await
        .ok()??;
        let profile = detect::profile(vendor)?;
        let policy = detect::probe_policy(&exe, path.as_deref(), &home, &profile, false);
        let version = match detect::probe(
            &exe,
            &["--version"],
            &std::env::temp_dir(),
            &policy,
            detect::VERSION_TIMEOUT,
        )
        .await
        {
            Ok(r) => detect::parse_version(&r.stdout),
            Err(e) => {
                tracing::warn!(vendor = %meta.vendor, error = %e, "cli version probe failed");
                None
            }
        };
        let integrity = meta.integrity(version.as_deref(), &sha256, &platform());
        Some(Found {
            exe,
            version,
            sha256,
            integrity,
        })
    }

    /// Asks the CLI whether it is logged in, through the CLI (§8.2). Returns
    /// the state and whether a third-party login of another vendor is present.
    async fn cli_login(
        &self,
        vendor: Vendor,
        exe: &Path,
        provider_id: &str,
    ) -> (CliAuthState, bool) {
        if vendor == Vendor::Codex {
            return (self.codex_logged_in(exe, provider_id).await, false);
        }
        let (Some(home), Some(profile)) = (home(), detect::profile(vendor)) else {
            return (CliAuthState::Unknown, false);
        };
        let path = std::env::var_os("PATH");
        let args: &[&str] = match vendor {
            Vendor::ClaudeCode => &["auth", "status", "--json"],
            Vendor::Opencode => detect::OPENCODE_LOGIN,
            Vendor::Antigravity => &["usage", "--json"],
            _ => return (CliAuthState::Unknown, false),
        };
        let mut policy = detect::probe_policy(exe, path.as_deref(), &home, &profile, true);
        let state = self.data_dir.join("cli").join("tmp").join(new_id("login"));
        if crate::agents::private_dir(&state).is_err() {
            return (CliAuthState::Unknown, false);
        }
        let _state = crate::cli_turn::RemoveDir(state.clone());
        policy.read_write.push(state.clone());
        if vendor == Vendor::Opencode {
            policy.envs.push((
                detect::STATE_ENV.into(),
                state.to_string_lossy().into_owned(),
            ));
        }
        let r = match detect::probe(
            exe,
            args,
            &std::env::temp_dir(),
            &policy,
            detect::LOGIN_TIMEOUT,
        )
        .await
        {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(vendor = ?vendor, error = %e, "cli login probe failed");
                return (CliAuthState::Unknown, false);
            }
        };
        let logged = match vendor {
            Vendor::ClaudeCode => detect::claude_logged_in(&r),
            Vendor::Opencode => detect::opencode_logged_in(&r),
            _ => detect::agy_logged_in(&r),
        };
        let third_party = vendor == Vendor::Opencode && detect::opencode_has_anthropic_oauth(&r);
        let state = match logged {
            Some(true) => CliAuthState::LoggedIn,
            Some(false) => CliAuthState::LoggedOut,
            None => CliAuthState::Unknown,
        };
        (state, third_party)
    }

    async fn cli_provider(&self, vendor: Vendor) -> Result<Option<ProviderView>, ApiError> {
        Ok(self
            .provider_list()
            .await?
            .into_iter()
            .find(|p| p.row.kind == ProviderKind::Cli && p.row.vendor == vendor))
    }

    /// A `codex app-server` on the app's CODEX_HOME, initialized, for a login
    /// check or a login (no thread, no bridge).
    async fn codex_rpc(&self, exe: &Path, provider_id: &str) -> Result<Rpc, ApiError> {
        let home = home().ok_or_else(|| ApiError::new("internal"))?;
        let profile = detect::profile(Vendor::Codex).ok_or_else(|| ApiError::new("internal"))?;
        let path = std::env::var_os("PATH");
        let mut policy = detect::probe_policy(exe, path.as_deref(), &home, &profile, true);
        let codex_home = self.codex_home(provider_id)?;
        policy.read_write.push(codex_home.clone());
        // SQLite needs a temp folder it can write (its migrations fail without one).
        let tmp = codex_home.join("tmp");
        crate::agents::private_dir(&tmp).map_err(|_| ApiError::new("internal"))?;
        policy.envs = vec![
            (
                "CODEX_HOME".to_owned(),
                codex_home.to_string_lossy().into_owned(),
            ),
            ("TMPDIR".to_owned(), tmp.to_string_lossy().into_owned()),
        ];
        let proc = CliProcess {
            exe: exe.to_owned(),
            args: vec!["app-server".into()],
            cwd: codex_home,
            policy,
            stdin_lines: vec![],
        };
        let mut rpc = Rpc::spawn(&proc).map_err(|e| {
            tracing::warn!(error = %e, "codex app-server failed to start");
            ApiError::new("cli_failed")
        })?;
        let hello = serde_json::json!({"clientInfo": {"name": "optimuslyss", "version": env!("CARGO_PKG_VERSION")}});
        match rpc
            .call("initialize", hello, detect::LOGIN_TIMEOUT, |_| {})
            .await
        {
            Ok(Ok(_)) => {}
            _ => return Err(ApiError::new("cli_failed")),
        }
        rpc.notify("initialized", serde_json::json!({}))
            .await
            .map_err(|_| ApiError::new("cli_failed"))?;
        Ok(rpc)
    }

    /// `account/read`: only whether there is an account (§8.2; e-mail and plan dropped).
    async fn codex_logged_in(&self, exe: &Path, provider_id: &str) -> CliAuthState {
        let Ok(mut rpc) = self.codex_rpc(exe, provider_id).await else {
            return CliAuthState::Unknown;
        };
        let r = rpc
            .call(
                "account/read",
                serde_json::json!({}),
                detect::LOGIN_TIMEOUT,
                |_| {},
            )
            .await;
        rpc.close().await;
        match r {
            Ok(Ok(v)) if oly_agents::cli::codex::is_logged_in(&v) => CliAuthState::LoggedIn,
            Ok(Ok(_)) => CliAuthState::LoggedOut,
            _ => CliAuthState::Unknown,
        }
    }

    /// `provider.cli_login_start`: Codex only (HUB-03; the app never starts the
    /// Claude login). Device code through the app-server, on the app's
    /// CODEX_HOME; the process waits for `account/login/completed` (at most 15
    /// minutes) in the background, then the login is checked again.
    pub async fn provider_cli_login_start(
        self: &Arc<Self>,
        provider_id: &str,
    ) -> Result<CliLogin, ApiError> {
        let p = self.provider_view(provider_id).await?;
        if p.row.vendor != Vendor::Codex {
            return Err(ApiError::new("cli_login_not_allowed"));
        }
        let rt = p.cli.ok_or_else(|| ApiError::new("cli_not_found"))?;
        let exe = PathBuf::from(&rt.exe_path);
        let mut rpc = self.codex_rpc(&exe, provider_id).await?;
        let params = serde_json::json!({"type": "chatgptDeviceCode"});
        let r = rpc
            .call("account/login/start", params, detect::LOGIN_TIMEOUT, |_| {})
            .await;
        let v = match r {
            Ok(Ok(v)) => v,
            _ => {
                rpc.close().await;
                return Err(ApiError::new("cli_failed"));
            }
        };
        let (Some(url), Some(code)) = (
            v["verificationUrl"].as_str().map(str::to_owned),
            v["userCode"].as_str().map(str::to_owned),
        ) else {
            rpc.close().await;
            return Err(ApiError::new("cli_failed"));
        };
        let core = self.clone();
        let pid = provider_id.to_owned();
        let task = tokio::spawn(async move {
            let deadline = std::time::Duration::from_secs(15 * 60);
            let _ = tokio::time::timeout(deadline, async {
                while let Ok(m) = rpc.next(deadline).await {
                    if let Incoming::Notification { line } = m
                        && line.contains("\"account/login/completed\"")
                    {
                        break;
                    }
                }
            })
            .await;
            rpc.close().await;
            let _ = core.provider_cli_verify(&pid).await;
        });
        if let Some(old) = self
            .logins
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(provider_id.to_owned(), task)
        {
            old.abort();
        }
        Ok(CliLogin {
            verification_url: url,
            user_code: code,
        })
    }

    /// `provider.detect_clis`: every CLI of the catalog, found or not, with its
    /// terms. A connected CLI gets its row refreshed (path, version, hash);
    /// a hash or version now blocked blocks the provider at once.
    pub async fn provider_detect_clis(&self) -> Result<Vec<CliView>, ApiError> {
        let mut out = Vec::new();
        for meta in self.catalog.clis() {
            let Some(vendor) = vendor_of(meta) else {
                continue; // a CLI this build does not know
            };
            let found = self.find_cli(vendor, meta).await;
            let mut provider = self.cli_provider(vendor).await?;
            let mut runtime = None;
            if let Some(p) = &provider {
                let pid = p.row.id.clone();
                let old = self
                    .store
                    .read(move |c| cli_runtimes::get(c, &pid))
                    .await
                    .map_err(store_err)?;
                if let (Some(f), Some(old)) = (&found, old.clone()) {
                    let rt = CliRuntime {
                        exe_path: f.exe.to_string_lossy().into_owned(),
                        version: f.version.clone(),
                        sha256: Some(f.sha256.clone()),
                        integrity: f.integrity,
                        ..old
                    };
                    let r = rt.clone();
                    self.store
                        .write(move |tx| cli_runtimes::put(tx, &r))
                        .await
                        .map_err(store_err)?;
                    if matches!(
                        f.integrity,
                        CliIntegrity::Mismatch | CliIntegrity::BlockedVersion
                    ) {
                        let (s, d) = status_of(f.integrity, rt.auth_state, false);
                        self.set_status(&p.row.id, s, d).await?;
                        provider = self.cli_provider(vendor).await?;
                    }
                    runtime = Some(rt);
                } else {
                    runtime = old;
                }
            }
            let (isolation, gaps) = cli_isolation(vendor);
            out.push(CliView {
                isolation,
                gaps,
                vendor,
                meta: meta.clone(),
                terms: self
                    .catalog
                    .terms_entry(&meta.vendor, "subscription")
                    .cloned(),
                found,
                provider,
                runtime,
            });
        }
        Ok(out)
    }

    /// `provider.cli_connect`: the owner saw the terms dated `terms_read_at`
    /// (HUB-03) and connects the installed CLI. One account per CLI (§8.3,
    /// rule 4): connecting again re-checks the same provider.
    pub async fn provider_cli_connect(
        &self,
        vendor: Vendor,
        terms_read_at: String,
    ) -> Result<ProviderView, ApiError> {
        let meta = self
            .catalog
            .cli(vendor)
            .cloned()
            .ok_or_else(|| ApiError::new("invalid_params").with_param("field", "vendor"))?;
        let terms = self
            .catalog
            .terms_entry(&meta.vendor, "subscription")
            .ok_or_else(|| ApiError::new("terms_blocked"))?;
        if terms.read_at != terms_read_at {
            return Err(ApiError::new("terms_changed"));
        }
        if terms.case("desktop_interactive") != Some(TermsState::Allowed)
            && terms.case("desktop_interactive") != Some(TermsState::Uncertain)
        {
            return Err(ApiError::new("terms_blocked"));
        }
        let found = self
            .find_cli(vendor, &meta)
            .await
            .ok_or_else(|| ApiError::new("cli_not_found"))?;
        match found.integrity {
            CliIntegrity::Mismatch => return Err(ApiError::new("cli_modified")),
            CliIntegrity::BlockedVersion => return Err(ApiError::new("cli_blocked")),
            _ => {}
        }
        let id = match self.cli_provider(vendor).await? {
            Some(p) => p.row.id,
            None => {
                let id = new_id("prv");
                let row = NewProvider {
                    id: id.clone(),
                    kind: ProviderKind::Cli,
                    vendor,
                    billing: Billing::Subscription,
                    label: vendor_label(vendor).to_owned(),
                    base_url: None,
                    secret_id: None,
                    status: ProviderStatus::Detected,
                    status_detail: None,
                    config: serde_json::json!({}),
                };
                let log = self.audit_log()?;
                let resource = vendor_label(vendor).to_owned();
                let read_at = terms_read_at.clone();
                self.store
                    .write(move |tx| {
                        providers::insert(tx, &row)?;
                        let detail = serde_json::json!({ "terms_read_at": read_at });
                        let a = crate::audit::owner(
                            None,
                            "provider.cli_connect",
                            // Connecting a subscription widens what the app can start.
                            "permissions",
                            &resource,
                            Some(detail),
                        );
                        log.append(tx, &a)?;
                        Ok(())
                    })
                    .await
                    .map_err(store_err)?;
                id
            }
        };
        let rt = CliRuntime {
            provider_id: id.clone(),
            exe_path: found.exe.to_string_lossy().into_owned(),
            version: found.version.clone(),
            sha256: Some(found.sha256.clone()),
            integrity: found.integrity,
            auth_state: CliAuthState::Unknown,
            terms_read_at: Some(terms_read_at),
            checked_at: String::new(),
        };
        self.store
            .write(move |tx| cli_runtimes::put(tx, &rt))
            .await
            .map_err(store_err)?;
        self.provider_cli_verify(&id).await
    }

    /// `provider.cli_verify` ("já entrei, verificar"): finds the CLI again and
    /// asks it about its login; updates the provider's status.
    pub async fn provider_cli_verify(&self, provider_id: &str) -> Result<ProviderView, ApiError> {
        let p = self
            .provider_list()
            .await?
            .into_iter()
            .find(|p| p.row.id == provider_id && p.row.kind == ProviderKind::Cli)
            .ok_or_else(|| ApiError::new("not_found"))?;
        let vendor = p.row.vendor;
        let meta = self
            .catalog
            .cli(vendor)
            .cloned()
            .ok_or_else(|| ApiError::new("cli_not_found"))?;
        let pid = provider_id.to_owned();
        let old = self
            .store
            .read(move |c| cli_runtimes::get(c, &pid))
            .await
            .map_err(store_err)?;
        let Some(found) = self.find_cli(vendor, &meta).await else {
            self.set_status(
                provider_id,
                ProviderStatus::Error,
                Some("cli_not_found".into()),
            )
            .await?;
            return self.provider_view(provider_id).await;
        };
        let (auth, third_party) = if matches!(
            found.integrity,
            CliIntegrity::Mismatch | CliIntegrity::BlockedVersion
        ) {
            (CliAuthState::Unknown, false) // never run a blocked binary
        } else {
            self.cli_login(vendor, &found.exe, provider_id).await
        };
        let rt = CliRuntime {
            provider_id: provider_id.to_owned(),
            exe_path: found.exe.to_string_lossy().into_owned(),
            version: found.version.clone(),
            sha256: Some(found.sha256.clone()),
            integrity: found.integrity,
            auth_state: auth,
            terms_read_at: old.and_then(|o| o.terms_read_at),
            checked_at: String::new(),
        };
        self.store
            .write(move |tx| cli_runtimes::put(tx, &rt))
            .await
            .map_err(store_err)?;
        let (status, detail) = status_of(found.integrity, auth, third_party);
        self.set_status(provider_id, status, detail).await?;
        self.provider_view(provider_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_follows_integrity_then_login() {
        use CliAuthState::*;
        use CliIntegrity::*;
        assert_eq!(
            status_of(Mismatch, LoggedIn, false).1.as_deref(),
            Some("cli_modified")
        );
        assert_eq!(
            status_of(BlockedVersion, LoggedIn, false).1.as_deref(),
            Some("cli_blocked")
        );
        assert_eq!(
            status_of(Unverifiable, LoggedIn, true),
            (
                ProviderStatus::Blocked,
                Some("cli_third_party_login".into())
            )
        );
        assert_eq!(
            status_of(Unverifiable, LoggedIn, false),
            (ProviderStatus::Connected, None)
        );
        assert_eq!(
            status_of(Verified, LoggedOut, false).1.as_deref(),
            Some("cli_logged_out")
        );
        assert_eq!(
            status_of(Verified, Unknown, false).0,
            ProviderStatus::Detected
        );
    }

    #[tokio::test]
    async fn connecting_needs_the_terms_the_owner_saw() {
        let t = crate::fake::TestCore::start().await;
        let e = t
            .core
            .provider_cli_connect(Vendor::ClaudeCode, "1999-01-01".into())
            .await
            .unwrap_err();
        assert_eq!(e.code, "terms_changed");
        let e = t
            .core
            .provider_cli_connect(Vendor::Anthropic, "2026-12-03".into())
            .await
            .unwrap_err();
        assert_eq!(e.code, "invalid_params");
        assert!(t.core.provider_list().await.unwrap().is_empty());
    }

    /// Manual, against the CLIs installed here:
    /// `cargo test -p oly-core --lib real_cli_connect -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "runs the CLIs installed on this machine"]
    async fn real_cli_connect() {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        let t = crate::fake::TestCore::start().await;
        for c in t.core.provider_detect_clis().await.unwrap() {
            println!(
                "{:?}: found {:?}, integrity {:?}, isolation {:?}, gaps {:?}",
                c.vendor,
                c.found.as_ref().and_then(|f| f.version.clone()),
                c.found.as_ref().map(|f| f.integrity),
                c.isolation.level,
                c.gaps
            );
            if c.found.is_none() {
                continue;
            }
            let read_at = c.terms.as_ref().unwrap().read_at.clone();
            match t.core.provider_cli_connect(c.vendor, read_at).await {
                Ok(p) => println!(
                    "  connected: {:?} {:?}, auth {:?}",
                    p.row.status,
                    p.row.status_detail,
                    p.cli.map(|c| c.auth_state)
                ),
                Err(e) => println!("  refused: {e:?}"),
            }
        }
    }
}
