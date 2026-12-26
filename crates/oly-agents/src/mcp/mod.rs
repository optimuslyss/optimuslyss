//! MCP client and process manager (EST-05, plan §6): one stdio process per
//! (server, agent) pair, started on the first use and stopped after 10 idle
//! minutes (D-10); the probe of the MCP screen is one more pair. Processes start
//! only through `oly_sandbox::spawn` (D-M2-12, A-08/A-13). Remote servers speak
//! streamable HTTP through the M1 client rules (A-15, `http.rs`). The loopback
//! bridge comes in M3 (D-M2-11).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use oly_domain::ApiError;
use oly_domain::events::{EventData, McpLogBatch, McpLogLine, McpStatusChange};
use oly_domain::policy::McpState;
use oly_sandbox::{Level, Limits, Sandboxed, SpawnError, SpawnPolicy};
use rmcp::model::CallToolRequestParams;
use rmcp::service::{Peer, RoleClient, RunningService, ServiceError};
use rmcp::transport::async_rw::AsyncRwTransport;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

mod client;
mod http;
pub mod log;

use client::Handler;
pub use client::{DESCRIPTION_MAX, SCHEMA_MAX};
pub use http::BODY_MAX;

/// One JSON-RPC line from a server (A-17); longer lines are dropped by the
/// transport and the waiting call fails.
pub const MAX_LINE: usize = 4 * 1024 * 1024;
/// Tools kept from one listing (A-17); the rest are left out and logged.
pub const MAX_LISTED_TOOLS: usize = 500;
/// A result reaches the model cut to this (A-17).
pub const TO_MODEL: usize = crate::tools::MAX_TOOL_OUTPUT_BYTES;

/// Time limits (plan §6.1). Tests shorten them; the app uses [`McpLimits::DEFAULT`].
#[derive(Debug, Clone, Copy)]
pub struct McpLimits {
    pub handshake: Duration,
    pub call: Duration,
    pub idle: Duration,
    /// First restart delay; doubles per crash (1 s, 2 s, 4 s).
    pub backoff: Duration,
}

impl McpLimits {
    pub const DEFAULT: McpLimits = McpLimits {
        handshake: Duration::from_secs(30),
        call: Duration::from_secs(60),
        idle: Duration::from_secs(10 * 60),
        backoff: Duration::from_secs(1),
    };
}

/// A server as configured, with its secrets already decrypted.
#[derive(Clone)]
pub struct ServerConfig {
    pub id: String,
    pub name: String,
    pub transport: Transport,
}

#[derive(Clone)]
pub enum Transport {
    Stdio {
        command: String,
        args: Vec<String>,
        /// `env` secrets (A-14): only in the child's environment, never in
        /// `args`, and redacted from its log.
        env: Vec<(String, String)>,
        /// TCP to ports 80/443; without it, no network socket at all (D-M2-18).
        network: bool,
    },
    Http {
        /// https, or http to loopback/LAN only (M1 `BaseUrl` rules, A-15).
        url: String,
        /// `headers` secrets (A-14): sent marked sensitive, never in the URL.
        headers: Vec<(String, String)>,
    },
}

impl ServerConfig {
    fn secret_values(&self) -> impl Iterator<Item = &String> {
        let pairs = match &self.transport {
            Transport::Stdio { env, .. } => env,
            Transport::Http { headers, .. } => headers,
        };
        pairs.iter().map(|(_, v)| v)
    }

    pub fn is_remote(&self) -> bool {
        matches!(self.transport, Transport::Http { .. })
    }
}

/// Whose process: an agent's (its folders become the process's Landlock
/// rights and the MCP roots) or the probe of the MCP screen (`agent_id: None`,
/// no folders). The caller creates `state_dir` (`mcp/<server>/<agent|_probe>/`).
#[derive(Clone)]
pub struct AgentScope {
    pub agent_id: Option<String>,
    /// (folder, write).
    pub folders: Vec<(PathBuf, bool)>,
    pub state_dir: PathBuf,
}

/// What the host decides per start: settings may change while the app runs.
pub struct McpHost {
    /// Read and execute for every MCP process (system libraries, runtimes).
    pub system_dirs: Vec<PathBuf>,
    pub min_level: Level,
}

