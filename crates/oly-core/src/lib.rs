//! Composition root: `Core::start(config)` opens the store, the vault, the
//! catalog and the event hub; the command bodies in `oly-api` call into it.
//!
//! Dependency rule (SRS §4): hosts -> `oly-api` -> `oly-core` -> `oly-domain`.
//! The core never depends on `oly-api`; the event and error types it publishes
//! live in `oly-domain`, and `oly-api` re-exports them.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use oly_catalog::Catalog;
use oly_domain::events::{EventData, VaultStatus};
use oly_secrets::{KeyStore, MasterKeySource, Redactor, SecretValue};
use oly_store::{Store, StoreError};

// M2 (b4) modules, empty in the contract PR (plan §1).
pub mod agents;
pub mod app;
mod approvals;
pub mod audit;
mod avatar;
mod chat;
mod cli_turn;
pub mod clis;
pub mod connector;
mod gate;
pub mod git;
pub mod grants;
pub mod mcp;
pub mod memory;
pub mod projects;
mod pull_request;
pub mod teams;
// Never in a release build: tests (`test-util`) and the dev demo only.
#[cfg(any(debug_assertions, test, feature = "test-util"))]
pub mod fake;
mod hub;
mod providers;
pub(crate) mod tool_host;
mod util;
mod vault;
pub mod workspaces;

#[cfg(test)]
mod tests;

pub use chat::Sent;
pub use connector::{
    Client, ConnectRequest, Connector, Endpoint, HttpConnector, LocalFound, default_connector,
};
pub use hub::{EventHub, FAMILIES};
pub use oly_catalog;
pub use oly_domain::ApiError;
pub use oly_domain::events::{CoreEvent, EventSink};
pub use oly_providers::RemoteModel;
pub use oly_providers::SocketOwner;
pub use oly_secrets;
pub use oly_store::repo;
pub use providers::ProviderView;
pub use util::{harden_process, init_logging, iso, new_id, now_iso};

/// What only the host can do: native dialogs and the system browser.
pub trait Host: Send + Sync + 'static {
    /// Native yes/no confirmation (★ commands, external links).
    /// `confirmation_unavailable` where there is none (the server, until M7).
    fn confirm(&self, title: String, message: String) -> BoxFuture<'_, Result<bool, ApiError>>;
    /// Opens an already validated and confirmed `http(s)` URL in the system browser.
    fn open_url(&self, url: &str) -> Result<(), ApiError>;
    /// Native folder picker (`app.pick_folder`); `Ok(None)` when closed (M2).
    fn pick_folder(&self) -> BoxFuture<'_, Result<Option<PathBuf>, ApiError>> {
        Box::pin(async { Err(ApiError::new("dialog_unavailable")) })
    }
    /// Native save dialog (`audit.export`); `Ok(None)` when closed (M2).
    fn pick_save_file(
        &self,
        _suggested_name: String,
    ) -> BoxFuture<'_, Result<Option<PathBuf>, ApiError>> {
        Box::pin(async { Err(ApiError::new("dialog_unavailable")) })
    }
    /// Opens an already validated folder in the system file manager (M2).
    fn reveal_folder(&self, _path: &std::path::Path) -> Result<(), ApiError> {
        Err(ApiError::new("dialog_unavailable"))
    }
}

/// Everything `Core::start` needs from the host.
pub struct CoreConfig {
    /// Created `0700` if missing (`oly-store`).
    pub data_dir: PathBuf,
    pub master_key: MasterKeySource,
    /// `None`: the platform vault (`OsKeyring`). Tests pass an in-memory one.
    pub key_store: Option<Arc<dyn KeyStore>>,
    pub host: Arc<dyn Host>,
    pub connector: Arc<dyn Connector>,
    /// The same redactor the host gave its logger and panic hook (req. 8).
    pub redactor: Redactor,
}

/// Why the core did not start. Carries no secret.
#[derive(Debug)]
pub enum StartError {
    /// Another process holds the data directory (`StoreError::Locked`).
    AlreadyRunning,
    Store(StoreError),
    Other(ApiError),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyRunning => f.write_str(
                "another Optimuslyss instance has this data folder open; close it and try again",
            ),
            Self::Store(e) => write!(f, "could not open the database: {e}"),
            Self::Other(e) => write!(f, "could not start: {e}"),
        }
    }
}

