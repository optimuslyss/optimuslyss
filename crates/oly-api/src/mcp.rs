//! MCP servers (EST-05; M2 plan §6). One registry; one process per agent and
//! server (D-10), started on demand and stopped after 10 minutes idle.

use oly_domain::events::McpLogLine;
use oly_domain::policy::{IsolationStatus, McpState};
use serde::{Deserialize, Serialize};
use specta::Type;

use oly_core::mcp::{ServerInput, ServerView};

use crate::{ApiError, CallContext, Empty};

#[cfg(test)]
pub(crate) const PENDING: &[&str] = &[];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    /// A program on this computer, under the same sandbox as `shell_run` (A-13).
    Stdio,
    /// Streamable HTTP; `https`, or `http` only on loopback.
    Http,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum McpStartMode {
    /// When an agent needs it; stops after 10 minutes without use (default).
    OnDemand,
    /// One process per agent using it, at app start (costs memory per agent).
    Always,
}

/// A stored secret shown by name only (`••••` + last 4).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SecretName {
    pub name: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct McpServer {
    pub id: String,
    /// `^[a-zA-Z0-9_-]{1,40}$`, unique; tools reach the model as `mcp__<name>__<tool>`.
    pub name: String,
    pub transport: McpTransport,
    /// Stdio: the program, without arguments.
    pub command: Option<String>,
    pub args: Vec<String>,
    /// HTTP: scheme, host and path only (never the query).
    pub url: Option<String>,
    pub env: Vec<SecretName>,
    pub headers: Vec<SecretName>,
    pub start: McpStartMode,
    /// Stdio processes get TCP 443 only when this is on (A-13).
    pub uses_network: bool,
    /// Worst state of its processes, or the remote check.
    pub state: McpState,
    pub attempt: Option<u32>,
    pub last_error: Option<crate::ApiError>,
    /// Running processes (one per agent, plus the probe).
    pub processes: u32,
    /// Summed resident memory of its processes (shown apart, SRS §12.2).
    pub memory_mb: Option<u32>,
    /// Last known tool list.
    pub tools_count: Option<u32>,
    pub tools_listed_at: Option<String>,
    pub agent_ids: Vec<String>,
    /// Stdio only.
    pub isolation: Option<IsolationStatus>,
    /// `unpinned_package` (`npx`/`uvx`/`pipx run` without a version, A-13).
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct McpServerList {
    pub servers: Vec<McpServer>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct McpServerRef {
    pub server_id: String,
}

/// Every value is a secret: encrypted with the server's command or URL in the
/// AAD (A-14), passed to the process only in its environment or as an HTTP
/// header, never in `args` nor in a query. `Debug` never shows `value`
/// (same rule as `AddApiKeyParams`).
#[derive(Clone, Serialize, Deserialize, Type)]
pub struct SecretEntry {
    pub name: String,
    pub value: String,
}

impl std::fmt::Debug for SecretEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretEntry")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// `value: None` keeps the stored one. Changing the command, the arguments or
/// the URL requires every value again (they are bound to it, A-14).
#[derive(Clone, Serialize, Deserialize, Type)]
pub struct SecretPatch {
    pub name: String,
    pub value: Option<String>,
}

impl std::fmt::Debug for SecretPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretPatch")
            .field("name", &self.name)
            .field("replaces", &self.value.is_some())
            .finish_non_exhaustive()
    }
}

/// ★: the native dialog shows the whole command line or the URL. Stdio: saves,
/// then starts the probe. HTTP: tests first and saves only if it answers.
#[derive(Clone, Serialize, Deserialize, Type)]
pub struct McpAddParams {
    pub name: String,
    pub transport: McpTransport,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub env: Vec<SecretEntry>,
    pub headers: Vec<SecretEntry>,
    pub start: McpStartMode,
    pub uses_network: bool,
}

