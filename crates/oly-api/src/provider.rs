//! Provider hub and models (HUB-01, HUB-02, HUB-05).

use oly_domain::policy::IsolationStatus;
use oly_domain::{
    Billing, CliAuthState, CliIntegrity, Price, ProviderKind, ProviderStatus, ReasoningEffort,
    Vendor,
};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ApiError, CallContext, Empty};

/// A configured provider. Never carries the key, only its last 4 characters.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Provider {
    pub id: String,
    pub kind: ProviderKind,
    pub vendor: Vendor,
    pub billing: Billing,
    pub label: String,
    pub base_url: Option<String>,
    /// Last 4 characters of the key, for display (SRS §5 `secrets.fingerprint`).
    pub key_hint: Option<String>,
    pub status: ProviderStatus,
    /// Plain-language reason when `status` is `error` or `blocked`; already redacted.
    pub status_detail: Option<String>,
    /// What was last found of the CLI (`kind = cli` only, M3).
    pub cli: Option<CliRuntimeInfo>,
}

/// An agent CLI as last checked (HUB-03). Never carries what the CLI said
/// about the account (e-mail, organisation, plan): only the login boolean.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CliRuntimeInfo {
    pub exe_path: String,
    pub version: Option<String>,
    pub integrity: CliIntegrity,
    pub auth_state: CliAuthState,
    /// Terms date the owner saw when connecting.
    pub terms_read_at: Option<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProviderList {
    pub providers: Vec<Provider>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProviderRef {
    pub provider_id: String,
}

/// `provider.add_api_key` params. The key crosses the webview once, here, and is
/// never sent back.
#[derive(Clone, Serialize, Deserialize, Type)]
pub struct AddApiKeyParams {
    /// Paste the key again for this provider (`key_lost`, rotation): it keeps its
    /// id and origin (`vendor` must match; `base_url` and `label` are ignored),
    /// because a key only opens for the origin it was saved with (decision D-2).
    pub provider_id: Option<String>,
    /// `anthropic`, `openai`, `gemini`, `openrouter` or `openai_compat`.
    pub vendor: Vendor,
    pub label: String,
    /// Required for `openai_compat`; overrides the default for the others.
    pub base_url: Option<String>,
    pub key: String,
}

impl std::fmt::Debug for AddApiKeyParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AddApiKeyParams")
            .field("provider_id", &self.provider_id)
            .field("vendor", &self.vendor)
            .field("label", &self.label)
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct DetectLocalParams {
    /// `None`: probe Ollama on `127.0.0.1:11434` and LM Studio on `127.0.0.1:1234`.
    pub endpoint: Option<LocalEndpoint>,
}

/// A local server the owner typed in (HUB-02, "host e porta manualmente").
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct LocalEndpoint {
    /// `ollama` or `lmstudio`.
    pub vendor: Vendor,
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Model {
    pub id: String,
    pub label: String,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
    /// `None`: not in the catalog, so cost shows "sem preço" (never invented).
    /// Local providers always get a zero price.
    pub price: Option<Price>,
    /// Levels the catalog declares for the model; empty hides the control (HUB-05).
    pub reasoning_levels: Vec<ReasoningEffort>,
    pub default_reasoning: Option<ReasoningEffort>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ModelList {
    pub models: Vec<Model>,
    /// Date of the catalog price table (CUS-02: always visible next to a cost).
    pub prices_as_of: Option<String>,
}

fn provider(v: oly_core::ProviderView) -> Provider {
    let p = v.row;
    Provider {
        id: p.id,
        kind: p.kind,
        vendor: p.vendor,
        billing: p.billing,
        label: p.label,
        base_url: p.base_url,
        key_hint: v.key_hint,
        status: p.status,
        status_detail: p.status_detail,
        cli: v.cli.map(|c| CliRuntimeInfo {
            exe_path: c.exe_path,
            version: c.version,
            integrity: c.integrity,
            auth_state: c.auth_state,
            terms_read_at: c.terms_read_at,
            checked_at: c.checked_at,
        }),
    }
}

/// `provider.list`.
pub async fn provider_list(ctx: &CallContext, _params: Empty) -> Result<ProviderList, ApiError> {
    let providers = ctx.core.provider_list().await?;
    Ok(ProviderList {
        providers: providers.into_iter().map(provider).collect(),
    })
}

/// `provider.add_api_key`: tests the key with a free call (model list); saves
/// only if it works (HUB-01). A bad key gets `invalid_api_key` and saves nothing.
pub async fn provider_add_api_key(
    ctx: &CallContext,
    params: AddApiKeyParams,
) -> Result<Provider, ApiError> {
    let AddApiKeyParams {
        provider_id,
        vendor,
        label,
        base_url,
        key,
    } = params;
    ctx.core
        .provider_add_api_key(provider_id, vendor, label, base_url, key)
        .await
        .map(provider)
}

/// `provider.detect_local`: probes loopback (or the given endpoint) and upserts
/// what answers; returns the local providers found (HUB-02).
pub async fn provider_detect_local(
    ctx: &CallContext,
    params: DetectLocalParams,
) -> Result<ProviderList, ApiError> {
    let endpoint = params.endpoint.map(|e| (e.vendor, e.host, e.port));
    let providers = ctx.core.provider_detect_local(endpoint).await?;
    Ok(ProviderList {
        providers: providers.into_iter().map(provider).collect(),
    })
}

/// `provider.test`: runs the same free call again and updates the status.
pub async fn provider_test(ctx: &CallContext, params: ProviderRef) -> Result<Provider, ApiError> {
    ctx.core
        .provider_test(&params.provider_id)
        .await
        .map(provider)
}

/// `provider.remove` ★: native confirmation, then deletes the provider and its
/// secret. Usage history stays.
pub async fn provider_remove(ctx: &CallContext, params: ProviderRef) -> Result<Empty, ApiError> {
    ctx.core.provider_remove(&params.provider_id).await?;
    Ok(Empty {})
}

/// `model.list`: the endpoint's live list joined with the catalog.
pub async fn model_list(ctx: &CallContext, params: ProviderRef) -> Result<ModelList, ApiError> {
    let (vendor, remote) = ctx.core.models(&params.provider_id).await?;
    let catalog = ctx.core.catalog();
    let models = remote
        .into_iter()
        .map(|r| {
            let meta = catalog.model_meta(vendor, &r.id);
            Model {
                label: meta
                    .map(|m| m.label.clone())
                    .or(r.label)
                    .unwrap_or_else(|| r.id.clone()),
                context_window: meta.and_then(|m| m.context_window).or(r.context_window),
                max_output_tokens: meta.and_then(|m| m.max_output),
                price: catalog.price(vendor, &r.id),
                reasoning_levels: meta.map(|m| m.reasoning_levels()).unwrap_or_default(),
                default_reasoning: meta.and_then(|m| m.default_reasoning()),
                id: r.id,
            }
        })
        .collect();
    Ok(ModelList {
        models,
        prices_as_of: Some(catalog.prices_as_of().to_owned()),
    })
}

/// One agent CLI of the catalog and what this machine has of it (HUB-03).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CliDetection {
    pub vendor: Vendor,
    pub label: String,
    /// Executable name looked up (`claude`, `codex`, `opencode`, `agy`).
    pub exe: String,
    /// The vendor's installer page: the app never installs a CLI.
    pub install_url: String,
    pub min_version: String,
    /// `None`: not installed.
    pub found: Option<CliFound>,
    /// The vendor's terms for using the subscription; `None` = not reviewed (blocked).
    pub terms: Option<CliTerms>,
    /// The connected provider of this CLI.
    pub provider: Option<Provider>,
    /// What this machine gives the CLI's process, capped at `partial` by its gaps.
    pub isolation: IsolationStatus,
    /// Known holes of this CLI's sandbox: `writable_config_root`,
    /// `shared_terminals`, `no_network_filter`, `proc_visible`.
    pub gaps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CliFound {
    /// Canonical path, as hashed.
    pub exe_path: String,
    pub version: Option<String>,
    pub integrity: CliIntegrity,
}

/// The terms entry shown before connecting (HUB-03, SRS §8.4).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CliTerms {
    /// When the terms were read; `provider.cli_connect` must send it back.
    pub read_at: String,
    pub source: String,
    /// Interface string with the one-sentence summary.
    pub summary_key: String,
    pub cases: Vec<TermsCase>,
    pub server_requires_ack: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TermsCase {
    /// `desktop_interactive`, `server_routine`, `channel_owner`, `channel_guest`,
    /// `webhook`, `app_triggered_login`, `acp_or_sdk`.
    pub case: String,
    pub state: TermsLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TermsLevel {
    Allowed,
    Uncertain,
    Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CliDetectionList {
    pub clis: Vec<CliDetection>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CliConnectParams {
    pub vendor: Vendor,
    /// `terms.read_at` of the terms the owner saw; another one is `terms_changed`.
    pub terms_read_at: String,
}

/// `provider.detect_clis`: looks for each CLI of the catalog (never installs),
/// hashes it and reads its version inside the sandbox.
pub async fn provider_detect_clis(
    ctx: &CallContext,
    _params: Empty,
) -> Result<CliDetectionList, ApiError> {
    let found = ctx.core.provider_detect_clis().await?;
    Ok(CliDetectionList {
        clis: found
            .into_iter()
            .map(|c| CliDetection {
                label: oly_core::connector::vendor_label(c.vendor).to_owned(),
                vendor: c.vendor,
                exe: c.meta.exe,
                install_url: c.meta.install_url,
                min_version: c.meta.min_version,
                found: c.found.map(|f| CliFound {
                    exe_path: f.exe.to_string_lossy().into_owned(),
                    version: f.version,
                    integrity: f.integrity,
                }),
                terms: c.terms.map(|t| CliTerms {
                    cases: t
                        .cases()
                        .into_iter()
                        .map(|(case, state)| TermsCase {
                            case: case.to_owned(),
                            state: match state {
                                oly_core::oly_catalog::TermsState::Allowed => TermsLevel::Allowed,
                                oly_core::oly_catalog::TermsState::Uncertain => {
                                    TermsLevel::Uncertain
                                }
                                _ => TermsLevel::Blocked,
                            },
                        })
                        .collect(),
                    read_at: t.read_at,
                    source: t.source,
                    summary_key: t.summary_key,
                    server_requires_ack: t.server_requires_ack,
                }),
                provider: c.provider.map(provider),
                isolation: c.isolation,
                gaps: c.gaps,
            })
            .collect(),
    })
}

/// `provider.cli_connect`: after the owner saw the terms (HUB-03), connects
/// the installed CLI and checks its login through the CLI.
pub async fn provider_cli_connect(
    ctx: &CallContext,
    params: CliConnectParams,
) -> Result<Provider, ApiError> {
    ctx.core
        .provider_cli_connect(params.vendor, params.terms_read_at)
        .await
        .map(provider)
}

/// `provider.cli_verify` ("já entrei, verificar"): asks the CLI about its login again.
pub async fn provider_cli_verify(
    ctx: &CallContext,
    params: ProviderRef,
) -> Result<Provider, ApiError> {
    ctx.core
        .provider_cli_verify(&params.provider_id)
        .await
        .map(provider)
}

/// A device-code login the owner finishes in the browser (Codex only).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CliLoginStarted {
    /// Opened through `app.open_external`, with the core's confirmation.
    pub verification_url: String,
    pub user_code: String,
}

/// `provider.cli_login_start`: Codex only, by device code on the app's own
/// CODEX_HOME (Q10). The app never starts the Claude login
/// (`cli_login_not_allowed`). When the owner finishes, `provider.status`
/// says so.
pub async fn provider_cli_login_start(
    ctx: &CallContext,
    params: ProviderRef,
) -> Result<CliLoginStarted, ApiError> {
    let l = ctx
        .core
        .provider_cli_login_start(&params.provider_id)
        .await?;
    Ok(CliLoginStarted {
        verification_url: l.verification_url,
        user_code: l.user_code,
    })
}