impl std::error::Error for StartError {}

pub struct Core {
    store: Store,
    data_dir: PathBuf,
    /// `locale` of the last `app.hello` (native dialog texts, D-M2-3).
    locale: Mutex<String>,
    hub: EventHub,
    vault: vault::Vault,
    catalog: Arc<Catalog>,
    connector: Arc<dyn Connector>,
    host: Arc<dyn Host>,
    redactor: Redactor,
    /// Turns running now, by task id. Authoritative: no turn survives a restart
    /// (`fail_running_at_start`).
    turns: Mutex<HashMap<String, chat::Running>>,
    /// Local providers whose owner could not be checked (Windows) and were
    /// confirmed with `provider.test`: valid for this session only (D6).
    session_confirmed: Mutex<std::collections::HashSet<String>>,
    /// Pending approvals waited on by a running batch (plan §5).
    waiters: Mutex<HashMap<String, tokio::sync::oneshot::Sender<tool_host::Verdict>>>,
    /// MCP processes and sessions; set right after the `Arc` exists (its
    /// events go back through the core).
    mcp: std::sync::OnceLock<oly_agents::mcp::McpManager>,
    /// The loopback MCP bridge for the agent CLIs, started with the first CLI turn (M3).
    bridge: tokio::sync::OnceCell<oly_agents::bridge::Bridge>,
    /// Running and waiting agents per subscription (SRS §8.3).
    slots: gate::Slots,
    /// Codex device-code logins waiting for the owner, by provider (M3).
    logins: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    /// Where sessions get their worktrees; `~/optimuslyss/worktrees` unless a test says so.
    pub(crate) worktrees: std::sync::OnceLock<PathBuf>,
    /// `gh`, looked up in the `PATH` unless a test says otherwise.
    pub(crate) gh: std::sync::OnceLock<PathBuf>,
    /// Where pushes go in tests, instead of `https://github.com/`.
    pub(crate) github: std::sync::OnceLock<String>,
    /// One delegated task at a time per shared folder, by workspace.
    pub(crate) folder_turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Core {
    pub async fn start(config: CoreConfig) -> Result<Arc<Core>, StartError> {
        let dir = config.data_dir.clone();
        let store = tokio::task::spawn_blocking(move || Store::open(&dir))
            .await
            .map_err(|_| StartError::Other(ApiError::new("internal")))?
            .map_err(|e| match e {
                StoreError::Locked => StartError::AlreadyRunning,
                e => StartError::Store(e),
            })?;
        let workdir = config.data_dir.join("agents").join("default");
        let failed = store
            .write(move |tx| {
                oly_store::repo::agents::ensure_default(tx, &workdir.to_string_lossy())?;
                chat::fail_running_messages(tx)?;
                // No turn survives a restart, so no card can be answered (plan §5).
                oly_store::repo::approvals::expire_pending_at_start(tx)?;
                oly_store::repo::tasks::fail_running_at_start(tx)
            })
            .await
            .map_err(StartError::Store)?;
        if failed > 0 {
            tracing::info!(failed, "turns interrupted by the last shutdown");
        }
        let vault = vault::Vault::open(store.clone(), &config.master_key, config.key_store)
            .await
            .map_err(StartError::Other)?;
        // M1 has no download (D4): nothing is stored, so this is the embedded copy;
        // the highest `seq` applied is kept so a later stored copy cannot roll back.
        let floor = vault::meta_get(&store, vault::META_CATALOG_SEQ)
            .await
            .map_err(StartError::Other)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let (catalog, refused) = Catalog::load(None, floor);
        if let Some(e) = refused {
            tracing::warn!(error = %e, "stored catalog refused");
        }
        if catalog.seq() > floor {
            vault::meta_set(&store, vault::META_CATALOG_SEQ, &catalog.seq().to_string())
                .await
                .map_err(StartError::Other)?;
        }
        let core = Arc::new(Core {
            store,
            data_dir: config.data_dir.clone(),
            locale: Mutex::new("pt-BR".into()),
            hub: EventHub::default(),
            vault,
            // M1: the embedded copy only (D4); the download arrives in M2.
            catalog: Arc::new(catalog),
            connector: config.connector,
            host: config.host,
            redactor: config.redactor,
            turns: Mutex::default(),
            session_confirmed: Mutex::default(),
            waiters: Mutex::default(),
            mcp: std::sync::OnceLock::new(),
            bridge: tokio::sync::OnceCell::new(),
            slots: Default::default(),
            logins: Mutex::default(),
            worktrees: std::sync::OnceLock::new(),
            gh: std::sync::OnceLock::new(),
            github: std::sync::OnceLock::new(),
            folder_turns: Mutex::default(),
        });
        let _ = core.mcp.set(mcp::manager(Arc::downgrade(&core)));
        // Servers started "always" come up once the vault opens (here or on unlock).
        let c = core.clone();
        tokio::spawn(async move { c.start_always().await });
        core.sync_secrets().await;
        audit::spawn_prune(&core);
        util::spawn_memory_report();
        Ok(core)
    }

    pub fn hub(&self) -> &EventHub {
        &self.hub
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    /// `app.subscribe`.
    pub fn subscribe(&self, sink: EventSink, topics: &[String]) -> Vec<String> {
        self.hub.subscribe(sink, topics)
    }

    /// `app.open_external`: `http(s)` only, no userinfo; the confirmation shows
    /// the host in punycode, so a look-alike Unicode domain shows as `xn--…`.
    pub async fn open_external(&self, url: &str) -> Result<(), ApiError> {
        let bad = || ApiError::new("invalid_params").with_param("field", "url");
        let parsed = url::Url::parse(url).map_err(|_| bad())?;
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(bad());
        }
        let host = parsed.host_str().ok_or_else(bad)?.to_owned();
        let ok = self
            .host
            .confirm(
                "Abrir link externo?".into(),
                format!("O link vai abrir no navegador, em {host}."),
            )
            .await?;
        if ok {
            self.host.open_url(parsed.as_str())?;
        }
        Ok(())
    }

    pub fn vault_status(&self) -> VaultStatus {
        self.vault.status()
    }

    /// `vault.status`; retries the OS vault after `keyring_unavailable`.
    pub async fn vault_refresh(&self) -> Result<VaultStatus, ApiError> {
        let before = self.vault.status();
        let now = self.vault.refresh().await?;
        if now != before {
            self.vault_changed().await;
        }
        Ok(now)
    }

    pub async fn vault_unlock(&self, password: String) -> Result<VaultStatus, ApiError> {
        if self.vault.unlock(SecretValue::new(password)).await? {
            self.vault_changed().await;
            self.start_always().await;
        }
        Ok(self.vault.status())
    }

    pub async fn vault_set_password(&self, password: String) -> Result<VaultStatus, ApiError> {
        self.vault.set_password(SecretValue::new(password)).await?;
        self.vault_changed().await;
        Ok(self.vault.status())
    }

    async fn vault_changed(&self) {
        let status = self.vault.status();
        self.hub
            .publish("vault.status", now_iso(), EventData::VaultStatus(status));
        self.sync_secrets().await;
    }
}

/// Store failures as `ApiError`. A bad cursor, date or offset is the caller's
/// mistake (`invalid_params`); anything else is logged and becomes `internal`.
pub(crate) fn store_err(e: StoreError) -> ApiError {
    match e {
        StoreError::Sqlite(rusqlite::Error::InvalidParameterName(field)) => {
            ApiError::new("invalid_params").with_param("field", field)
        }
        e => {
            tracing::error!(error = %e, "store operation failed");
            ApiError::new("internal")
        }
    }
}

/// A UNIQUE or FOREIGN KEY violation.
pub(crate) fn is_constraint(e: &StoreError) -> bool {
    matches!(e, StoreError::Sqlite(rusqlite::Error::SqliteFailure(f, _))
        if f.code == rusqlite::ErrorCode::ConstraintViolation)
}
