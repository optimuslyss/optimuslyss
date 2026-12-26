//! How the core reaches model endpoints, and how provider failures become `ApiError`s.
//!
//! [`Connector`] is the seam over `oly-providers`: [`HttpConnector`] in the hosts,
//! [`crate::fake::FakeConnector`] in tests and the dev demo.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use oly_domain::{ApiError, Vendor};
use oly_providers::{
    AddrClass, BaseUrl, HttpProvider, Limits, ModelProvider, ProviderConfig, ProviderError,
    ProviderErrorKind, ReasoningWire, SocketOwner,
};
use oly_secrets::SecretValue;

/// A validated base URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// With the version path, e.g. `https://api.openai.com/v1`.
    pub base_url: String,
    /// `scheme://host:port`, the origin the key is sealed to (S-12, D-2).
    pub origin: String,
    /// For error params; never the full URL.
    pub host: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFound {
    pub vendor: Vendor,
    pub base_url: String,
    pub owner: SocketOwner,
}

/// What a client needs; `key` is `None` for local providers.
pub struct ConnectRequest<'a> {
    pub vendor: Vendor,
    pub base_url: &'a str,
    pub key: Option<SecretValue>,
    /// Stored with the provider after its first connection (S-11, anti-rebinding).
    pub address_class: Option<AddrClass>,
    /// What each reasoning level becomes on the wire, from the catalog (D11).
    pub reasoning: ReasoningWire,
}

pub struct Client {
    pub model: Arc<dyn ModelProvider>,
    /// The address class once the first request pinned it, to store.
    pub pinned: Arc<dyn Fn() -> Option<AddrClass> + Send + Sync>,
}

pub trait Connector: Send + Sync + 'static {
    /// The vendor's default endpoint, or `base_url` checked against the `BaseUrl`
    /// rules; `invalid_base_url` otherwise.
    fn endpoint(&self, vendor: Vendor, base_url: Option<&str>) -> Result<Endpoint, ApiError>;

    fn connect(&self, req: ConnectRequest<'_>) -> Result<Client, ProviderError>;

    /// Probes loopback (`None`) or the endpoint the user typed (plan §6).
    fn detect_local(
        &self,
        endpoint: Option<(Vendor, String, u16)>,
    ) -> BoxFuture<'_, Result<Vec<LocalFound>, ApiError>>;

    /// Owner of the socket behind a local base URL, checked again before each
    /// turn on a provider that was connected without asking (D6).
    fn local_owner(&self, base_url: &str) -> BoxFuture<'_, SocketOwner>;
}

/// The connector a host uses: [`HttpConnector`], or the offline fake endpoint
/// when `OLY_FAKE_PROVIDER=1` in a debug build (dev demo).
pub fn default_connector() -> Arc<dyn Connector> {
    #[cfg(debug_assertions)]
    if std::env::var("OLY_FAKE_PROVIDER").is_ok_and(|v| v == "1") {
        tracing::warn!("OLY_FAKE_PROVIDER=1: model calls go to the offline fake endpoint");
        return Arc::new(crate::fake::FakeConnector::new());
    }
    Arc::new(HttpConnector)
}

/// `oly-providers`: `HttpProvider` (Anthropic, OpenAI-compatible, Gemini), the
/// `BaseUrl` rules and the loopback discovery.
pub struct HttpConnector;

impl Connector for HttpConnector {
    fn endpoint(&self, vendor: Vendor, base_url: Option<&str>) -> Result<Endpoint, ApiError> {
        let url = match base_url {
            Some(u) => BaseUrl::parse(u).ok(),
            None => oly_providers::default_base_url(vendor),
        }
        .ok_or_else(|| ApiError::new("invalid_base_url"))?;
        Ok(Endpoint {
            base_url: url.as_str().to_owned(),
            origin: url.origin(),
            host: url.host().to_owned(),
        })
    }

    fn connect(&self, req: ConnectRequest<'_>) -> Result<Client, ProviderError> {
        let base_url = BaseUrl::parse(req.base_url).map_err(|_| ProviderError {
            kind: ProviderErrorKind::InvalidRequest,
            status: None,
            detail: oly_providers::UntrustedDetail::new("stored base URL no longer valid"),
            retry_after_ms: None,
        })?;
        let p = HttpProvider::new(ProviderConfig {
            vendor: req.vendor,
            base_url,
            api_key: req.key.map(|k| k.expose().to_owned().into()),
            reasoning: Some(req.reasoning),
            limits: Limits::default(),
            address_class: req.address_class,
        })?;
        let pinned = p.clone();
        Ok(Client {
            model: Arc::new(p),
            pinned: Arc::new(move || pinned.address_class()),
        })
    }

    fn detect_local(
        &self,
        endpoint: Option<(Vendor, String, u16)>,
    ) -> BoxFuture<'_, Result<Vec<LocalFound>, ApiError>> {
        let found = |s: oly_providers::LocalServer| LocalFound {
            vendor: s.vendor,
            base_url: s.base_url.as_str().to_owned(),
            owner: s.owner,
        };
        Box::pin(async move {
            match endpoint {
                None => Ok(oly_providers::detect_local()
                    .await
                    .into_iter()
                    .map(found)
                    .collect()),
                Some((vendor, host, port)) => {
                    match oly_providers::probe_local(vendor, &host, port).await {
                        Ok(Some(s)) => Ok(vec![found(s)]),
                        Ok(None) => {
                            let mut e = ApiError::new("local_unreachable").with_param("host", host);
                            e.retryable = true;
                            Err(e)
                        }
                        Err(_) => Err(ApiError::new("invalid_base_url")),
                    }
                }
            }
        })
    }

    fn local_owner(&self, base_url: &str) -> BoxFuture<'_, SocketOwner> {
        let owner = BaseUrl::parse(base_url)
            .map(|b| oly_providers::socket_owner_of(&b))
            .unwrap_or(SocketOwner::Unknown);
        Box::pin(async move { owner })
    }
}

