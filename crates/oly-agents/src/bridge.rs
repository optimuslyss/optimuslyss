//! The app's MCP server for the agent CLIs, on loopback (m3-plano §5, A-18, A-27).
//!
//! One listener per app on `127.0.0.1:<random port>`, served by `hyper` with
//! the stateless Streamable HTTP transport of `rmcp`. Every CLI session gets
//! its own token (32 random bytes): the token picks the [`BridgeHost`] that
//! answers, so it carries the agent, the task and the principal, never a
//! parameter the CLI sends. A request without a known token, with another
//! `Host` or with an `Origin` gets 401 and no body. Dropping the
//! [`BridgeSession`] forgets the token.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures_util::future::BoxFuture;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty};
use hyper::body::Incoming;
use hyper::header::{AUTHORIZATION, HOST, ORIGIN};
use hyper::{Request, Response, StatusCode};
use oly_providers::{ToolCall, ToolSpec};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::tools::ToolOutput;

/// Largest request body (A-17 limits, as for the MCP client).
pub const MAX_BODY: usize = 4 * 1024 * 1024;
/// Connections served at once; more wait for a free slot.
pub const MAX_CONNECTIONS: usize = 32;
/// Path of the MCP endpoint.
pub const PATH: &str = "/mcp";
/// Name the CLIs see the server under (`mcp__oly__<tool>` in Claude).
pub const SERVER_NAME: &str = "oly";

/// What answers one CLI session: the agent's tools, run by the core with the
/// same policy, approvals and audit as the native runtime.
pub trait BridgeHost: Send + Sync + 'static {
    fn specs(&self) -> Vec<ToolSpec>;
    /// Never fails: a refusal is an output with `is_error`.
    fn call(&self, call: ToolCall) -> BoxFuture<'_, ToolOutput>;
}

type Sessions = Arc<Mutex<HashMap<[u8; 32], Arc<dyn BridgeHost>>>>;

/// The listener. Stops when dropped.
pub struct Bridge {
    port: u16,
    sessions: Sessions,
    stop: CancellationToken,
}

/// A token the CLI sends as `Authorization: Bearer <token>`; forgotten on drop.
pub struct BridgeSession {
    token: String,
    key: [u8; 32],
    sessions: Sessions,
}

impl BridgeSession {
    /// Goes to the CLI only through an environment variable, never argv (A-27).
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl Drop for BridgeSession {
    fn drop(&mut self) {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn key_of(token: &str) -> [u8; 32] {
    // The map is keyed by the token's hash: a lookup never compares the secret
    // itself byte by byte, so its timing tells nothing about the token.
    Sha256::digest(token.as_bytes()).into()
}

impl Bridge {
    /// Binds `127.0.0.1:0` and serves until dropped.
    pub async fn start() -> std::io::Result<Bridge> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).await?;
        let port = listener.local_addr()?.port();
        let sessions: Sessions = Arc::default();
        let stop = CancellationToken::new();
        tokio::spawn(serve(listener, port, sessions.clone(), stop.clone()));
        Ok(Bridge {
            port,
            sessions,
            stop,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// `http://127.0.0.1:<port>/mcp`, for the CLI's MCP configuration.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}{PATH}", self.port)
    }

    /// A new session answered by `host`.
    pub fn open(&self, host: Arc<dyn BridgeHost>) -> BridgeSession {
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).expect("OS random source");
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let key = key_of(&token);
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, host);
        BridgeSession {
            token,
            key,
            sessions: self.sessions.clone(),
        }
    }
}

async fn serve(listener: TcpListener, port: u16, sessions: Sessions, stop: CancellationToken) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let permit = tokio::select! {
            _ = stop.cancelled() => return,
            p = slots.clone().acquire_owned() => match p { Ok(p) => p, Err(_) => return },
        };
        let stream = tokio::select! {
            _ = stop.cancelled() => return,
            r = listener.accept() => match r {
                Ok((s, _)) => s,
                Err(_) => continue,
            },
        };
        let (sessions, stop) = (sessions.clone(), stop.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let svc = hyper::service::service_fn(move |req| handle(req, port, sessions.clone()));
            let conn = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), svc);
            tokio::select! {
                _ = stop.cancelled() => {}
                _ = conn => {}
            }
        });
    }
}

fn refuse(status: StatusCode) -> Response<BoxBody<Bytes, Infallible>> {
    let mut r = Response::new(Empty::<Bytes>::new().boxed());
    *r.status_mut() = status;
    r
}

/// Checks `Host`, `Origin` and the token; then hands the request to `rmcp`.
async fn handle(
    req: Request<Incoming>,
    port: u16,
    sessions: Sessions,
) -> Result<Response<BoxBody<Bytes, Infallible>>, Infallible> {
    let host_ok = req
        .headers()
        .get(HOST)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| h == format!("127.0.0.1:{port}"));
    if !host_ok || req.headers().contains_key(ORIGIN) {
        return Ok(refuse(StatusCode::UNAUTHORIZED));
    }
    let host = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .and_then(|t| {
            sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key_of(t))
                .cloned()
        });
    let Some(host) = host else {
        return Ok(refuse(StatusCode::UNAUTHORIZED));
    };
    if req.uri().path() != PATH {
        return Ok(refuse(StatusCode::NOT_FOUND));
    }
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(MAX_BODY)
        .with_allowed_hosts([format!("127.0.0.1:{port}")])
        .enforce_origin_validation();
    let svc = StreamableHttpService::new(
        move || Ok(Handler { host: host.clone() }),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    Ok(svc.handle(req).await)
}

struct Handler {
    host: Arc<dyn BridgeHost>,
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let tools = self
            .host
            .specs()
            .into_iter()
            .map(|s| {
                let schema = match s.input_schema {
                    serde_json::Value::Object(o) => o,
                    _ => serde_json::Map::new(),
                };
                Tool::new(s.name, s.description, Arc::new(schema))
            })
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let call = ToolCall {
            id: format!("bridge_{}", uuid_like()),
            name: request.name.to_string(),
            input: Ok(serde_json::Value::Object(
                request.arguments.unwrap_or_default(),
            )),
            state: None,
        };
        let out = self.host.call(call).await;
        let content = vec![ContentBlock::text(out.text)];
        Ok(if out.is_error {
            CallToolResult::error(content)
        } else {
            CallToolResult::success(content)
        }
        .into())
    }
}

fn uuid_like() -> String {
    let mut raw = [0u8; 8];
    getrandom::fill(&mut raw).expect("OS random source");
    raw.iter().map(|b| format!("{b:02x}")).collect()
}