pub struct McpDeps {
    pub host: Arc<dyn Fn() -> McpHost + Send + Sync>,
    pub events: Arc<dyn Fn(EventData) + Send + Sync>,
    /// The vault's redactor; `env` values of the server are redacted on top.
    pub redact: Arc<dyn Fn(&str) -> String + Send + Sync>,
    /// ISO-8601 timestamp of now.
    pub now: fn() -> String,
    pub limits: McpLimits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolDef {
    pub name: String,
    /// Untrusted, at most [`DESCRIPTION_MAX`].
    pub description: String,
    pub input_schema: Value,
    /// The server's hints (untrusted, display only).
    pub writes: bool,
    pub destructive: bool,
    /// SHA-256 of name, description, schema and annotations (A-16).
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCallOutput {
    /// For the model, at most [`TO_MODEL`]; already redacted.
    pub text: String,
    pub is_error: bool,
    pub truncated: bool,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum McpError {
    CommandNotFound,
    Spawn(SpawnError),
    /// The process ended (exit code when known), or a remote session closed.
    Exited(Option<i32>),
    /// The URL breaks the M1 rules (scheme, credentials, query, plain http to
    /// a public address).
    InsecureUrl,
    /// The remote server could not be reached; redacted.
    Unreachable(String),
    /// The remote server answered 401 or 403.
    AuthFailed,
    /// Three crashes in a minute: stays failed until [`McpManager::reset`].
    CrashLoop,
    Handshake(String),
    /// The server answered with an error or something we refuse; redacted.
    ToolFailed(String),
    /// The tool's definition is not the one the user allowed, or it is gone (A-16).
    ToolChanged,
    Timeout,
    Cancelled,
}

impl McpError {
    pub fn to_api(&self) -> ApiError {
        match self {
            Self::CommandNotFound => ApiError::new("mcp_command_not_found"),
            Self::Spawn(SpawnError::BelowMinimum { got, required }) => {
                ApiError::new("isolation_below_minimum")
                    .with_param("got", format!("{got:?}"))
                    .with_param("required", format!("{required:?}"))
            }
            Self::Spawn(_) => ApiError::new("mcp_exited"),
            Self::Exited(code) => match code {
                Some(c) => ApiError::new("mcp_exited").with_param("exit", c),
                None => ApiError::new("mcp_exited"),
            },
            Self::InsecureUrl => ApiError::new("mcp_insecure_url"),
            Self::Unreachable(_) => ApiError::new("mcp_unreachable"),
            Self::AuthFailed => ApiError::new("mcp_auth_failed"),
            Self::CrashLoop => ApiError::new("mcp_crash_loop"),
            Self::Handshake(_) => ApiError::new("mcp_handshake_failed"),
            Self::ToolFailed(_) => ApiError::new("mcp_tool_failed"),
            Self::ToolChanged => ApiError::new("mcp_tool_changed"),
            Self::Timeout => ApiError::new("mcp_timeout"),
            Self::Cancelled => ApiError::new("cancelled"),
        }
    }
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(e) => write!(f, "{e}"),
            Self::Handshake(m) | Self::ToolFailed(m) | Self::Unreachable(m) => {
                write!(f, "{}: {m}", self.to_api().code)
            }
            _ => f.write_str(&self.to_api().code),
        }
    }
}

impl std::error::Error for McpError {}

/// Cheap to clone; dropping the last clone stops the idle reaper, and dropping
/// the sessions kills their process trees.
#[derive(Clone)]
pub struct McpManager {
    inner: Arc<Inner>,
}

struct Inner {
    me: Weak<Inner>,
    deps: McpDeps,
    /// (server id, agent id or `""` for the probe).
    sessions: Mutex<HashMap<(String, String), Slot>>,
    servers: Mutex<HashMap<String, ServerState>>,
    /// Servers started "always": their processes are never stopped for idleness.
    pinned: Mutex<std::collections::HashSet<String>>,
}

/// One (server, agent) pair; the async lock serializes its start and listing.
type Slot = Arc<tokio::sync::Mutex<Option<Session>>>;

struct Session {
    service: RunningService<RoleClient, Handler>,
    /// `None` for a remote server.
    process: Option<Sandboxed>,
    /// What the process was started with; another set needs another process.
    folders: Vec<(PathBuf, bool)>,
    stale: Arc<AtomicBool>,
    tools: Option<Vec<McpToolDef>>,
    last_used: Instant,
}

#[derive(Default)]
struct ServerState {
    state: Option<McpState>,
    attempt: Option<u32>,
    last_error: Option<ApiError>,
    crashes: VecDeque<Instant>,
    failed: bool,
    log: log::Ring,
    /// `env` values of the server, redacted from its log.
    secrets: Vec<String>,
}

/// Connect timeout of a remote server (as for providers, M1 §4).
const HTTP_CONNECT: Duration = Duration::from_secs(10);
const CRASH_WINDOW: Duration = Duration::from_secs(60);
const CRASH_LIMIT: usize = 3;

impl McpManager {
    /// Needs a Tokio runtime: it starts the idle reaper.
    pub fn new(deps: McpDeps) -> Self {
        let inner = Arc::new_cyclic(|me| Inner {
            me: me.clone(),
            deps,
            sessions: Mutex::default(),
            servers: Mutex::default(),
            pinned: Mutex::default(),
        });
        let weak = Arc::downgrade(&inner);
        let tick = (inner.deps.limits.idle / 10).max(Duration::from_millis(50));
        tokio::spawn(reaper(weak, tick));
        Self { inner }
    }