/// What the error happened in, for the codes of plan §4.
#[derive(Debug, Clone)]
pub struct ErrorContext {
    pub vendor: Vendor,
    pub host: String,
    pub local: bool,
    /// `provider.add_api_key`: a 404 or a bad wire format means "not compatible".
    pub adding: bool,
    pub after_first_byte: bool,
}

/// Plan §4 table. The vendor's `detail` never goes into the error: `params` only
/// carry `vendor`, `host`, `status` and `seconds`.
pub fn provider_error(e: &ProviderError, cx: &ErrorContext) -> ApiError {
    use ProviderErrorKind as K;
    let vendor = vendor_label(cx.vendor);
    let mut retryable = false;
    let mut err = match e.kind {
        K::Network | K::Timeout if cx.after_first_byte => {
            retryable = true;
            ApiError::new("stream_interrupted")
        }
        K::Auth => ApiError::new("invalid_api_key"),
        K::Forbidden => ApiError::new("permission_denied"),
        K::InsufficientQuota => ApiError::new("insufficient_quota"),
        K::RateLimited => {
            retryable = true;
            let err = ApiError::new("rate_limited");
            match e.retry_after_ms {
                Some(ms) => err.with_param("seconds", ms.div_ceil(1000)),
                None => err,
            }
        }
        K::Network if cx.local => {
            retryable = true;
            ApiError::new("local_unreachable")
        }
        K::Network => {
            retryable = true;
            ApiError::new("network_unreachable")
        }
        K::Timeout => {
            retryable = true;
            ApiError::new("timeout")
        }
        K::Tls => ApiError::new("tls_error"),
        K::Overloaded | K::Server => {
            retryable = true;
            ApiError::new("provider_unavailable")
        }
        K::NotFound if cx.adding => ApiError::new("not_openai_compatible"),
        K::NotFound => ApiError::new("model_not_found"),
        K::ContextTooLong => ApiError::new("context_length_exceeded"),
        K::InvalidRequest => ApiError::new("invalid_request"),
        // `oly-providers` never follows a redirect (S-10): a 3xx arrives as `Protocol`.
        K::Protocol if e.status.is_some_and(|s| (300..400).contains(&s)) => {
            ApiError::new("provider_redirect")
        }
        K::Protocol if cx.adding => ApiError::new("not_openai_compatible"),
        _ => ApiError::new("provider_protocol"),
    };
    err.retryable = retryable;
    if let Some(status) = e.status {
        err = err.with_param("status", status);
    }
    err.with_param("vendor", vendor)
        .with_param("host", &cx.host)
}

/// The serde name, e.g. `openai_compat`.
/// The name the user sees, for error `params.vendor`.
pub fn vendor_label(v: Vendor) -> &'static str {
    match v {
        Vendor::Anthropic => "Anthropic",
        Vendor::Openai => "OpenAI",
        Vendor::Gemini => "Gemini",
        Vendor::Openrouter => "OpenRouter",
        Vendor::Ollama => "Ollama",
        Vendor::Lmstudio => "LM Studio",
        Vendor::ClaudeCode => "Claude Code",
        Vendor::Codex => "Codex",
        Vendor::Opencode => "OpenCode",
        Vendor::Antigravity => "Antigravity",
        _ => "OpenAI-compatível",
    }
}

pub fn vendor_name(v: Vendor) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(kind: ProviderErrorKind, status: Option<u16>) -> ProviderError {
        ProviderError {
            kind,
            status,
            detail: oly_providers::UntrustedDetail::new("sk-canary-detail"),
            retry_after_ms: Some(1500),
        }
    }

    fn cx(local: bool, adding: bool, after: bool) -> ErrorContext {
        ErrorContext {
            vendor: Vendor::OpenaiCompat,
            host: "api.example".into(),
            local,
            adding,
            after_first_byte: after,
        }
    }

    #[test]
    fn plan_table() {
        use ProviderErrorKind as K;
        let code = |k, s, c| provider_error(&err(k, s), &c).code;
        assert_eq!(
            code(K::Auth, Some(401), cx(false, true, false)),
            "invalid_api_key"
        );
        assert_eq!(
            code(K::Network, None, cx(true, false, false)),
            "local_unreachable"
        );
        assert_eq!(
            code(K::Network, None, cx(false, false, false)),
            "network_unreachable"
        );
        assert_eq!(
            code(K::Timeout, None, cx(false, false, true)),
            "stream_interrupted"
        );
        assert_eq!(
            code(K::NotFound, Some(404), cx(false, true, false)),
            "not_openai_compatible"
        );
        assert_eq!(
            code(K::NotFound, Some(404), cx(false, false, false)),
            "model_not_found"
        );
        assert_eq!(
            code(K::Protocol, Some(302), cx(false, true, false)),
            "provider_redirect"
        );
        assert_eq!(
            code(K::Protocol, None, cx(false, false, false)),
            "provider_protocol"
        );
        assert_eq!(
            code(K::Server, Some(500), cx(false, false, false)),
            "provider_unavailable"
        );
        let rl = provider_error(&err(K::RateLimited, Some(429)), &cx(false, false, false));
        assert!(rl.retryable);
        assert_eq!(rl.params["seconds"], "2");
        let json = serde_json::to_string(&rl).unwrap();
        assert!(!json.contains("canary"), "the vendor detail never goes out");
    }
}
