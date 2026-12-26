//! The loopback MCP bridge (m3-plano §5, A-18, A-27): who gets in, and a whole
//! MCP exchange answered by the session's host.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::future::BoxFuture;
use oly_agents::bridge::{Bridge, BridgeHost};
use oly_agents::tools::{Provenance, StepInfo, ToolOutput};
use oly_providers::{ToolCall, ToolSpec};
use serde_json::{Value, json};

struct Echo {
    calls: AtomicUsize,
}

impl BridgeHost for Echo {
    fn specs(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "memory_find".into(),
            description: "Find a memory".into(),
            input_schema: json!({"type": "object", "properties": {"q": {"type": "string"}}}),
        }]
    }

    fn call(&self, call: ToolCall) -> BoxFuture<'_, ToolOutput> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            ToolOutput {
                text: format!("{}:{}", call.name, call.input.unwrap()["q"]),
                is_error: false,
                provenance: Provenance::Memory,
                taints: false,
                info: StepInfo::default(),
            }
        })
    }
}

async fn post(
    url: &str,
    host: &str,
    token: Option<&str>,
    origin: Option<&str>,
    body: Value,
) -> (u16, String) {
    let client = reqwest::Client::new();
    let mut req = client
        .post(url)
        .header("host", host)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .body(body.to_string());
    if let Some(t) = token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    if let Some(o) = origin {
        req = req.header("origin", o);
    }
    let r = req.send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

/// The JSON-RPC result, whether it came as JSON or as one SSE event.
fn result(body: &str) -> Value {
    let json = body
        .lines()
        .find_map(|l| l.strip_prefix("data: "))
        .unwrap_or(body);
    serde_json::from_str::<Value>(json).unwrap()["result"].clone()
}

fn init() -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "1"}}})
}

#[tokio::test]
async fn only_a_known_token_on_the_exact_host_gets_in() {
    let bridge = Bridge::start().await.unwrap();
    let host = Arc::new(Echo {
        calls: AtomicUsize::new(0),
    });
    let session = bridge.open(host.clone());
    let url = bridge.url();
    let h = format!("127.0.0.1:{}", bridge.port());
    assert_eq!(post(&url, &h, None, None, init()).await.0, 401);
    assert_eq!(post(&url, &h, Some("nope"), None, init()).await.0, 401);
    assert_eq!(
        post(&url, "localhost", Some(session.token()), None, init())
            .await
            .0,
        401
    );
    let page = Some("http://evil.example");
    assert_eq!(
        post(&url, &h, Some(session.token()), page, init()).await.0,
        401
    );
    let (status, body) = post(&url, &h, Some(session.token()), None, init()).await;
    assert_eq!(status, 200, "{body}");
    assert!(result(&body)["capabilities"]["tools"].is_object());
    // The token dies with its session.
    let token = session.token().to_owned();
    drop(session);
    assert_eq!(post(&url, &h, Some(&token), None, init()).await.0, 401);
    assert_eq!(host.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn tools_are_listed_and_called_through_the_host() {
    let bridge = Bridge::start().await.unwrap();
    let host = Arc::new(Echo {
        calls: AtomicUsize::new(0),
    });
    let session = bridge.open(host.clone());
    let (url, h, t) = (
        bridge.url(),
        format!("127.0.0.1:{}", bridge.port()),
        session.token().to_owned(),
    );
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    let (status, body) = post(&url, &h, Some(&t), None, list).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(result(&body)["tools"][0]["name"], "memory_find");
    let call = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "memory_find", "arguments": {"q": "x"}}});
    let (status, body) = post(&url, &h, Some(&t), None, call).await;
    assert_eq!(status, 200, "{body}");
    let r = result(&body);
    assert_eq!(r["content"][0]["text"], "memory_find:\"x\"");
    assert_eq!(r["isError"], false);
    assert_eq!(host.calls.load(Ordering::SeqCst), 1);
}