    /// The server's tools, starting its process for `scope` when needed and
    /// listing again after `tools/list_changed`.
    pub async fn tools(
        &self,
        server: &ServerConfig,
        scope: &AgentScope,
    ) -> Result<Vec<McpToolDef>, McpError> {
        let slot = self.inner.slot(server, scope);
        let mut guard = slot.lock().await;
        let session = self.inner.ensure(&mut guard, server, scope).await?;
        self.inner.list(session, server).await.cloned()
    }

    /// Calls `tool` if its current definition still hashes to `expected_sha256`
    /// (the one the user allowed; A-16), within the call limit and `cancel`.
    pub async fn call(
        &self,
        server: &ServerConfig,
        scope: &AgentScope,
        tool: &str,
        expected_sha256: &str,
        args: Value,
        cancel: &CancellationToken,
    ) -> Result<McpCallOutput, McpError> {
        let Value::Object(args) = args else {
            return Err(McpError::ToolFailed("arguments must be an object".into()));
        };
        let slot = self.inner.slot(server, scope);
        let peer: Peer<RoleClient> = {
            let mut guard = slot.lock().await;
            let session = self.inner.ensure(&mut guard, server, scope).await?;
            let tools = self.inner.list(session, server).await?;
            if !tools
                .iter()
                .any(|t| t.name == tool && t.sha256 == expected_sha256)
            {
                return Err(McpError::ToolChanged);
            }
            session.last_used = Instant::now();
            session.service.peer().clone()
        };
        let request = CallToolRequestParams::new(tool.to_owned()).with_arguments(args);
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(McpError::Cancelled),
            r = tokio::time::timeout(self.inner.deps.limits.call, peer.call_tool(request)) => r,
        };
        match result {
            Err(_) => Err(McpError::Timeout),
            Ok(Ok(result)) => {
                let text = self.inner.redact(&server.id, &client::result_text(&result));
                let (text, truncated) = cut(text, TO_MODEL);
                Ok(McpCallOutput {
                    text,
                    is_error: result.is_error.unwrap_or(false),
                    truncated,
                })
            }
            Ok(Err(e)) => {
                // A closed transport means the process went away: reap it now so
                // the crash counts and the next use restarts it.
                if matches!(
                    e,
                    ServiceError::TransportClosed | ServiceError::TransportSend(_)
                ) {
                    let mut guard = slot.lock().await;
                    if let Some(code) = self.inner.reap_dead(&mut guard, server, scope) {
                        return Err(McpError::Exited(code));
                    }
                }
                Err(McpError::ToolFailed(
                    self.inner.redact(&server.id, &e.to_string()),
                ))
            }
        }
    }