/// Secret values out; names and the rest are not secrets.
impl std::fmt::Debug for McpAddParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpAddParams")
            .field("name", &self.name)
            .field("transport", &self.transport)
            .field("command", &self.command)
            .field("url_set", &self.url.is_some())
            .field("env", &self.env)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

/// ★ when the command, arguments, URL, environment or headers change. Saving
/// restarts the running processes.
#[derive(Clone, Serialize, Deserialize, Type)]
pub struct McpUpdateParams {
    pub server_id: String,
    pub name: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub env: Vec<SecretPatch>,
    pub headers: Vec<SecretPatch>,
    pub start: McpStartMode,
    pub uses_network: bool,
}

impl std::fmt::Debug for McpUpdateParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpUpdateParams")
            .field("server_id", &self.server_id)
            .field("name", &self.name)
            .field("command", &self.command)
            .field("url_set", &self.url.is_some())
            .field("env", &self.env)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct McpLogsParams {
    pub server_id: String,
    /// Lines before this `seq`; `None` for the newest.
    pub before_seq: Option<u32>,
    /// Default 200, max 1,000 (the ring keeps 1,000 lines and at most 256 KiB).
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct McpLogPage {
    /// Oldest first.
    pub lines: Vec<McpLogLine>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct McpTool {
    /// Name on the server (the model sees `mcp__<server>__<name>`).
    pub name: String,
    /// Untrusted text from the server, at most 2 KiB; show as plain text.
    pub description: String,
    /// The server's own hints (untrusted, display only: "⚠ escreve").
    pub writes: bool,
    pub destructive: bool,
    /// SHA-256 of the definition (name, description, input schema, hints) as
    /// listed. Allowing the tool for an agent sends it back (A-16).
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct McpToolList {
    pub server_id: String,
    /// Last known list; empty if never listed.
    pub tools: Vec<McpTool>,
    pub listed_at: Option<String>,
}

/// `mcp.list`.
pub async fn mcp_list(ctx: &CallContext, _p: Empty) -> Result<McpServerList, ApiError> {
    let servers = ctx.core.mcp_list().await?;
    Ok(McpServerList {
        servers: servers.into_iter().map(server).collect(),
    })
}

/// `mcp.add` ★.
pub async fn mcp_add(ctx: &CallContext, p: McpAddParams) -> Result<McpServer, ApiError> {
    let input = ServerInput {
        name: p.name,
        transport: transport_name(p.transport).into(),
        command: p.command,
        args: p.args,
        url: p.url,
        env: p.env.into_iter().map(|e| (e.name, Some(e.value))).collect(),
        headers: p
            .headers
            .into_iter()
            .map(|e| (e.name, Some(e.value)))
            .collect(),
        start_mode: start_name(p.start).into(),
        uses_network: p.uses_network,
    };
    ctx.core.mcp_add(input).await.map(server)
}

/// `mcp.update` ★ when the command line, URL or a secret changes.
pub async fn mcp_update(ctx: &CallContext, p: McpUpdateParams) -> Result<McpServer, ApiError> {
    let current = ctx.core.mcp_get(&p.server_id).await?;
    let input = ServerInput {
        name: p.name,
        transport: current.row.server.transport.clone(),
        command: p.command,
        args: p.args,
        url: p.url,
        env: p.env.into_iter().map(|e| (e.name, e.value)).collect(),
        headers: p.headers.into_iter().map(|e| (e.name, e.value)).collect(),
        start_mode: start_name(p.start).into(),
        uses_network: p.uses_network,
    };
    ctx.core.mcp_update(&p.server_id, input).await.map(server)
}

/// `mcp.remove`.
pub async fn mcp_remove(ctx: &CallContext, p: McpServerRef) -> Result<Empty, ApiError> {
    ctx.core.mcp_remove(&p.server_id).await?;
    Ok(Empty {})
}

/// `mcp.start`: the probe of the MCP screen ("Iniciar de novo" too).
pub async fn mcp_start(ctx: &CallContext, p: McpServerRef) -> Result<McpServer, ApiError> {
    // A failure is the server's state and log, not the command's.
    let _ = ctx.core.mcp_probe(&p.server_id).await;
    ctx.core.mcp_get(&p.server_id).await.map(server)
}

/// `mcp.stop`.
pub async fn mcp_stop(ctx: &CallContext, p: McpServerRef) -> Result<McpServer, ApiError> {
    ctx.core.mcp_stop(&p.server_id).await.map(server)
}

/// `mcp.logs`.
pub async fn mcp_logs(ctx: &CallContext, p: McpLogsParams) -> Result<McpLogPage, ApiError> {
    let (lines, has_more) = ctx
        .core
        .mcp_logs(&p.server_id, p.before_seq, p.limit.unwrap_or(200));
    Ok(McpLogPage { lines, has_more })
}

/// `mcp.tools`.
pub async fn mcp_tools(ctx: &CallContext, p: McpServerRef) -> Result<McpToolList, ApiError> {
    let (tools, listed_at) = ctx.core.mcp_tools(&p.server_id).await?;
    Ok(McpToolList {
        server_id: p.server_id,
        tools: tools
            .into_iter()
            .map(|t| McpTool {
                description: oly_core::mcp::description_shown(&t),
                name: t.name,
                writes: t.writes,
                destructive: t.destructive,
                sha256: t.sha256,
            })
            .collect(),
        listed_at,
    })
}

fn transport_name(t: McpTransport) -> &'static str {
    match t {
        McpTransport::Stdio => "stdio",
        McpTransport::Http => "http",
    }
}

fn start_name(s: McpStartMode) -> &'static str {
    match s {
        McpStartMode::OnDemand => "on_demand",
        McpStartMode::Always => "always",
    }
}

fn server(v: ServerView) -> McpServer {
    let s = &v.row.server;
    let names = |list: Vec<(String, String)>| {
        list.into_iter()
            .map(|(name, fingerprint)| SecretName { name, fingerprint })
            .collect()
    };
    let stdio = s.transport != "http";
    McpServer {
        id: v.row.id.clone(),
        name: s.name.clone(),
        transport: if stdio {
            McpTransport::Stdio
        } else {
            McpTransport::Http
        },
        command: s.command.clone(),
        args: s.args.clone(),
        url: s.url.clone(),
        env: names(v.env),
        headers: names(v.headers),
        start: if s.start_mode == "always" {
            McpStartMode::Always
        } else {
            McpStartMode::OnDemand
        },
        uses_network: s.uses_network,
        state: v.status.state,
        attempt: v.status.attempt,
        last_error: v.status.last_error,
        processes: v.processes,
        memory_mb: v.memory_mb,
        tools_count: v.tools_count,
        tools_listed_at: v.row.tools_listed_at.clone(),
        agent_ids: v.agent_ids,
        isolation: v.isolation,
        warnings: oly_core::mcp::warnings(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_secret_values() {
        let secret = "canary-mcp-secret";
        let entry = SecretEntry {
            name: "GITHUB_TOKEN".into(),
            value: secret.into(),
        };
        let add = McpAddParams {
            name: "github".into(),
            transport: McpTransport::Http,
            command: None,
            args: vec![],
            url: Some(format!("https://example.com/mcp?k={secret}")),
            env: vec![entry.clone()],
            headers: vec![entry],
            start: McpStartMode::OnDemand,
            uses_network: true,
        };
        let patch = SecretPatch {
            name: "Authorization".into(),
            value: Some(secret.into()),
        };
        let update = McpUpdateParams {
            server_id: "mcp_1".into(),
            name: "github".into(),
            command: None,
            args: vec![],
            url: None,
            env: vec![patch.clone()],
            headers: vec![patch],
            start: McpStartMode::OnDemand,
            uses_network: true,
        };
        let out = format!("{add:?} {update:?}");
        assert!(!out.contains(secret), "{out}");
        assert!(out.contains("GITHUB_TOKEN") && out.contains("Authorization"));
    }
}