    /// Stops every process of the server. The core calls it on `mcp.stop` and
    /// after `mcp.update`/`mcp.remove`, so no process keeps an old command or env.
    pub async fn stop(&self, server_id: &str) {
        let slots: Vec<_> = {
            let mut map = lock(&self.inner.sessions);
            let keys: Vec<_> = map.keys().filter(|k| k.0 == server_id).cloned().collect();
            keys.into_iter().filter_map(|k| map.remove(&k)).collect()
        };
        for slot in slots {
            if let Some(s) = slot.lock().await.take() {
                drop(s); // kills the tree
            }
        }
        self.inner
            .set_state(server_id, McpState::Stopped, None, None);
    }

    /// Stops the agent's processes, but for the servers `keep` names: its folders
    /// changed or it lost the server. The next use starts them again.
    pub async fn stop_agent(&self, agent_id: &str, keep: impl Fn(&str) -> bool) {
        let slots: Vec<_> = {
            let mut map = lock(&self.inner.sessions);
            let keys: Vec<_> = map
                .keys()
                .filter(|k| k.1 == agent_id && !keep(&k.0))
                .cloned()
                .collect();
            keys.into_iter()
                .filter_map(|k| map.remove(&k).map(|s| (k.0, s)))
                .collect()
        };
        for (server_id, slot) in slots {
            drop(slot.lock().await.take()); // kills the tree
            let last = !lock(&self.inner.sessions).keys().any(|k| k.0 == server_id);
            if last {
                self.inner
                    .set_state(&server_id, McpState::Stopped, None, None);
            }
        }
    }

    /// "Sempre" (start mode `always`): the server's processes stay up while the
    /// app runs; `false` returns it to the idle stop.
    pub fn set_pinned(&self, server_id: &str, pinned: bool) {
        let mut set = lock(&self.inner.pinned);
        if pinned {
            set.insert(server_id.to_owned());
        } else {
            set.remove(server_id);
        }
    }

    /// Resident memory of the server's processes, in MiB (Linux; `None` elsewhere
    /// or when nothing runs).
    #[allow(clippy::disallowed_methods)] // `/proc` of our own children, never an agent's path (A-05)
    pub async fn memory_mb(&self, server_id: &str) -> Option<u32> {
        let pids = self.pids(server_id).await;
        if pids.is_empty() || !cfg!(target_os = "linux") {
            return None;
        }
        let kib: u64 = pids
            .iter()
            .filter_map(|pid| std::fs::read_to_string(format!("/proc/{pid}/status")).ok())
            .filter_map(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("VmRSS:"))
                    .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            })
            .sum();
        Some(u32::try_from(kib / 1024).unwrap_or(u32::MAX))
    }

    /// "Iniciar de novo": forgets the crashes of a failed server.
    pub fn reset(&self, server_id: &str) {
        {
            let mut servers = lock(&self.inner.servers);
            let s = servers.entry(server_id.to_owned()).or_default();
            s.crashes.clear();
            s.failed = false;
        }
        self.inner
            .set_state(server_id, McpState::Stopped, None, None);
    }

    pub fn status(&self, server_id: &str) -> McpStatusChange {
        let servers = lock(&self.inner.servers);
        let s = servers.get(server_id);
        McpStatusChange {
            server_id: server_id.to_owned(),
            state: s.and_then(|s| s.state).unwrap_or(McpState::Stopped),
            attempt: s.and_then(|s| s.attempt),
            last_error: s.and_then(|s| s.last_error.clone()),
        }
    }

    /// PIDs of the server's live processes (memory shown on the MCP screen).
    pub async fn pids(&self, server_id: &str) -> Vec<u32> {
        let slots: Vec<_> = lock(&self.inner.sessions)
            .iter()
            .filter(|(k, _)| k.0 == server_id)
            .map(|(_, v)| v.clone())
            .collect();
        let mut pids = Vec::new();
        for slot in slots {
            if let Some(pid) = slot
                .lock()
                .await
                .as_ref()
                .and_then(|s| s.process.as_ref())
                .and_then(|p| p.child.id())
            {
                pids.push(pid);
            }
        }
        pids
    }

    pub fn logs(
        &self,
        server_id: &str,
        before_seq: Option<u32>,
        limit: u32,
    ) -> (Vec<McpLogLine>, bool) {
        lock(&self.inner.servers)
            .get(server_id)
            .map(|s| s.log.page(before_seq, limit))
            .unwrap_or_default()
    }
}

impl Inner {
    fn slot(&self, server: &ServerConfig, scope: &AgentScope) -> Slot {
        {
            let mut servers = lock(&self.servers);
            let s = servers.entry(server.id.clone()).or_default();
            // Short values would redact common words; secrets are longer.
            s.secrets = server
                .secret_values()
                .filter(|v| v.len() >= 6)
                .cloned()
                .collect();
        }
        let key = (
            server.id.clone(),
            scope.agent_id.clone().unwrap_or_default(),
        );
        lock(&self.sessions).entry(key).or_default().clone()
    }

    /// The live session in `slot`, starting one (after the crash backoff) when
    /// there is none or its process died.
    async fn ensure<'a>(
        &self,
        slot: &'a mut Option<Session>,
        server: &ServerConfig,
        scope: &AgentScope,
    ) -> Result<&'a mut Session, McpError> {
        self.reap_dead(slot, server, scope);
        // The sandbox is fixed at the start: a folder revoked, narrowed or swapped
        // since then would stay open in a running process (A-13).
        if slot
            .as_ref()
            .is_some_and(|s| s.process.is_some() && s.folders != scope.folders)
        {
            *slot = None;
        }
        if slot.is_none() && server.is_remote() {
            self.set_state(&server.id, McpState::Checking, None, None);
            match self.start(server, scope).await {
                Ok(session) => {
                    *slot = Some(session);
                    self.set_state(&server.id, McpState::Reachable, None, None);
                }
                Err(e) => {
                    let state = match e {
                        McpError::AuthFailed => McpState::AuthFailed,
                        _ => McpState::Unreachable,
                    };
                    self.set_state(&server.id, state, None, Some(e.to_api()));
                    return Err(e);
                }
            }
        }
        if slot.is_none() {
            let recent = {
                let mut servers = lock(&self.servers);
                let s = servers.entry(server.id.clone()).or_default();
                while s
                    .crashes
                    .front()
                    .is_some_and(|t| t.elapsed() > CRASH_WINDOW)
                {
                    s.crashes.pop_front();
                }
                if s.failed || s.crashes.len() >= CRASH_LIMIT {
                    s.failed = true;
                    drop(servers);
                    self.set_state(
                        &server.id,
                        McpState::Failed,
                        None,
                        Some(McpError::CrashLoop.to_api()),
                    );
                    return Err(McpError::CrashLoop);
                }
                s.crashes.len() as u32
            };
            if recent > 0 {
                self.set_state(&server.id, McpState::Restarting, Some(recent), None);
                tokio::time::sleep(self.deps.limits.backoff * (1 << (recent - 1))).await;
            } else {
                self.set_state(&server.id, McpState::Starting, None, None);
            }
            match self.start(server, scope).await {
                Ok(session) => {
                    *slot = Some(session);
                    self.set_state(&server.id, McpState::Running, None, None);
                }
                Err(e) => {
                    self.set_state(&server.id, McpState::Failed, None, Some(e.to_api()));
                    return Err(e);
                }
            }
        }
        let session = slot.as_mut().ok_or(McpError::Exited(None))?;
        session.last_used = Instant::now();
        Ok(session)
    }

    /// Drops a session whose process exited, counting the crash; returns its
    /// exit code (inner `None` when unknown) when it did.
    fn reap_dead(
        &self,
        slot: &mut Option<Session>,
        server: &ServerConfig,
        scope: &AgentScope,
    ) -> Option<Option<i32>> {
        let session = slot.as_mut()?;
        let closed = session.service.peer().is_transport_closed();
        let Some(process) = session.process.as_mut() else {
            // Remote: a closed session is dropped and reopened on next use.
            if closed {
                *slot = None;
                self.set_state(&server.id, McpState::Unknown, None, None);
                return Some(None);
            }
            return None;
        };
        let exited = match process.child.try_wait() {
            Ok(Some(status)) => Some(status.code()),
            Ok(None) if closed => Some(None),
            Ok(None) => None,
            Err(_) => Some(None),
        }?;
        *slot = None;
        let text = match exited {
            Some(c) => format!("exited with code {c}"),
            None => "exited".to_owned(),
        };
        {
            let mut servers = lock(&self.servers);
            servers
                .entry(server.id.clone())
                .or_default()
                .crashes
                .push_back(Instant::now());
        }
        self.log(&server.id, "app", scope.agent_id.as_deref(), &text);
        self.set_state(
            &server.id,
            McpState::Stopped,
            None,
            Some(McpError::Exited(exited).to_api()),
        );
        Some(exited)
    }

    async fn start(&self, server: &ServerConfig, scope: &AgentScope) -> Result<Session, McpError> {
        let stale = Arc::new(AtomicBool::new(false));
        let handler = Handler {
            roots: scope
                .folders
                .iter()
                .map(|(p, _)| client::file_uri(p))
                .collect(),
            stale: stale.clone(),
        };
        let (service, process) = match &server.transport {
            Transport::Stdio {
                command,
                args,
                env,
                network,
            } => {
                let (service, process) = self
                    .start_stdio(server, scope, handler, (command, args, env, *network))
                    .await?;
                (service, Some(process))
            }
            Transport::Http { url, headers } => {
                (self.start_http(server, handler, url, headers).await?, None)
            }
        };
        Ok(Session {
            service,
            process,
            folders: scope.folders.clone(),
            stale,
            tools: None,
            last_used: Instant::now(),
        })
    }

    async fn start_stdio(
        &self,
        server: &ServerConfig,
        scope: &AgentScope,
        handler: Handler,
        (command, args, env, network): (&str, &[String], &[(String, String)], bool),
    ) -> Result<(RunningService<RoleClient, Handler>, Sandboxed), McpError> {
        let host = (self.deps.host)();
        let writable: Vec<PathBuf> = scope
            .folders
            .iter()
            .filter(|(_, w)| *w)
            .map(|(p, _)| p.clone())
            .chain([scope.state_dir.clone()])
            .collect();
        let program = crate::tools::shell::resolve_program(command, &scope.state_dir, &writable)
            .ok_or(McpError::CommandNotFound)?;
        let mut envs = env.to_vec();
        if !envs.iter().any(|(k, _)| k == "HOME") {
            // Tools that cache under `~` write to the process's own state dir.
            envs.push((
                "HOME".into(),
                scope.state_dir.to_string_lossy().into_owned(),
            ));
        }
        let mut policy = SpawnPolicy {
            read_exec: host.system_dirs,
            read_write: writable,
            read_only: scope
                .folders
                .iter()
                .filter(|(_, w)| !*w)
                .map(|(p, _)| p.clone())
                .collect(),
            network,
            tcp: oly_sandbox::ExtraTcp::None,
            envs,
            limits: Limits::AGENT,
        };
        crate::tools::shell::allow_program(&mut policy, &program);
        let mut cmd = oly_sandbox::command(&program);
        cmd.args(args)
            .current_dir(&scope.state_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut process =
            oly_sandbox::spawn(cmd, &policy, host.min_level).map_err(McpError::Spawn)?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (
            process.child.stdin.take(),
            process.child.stdout.take(),
            process.child.stderr.take(),
        ) else {
            return Err(McpError::Spawn(SpawnError::Io(std::io::Error::other(
                "stdio pipes missing",
            ))));
        };
        self.log(
            &server.id,
            "app",
            scope.agent_id.as_deref(),
            &format!(
                "started pid {} (isolation {:?})",
                process.child.id().unwrap_or(0),
                process.level
            ),
        );
        tokio::spawn(stderr_pump(
            self.me.clone(),
            server.id.clone(),
            scope.agent_id.clone(),
            stderr,
        ));
        let transport = AsyncRwTransport::new_client(stdout, stdin).with_max_line_length(MAX_LINE);
        match tokio::time::timeout(
            self.deps.limits.handshake,
            rmcp::serve_client(handler, transport),
        )
        .await
        {
            Ok(Ok(service)) => Ok((service, process)),
            Ok(Err(e)) => {
                let exit = process
                    .child
                    .try_wait()
                    .ok()
                    .flatten()
                    .and_then(|s| s.code());
                Err(match exit {
                    Some(c) => McpError::Exited(Some(c)),
                    None => McpError::Handshake(self.redact(&server.id, &e.to_string())),
                })
            }
            Err(_) => Err(McpError::Handshake("no answer in time".into())),
        }
    }

    async fn start_http(
        &self,
        server: &ServerConfig,
        handler: Handler,
        url: &str,
        headers: &[(String, String)],
    ) -> Result<RunningService<RoleClient, Handler>, McpError> {
        let base = oly_providers::BaseUrl::parse(url).map_err(|_| McpError::InsecureUrl)?;
        let (client, _) = oly_providers::guarded_client(&base, HTTP_CONNECT, None)
            .map_err(|e| McpError::Unreachable(e.to_string()))?;
        let mut secrets = Vec::new();
        for (name, value) in headers {
            let bad = || McpError::Handshake(format!("header {name:?} refused"));
            if http::reserved(name) {
                return Err(bad());
            }
            let name =
                reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| bad())?;
            let mut value = reqwest::header::HeaderValue::from_str(value).map_err(|_| bad())?;
            value.set_sensitive(true);
            secrets.push((name, value));
        }
        let client = http::McpHttp {
            client,
            secrets: Arc::new(secrets),
            last_status: Arc::new(AtomicU16::new(0)),
        };
        let last_status = client.last_status.clone();
        let mut config = StreamableHttpClientTransportConfig::with_uri(base.as_str());
        config.max_sse_event_size = BODY_MAX;
        config.max_json_response_size = BODY_MAX;
        let transport = StreamableHttpClientTransport::with_client(client, config);
        let failed = |why: String| match last_status.load(Ordering::SeqCst) {
            401 | 403 => McpError::AuthFailed,
            0 | 1 => McpError::Unreachable(why),
            _ => McpError::Handshake(why),
        };
        match tokio::time::timeout(
            self.deps.limits.handshake,
            rmcp::serve_client(handler, transport),
        )
        .await
        {
            Ok(Ok(service)) => {
                self.log(&server.id, "app", None, "connected");
                Ok(service)
            }
            Ok(Err(e)) => Err(failed(self.redact(&server.id, &e.to_string()))),
            Err(_) => Err(failed("no answer in time".into())),
        }
    }

    /// The session's tools, listed again when the server said they changed.
    async fn list<'a>(
        &self,
        session: &'a mut Session,
        server: &ServerConfig,
    ) -> Result<&'a Vec<McpToolDef>, McpError> {
        if session.tools.is_none() || session.stale.swap(false, Ordering::SeqCst) {
            let listed = tokio::time::timeout(
                self.deps.limits.call,
                session.service.peer().list_all_tools_with_max_pages(50),
            )
            .await
            .map_err(|_| McpError::Timeout)?
            .map_err(|e| McpError::ToolFailed(self.redact(&server.id, &e.to_string())))?;
            let mut defs: Vec<McpToolDef> = Vec::new();
            for tool in &listed.items {
                if defs.len() == MAX_LISTED_TOOLS {
                    self.log(
                        &server.id,
                        "app",
                        None,
                        "more than 500 tools: the rest left out",
                    );
                    break;
                }
                if let Some(why) = client::rejected(tool) {
                    let name: String = tool.name.chars().take(64).collect();
                    self.log(
                        &server.id,
                        "app",
                        None,
                        &format!("tool {name:?} left out: {why}"),
                    );
                    continue;
                }
                if defs.iter().any(|d| d.name == tool.name) {
                    continue;
                }
                defs.push(client::tool_def(tool));
            }
            session.tools = Some(defs);
        }
        session.tools.as_ref().ok_or(McpError::ToolChanged)
    }

    fn redact(&self, server_id: &str, text: &str) -> String {
        let mut text = (self.deps.redact)(text);
        if let Some(s) = lock(&self.servers).get(server_id) {
            for secret in &s.secrets {
                text = text.replace(secret.as_str(), "[redacted]");
            }
        }
        text
    }

    fn log(&self, server_id: &str, stream: &str, agent_id: Option<&str>, text: &str) {
        let line = self.record(server_id, stream, agent_id, text);
        self.emit_log(server_id, vec![line]);
    }

    /// Redacts, cuts and keeps one line in the ring.
    fn record(
        &self,
        server_id: &str,
        stream: &str,
        agent_id: Option<&str>,
        text: &str,
    ) -> McpLogLine {
        let text = log::cut_line(self.redact(server_id, text));
        lock(&self.servers)
            .entry(server_id.to_owned())
            .or_default()
            .log
            .push(stream, agent_id, (self.deps.now)(), text)
    }

    fn emit_log(&self, server_id: &str, lines: Vec<McpLogLine>) {
        if !lines.is_empty() {
            (self.deps.events)(EventData::McpLog(McpLogBatch {
                server_id: server_id.to_owned(),
                lines,
            }));
        }
    }

    fn set_state(
        &self,
        server_id: &str,
        state: McpState,
        attempt: Option<u32>,
        last_error: Option<ApiError>,
    ) {
        {
            let mut servers = lock(&self.servers);
            let s = servers.entry(server_id.to_owned()).or_default();
            s.state = Some(state);
            s.attempt = attempt;
            if last_error.is_some() || state == McpState::Running {
                s.last_error = last_error.clone();
            }
        }
        (self.deps.events)(EventData::McpStatus(McpStatusChange {
            server_id: server_id.to_owned(),
            state,
            attempt,
            last_error,
        }));
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn cut(mut s: String, max: usize) -> (String, bool) {
    if s.len() <= max {
        return (s, false);
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    let dropped = s.len() - end;
    s.truncate(end);
    s.push_str(&format!("\n[... {dropped} bytes cut]"));
    (s, true)
}

/// Stops sessions idle longer than the limit, until the manager is dropped.
async fn reaper(inner: Weak<Inner>, tick: Duration) {
    loop {
        tokio::time::sleep(tick).await;
        let Some(inner) = inner.upgrade() else { return };
        let slots: Vec<_> = lock(&inner.sessions)
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for ((server_id, agent_id), slot) in slots {
            if lock(&inner.pinned).contains(&server_id) {
                continue;
            }
            // A busy slot is in use: not idle.
            let Ok(mut guard) = slot.try_lock() else {
                continue;
            };
            if guard
                .as_ref()
                .is_some_and(|s| s.last_used.elapsed() >= inner.deps.limits.idle)
            {
                *guard = None;
                drop(guard); // else this very slot counts as busy, so alive, below
                let agent = (!agent_id.is_empty()).then_some(agent_id.as_str());
                inner.log(&server_id, "app", agent, "stopped after idle time");
                let alive = lock(&inner.sessions)
                    .iter()
                    .any(|(k, v)| k.0 == server_id && v.try_lock().map_or(true, |g| g.is_some()));
                if !alive {
                    inner.set_state(&server_id, McpState::Stopped, None, None);
                }
            }
        }
    }
}

/// How long stderr lines gather before one `mcp.log` event (plan §4).
const LOG_BATCH: Duration = Duration::from_millis(100);

/// The process's stderr into the server's log, redacted and cut per line, in
/// batches of up to [`LOG_BATCH`].
async fn stderr_pump(
    inner: Weak<Inner>,
    server_id: String,
    agent_id: Option<String>,
    stderr: impl tokio::io::AsyncRead + Unpin,
) {
    let mut lines = log::Lines::new(stderr);
    let mut batch = Vec::new();
    let mut deadline: Option<tokio::time::Instant> = None;
    loop {
        // `Lines::next` keeps its state across a cancelled read.
        let next = match deadline {
            Some(d) => match tokio::time::timeout_at(d, lines.next()).await {
                Ok(next) => next,
                Err(_) => {
                    let Some(inner) = inner.upgrade() else { return };
                    inner.emit_log(&server_id, std::mem::take(&mut batch));
                    deadline = None;
                    continue;
                }
            },
            None => lines.next().await,
        };
        let Some(inner) = inner.upgrade() else { return };
        match next {
            Some(line) => {
                batch.push(inner.record(&server_id, "stderr", agent_id.as_deref(), &line));
                deadline.get_or_insert_with(|| tokio::time::Instant::now() + LOG_BATCH);
            }
            None => {
                inner.emit_log(&server_id, batch);
                return;
            }
        }
    }
}
