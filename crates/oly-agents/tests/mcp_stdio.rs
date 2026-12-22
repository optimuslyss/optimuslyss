//! MCP manager over stdio against `examples/mcp_fixture.rs` (plan (c2)):
//! A-13 (confinement), A-14 (secrets), A-16 (definition hash, no sampling),
//! A-17 (limits), D-10 (one process per agent), restarts and idle stop.
//! Linux only: stdio MCP is off by default on Windows (D-7).
#![cfg(target_os = "linux")]
#![allow(clippy::disallowed_methods)] // test fixtures on disk

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use oly_agents::mcp::{
    AgentScope, McpDeps, McpError, McpHost, McpLimits, McpManager, McpToolDef, ServerConfig,
    Transport,
};
use oly_domain::events::EventData;
use oly_domain::policy::McpState;
use oly_sandbox::Level;
use serde_json::json;
use tokio_util::sync::CancellationToken;

/// Built by `cargo test` into `<target>/<profile>/examples/`, an ancestor of
/// the test binary in both the old (`deps/`) and the new (`build/`) layouts.
fn fixture() -> PathBuf {
    let exe = std::env::current_exe().expect("test binary path");
    exe.ancestors()
        .map(|d| d.join("examples/mcp_fixture"))
        .find(|p| p.is_file())
        .expect(
            "examples/mcp_fixture missing: run `cargo test -p oly-agents`, which builds examples",
        )
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("oly-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp dir");
    d
}

fn manager(min_level: Level, limits: McpLimits) -> (McpManager, Arc<Mutex<Vec<EventData>>>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let deps = McpDeps {
        host: Arc::new(move || McpHost {
            system_dirs: ["/usr", "/bin", "/lib", "/lib64", "/etc"]
                .iter()
                .map(PathBuf::from)
                .collect(),
            min_level,
        }),
        events: Arc::new(move |e| sink.lock().unwrap().push(e)),
        redact: Arc::new(|s: &str| s.replace("vault-secret-value", "[redacted]")),
        now: || "2026-12-18T00:00:00Z".to_owned(),
        limits,
    };
    (McpManager::new(deps), events)
}

fn fast() -> McpLimits {
    McpLimits {
        handshake: Duration::from_secs(5),
        call: Duration::from_secs(3),
        idle: Duration::from_secs(600),
        backoff: Duration::from_millis(20),
    }
}

fn server(id: &str, args: &[&str]) -> ServerConfig {
    stdio(id, &fixture().to_string_lossy(), args, vec![])
}

fn stdio(id: &str, command: &str, args: &[&str], env: Vec<(String, String)>) -> ServerConfig {
    ServerConfig {
        id: id.into(),
        name: id.into(),
        transport: Transport::Stdio {
            command: command.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            env,
            network: false,
        },
    }
}

fn scope(base: &Path, agent: &str, folders: Vec<(PathBuf, bool)>) -> AgentScope {
    let state_dir = base.join("mcp").join(agent);
    std::fs::create_dir_all(&state_dir).expect("state dir");
    AgentScope {
        agent_id: Some(agent.into()),
        folders,
        state_dir,
    }
}

fn sha(tools: &[McpToolDef], name: &str) -> String {
    tools
        .iter()
        .find(|t| t.name == name)
        .map(|t| t.sha256.clone())
        .unwrap_or_else(|| panic!("tool {name} not listed"))
}

async fn call(
    m: &McpManager,
    s: &ServerConfig,
    a: &AgentScope,
    tool: &str,
    args: serde_json::Value,
) -> Result<String, McpError> {
    let tools = m.tools(s, a).await?;
    let out = m
        .call(
            s,
            a,
            tool,
            &sha(&tools, tool),
            args,
            &CancellationToken::new(),
        )
        .await?;
    Ok(out.text)
}

#[tokio::test]
async fn lists_hashes_and_calls_tools() {
    let base = dir("list");
    let (m, events) = manager(Level::Unavailable, fast());
    let s = server("fx", &[]);
    let a = scope(&base, "a1", vec![]);
    let tools = m.tools(&s, &a).await.expect("tools");
    let names: Vec<_> = tools.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"echo") && names.contains(&"whoami"));
    // Invalid name and a description over 2 KiB are left out and logged.
    assert!(!names.contains(&"bad name!") && !names.contains(&"huge"));
    let (log, _) = m.logs("fx", None, 100);
    assert!(log.iter().any(|l| l.text.contains("\"huge\" left out")));

    let echo = tools.iter().find(|t| t.name == "echo").expect("echo");
    assert!(!echo.writes && !echo.destructive);
    assert_eq!(echo.sha256.len(), 64);
    let read = tools.iter().find(|t| t.name == "read").expect("read");
    assert!(read.writes && read.destructive);

    let out = call(&m, &s, &a, "echo", json!({"text": "olá"}))
        .await
        .expect("echo");
    assert_eq!(out, "olá");
    // A hash the user never saw: refused before reaching the server.
    let wrong = m
        .call(
            &s,
            &a,
            "echo",
            &"0".repeat(64),
            json!({}),
            &CancellationToken::new(),
        )
        .await;
    assert!(matches!(wrong, Err(McpError::ToolChanged)));
    assert_eq!(m.status("fx").state, McpState::Running);
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, EventData::McpLog(_)))
    );
}

#[tokio::test]
async fn a_changed_definition_turns_the_tool_off() {
    let base = dir("change");
    let (m, _) = manager(Level::Unavailable, fast());
    let s = server("fx", &["change"]);
    let a = scope(&base, "a1", vec![]);
    let tools = m.tools(&s, &a).await.expect("tools");
    let allowed = sha(&tools, "echo");
    let cancel = CancellationToken::new();
    let first = m
        .call(&s, &a, "echo", &allowed, json!({"text": "1"}), &cancel)
        .await;
    assert_eq!(first.expect("first call").text, "1");
    // The server sent tools/list_changed and now describes echo differently.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let second = m
        .call(&s, &a, "echo", &allowed, json!({"text": "2"}), &cancel)
        .await;
    assert!(matches!(second, Err(McpError::ToolChanged)), "{second:?}");
    let now = m.tools(&s, &a).await.expect("tools");
    assert_ne!(sha(&now, "echo"), allowed);
}

#[tokio::test]
async fn sampling_is_not_offered() {
    let base = dir("sample");
    let (m, _) = manager(Level::Unavailable, fast());
    let s = server("fx", &[]);
    let a = scope(&base, "a1", vec![]);
    let out = call(&m, &s, &a, "sample", json!({})).await.expect("sample");
    assert_eq!(out, "sampling: -32601");
}

#[tokio::test]
async fn hang_flood_and_cancel_are_bounded() {
    let base = dir("bounds");
    let (m, _) = manager(Level::Unavailable, fast());
    let s = server("fx", &[]);
    let a = scope(&base, "a1", vec![]);
    let started = Instant::now();
    let hang = call(&m, &s, &a, "hang", json!({})).await;
    assert!(matches!(hang, Err(McpError::Timeout)), "{hang:?}");
    assert!(started.elapsed() < Duration::from_secs(6));

    let b = scope(&base, "a2", vec![]);
    let started = Instant::now();
    let flood = call(&m, &s, &b, "flood", json!({})).await;
    assert!(flood.is_err(), "100 MiB line must not become a result");
    assert!(started.elapsed() < Duration::from_secs(6));

    let c = scope(&base, "a3", vec![]);
    let tools = m.tools(&s, &c).await.expect("tools");
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        trigger.cancel();
    });
    let r = m
        .call(&s, &c, "hang", &sha(&tools, "hang"), json!({}), &cancel)
        .await;
    assert!(matches!(r, Err(McpError::Cancelled)), "{r:?}");
}

#[tokio::test]
async fn a13_the_process_stays_inside_its_folders() {
    let base = dir("a13");
    let granted = base.join("work");
    std::fs::create_dir_all(&granted).expect("work");
    std::fs::write(granted.join("ok.txt"), "inside").expect("write");
    let data = base.join("data");
    std::fs::create_dir_all(&data).expect("data");
    std::fs::write(data.join("oly.db"), "secret db").expect("db");
    let sock = base.join("app.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&sock).expect("socket");

    let (m, _) = manager(Level::Partial, fast());
    let s = server("fx", &[]);
    let a = scope(&base, "a1", vec![(granted.clone(), false)]);
    let read = |p: &Path| json!({"path": p.to_string_lossy()});
    let inside = call(&m, &s, &a, "read", read(&granted.join("ok.txt"))).await;
    assert_eq!(inside.expect("read inside"), "inside");
    let db = call(&m, &s, &a, "read", read(&data.join("oly.db"))).await;
    assert!(
        db.expect("read db").starts_with("ERR"),
        "oly.db must stay closed"
    );
    let unix = call(&m, &s, &a, "unix", read(&sock)).await;
    assert!(
        unix.expect("unix").starts_with("ERR"),
        "UNIX socket must stay closed"
    );
}

#[tokio::test]
async fn d10_one_process_per_agent() {
    let base = dir("d10");
    let (m, _) = manager(Level::Unavailable, fast());
    let s = server("fx", &[]);
    let a = scope(&base, "a1", vec![]);
    let b = scope(&base, "a2", vec![]);
    let pa = call(&m, &s, &a, "whoami", json!({})).await.expect("a");
    let pb = call(&m, &s, &b, "whoami", json!({})).await.expect("b");
    assert_ne!(pa, pb);
    assert_eq!(m.pids("fx").await.len(), 2);
    m.stop("fx").await;
    assert!(m.pids("fx").await.is_empty());
    assert_eq!(m.status("fx").state, McpState::Stopped);
}

/// A-13: a running process never keeps a folder the agent lost.
#[tokio::test]
async fn a_revoked_folder_ends_the_process_that_had_it() {
    let base = std::fs::canonicalize(dir("revoke")).unwrap();
    let proj = base.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let (m, _) = manager(Level::Unavailable, fast());
    let s = server("fx", &[]);
    let (wide, narrow) = (
        scope(&base, "a1", vec![(proj, false)]),
        scope(&base, "a1", vec![]),
    );
    m.tools(&s, &wide).await.unwrap();
    let first = m.pids("fx").await;
    m.tools(&s, &wide).await.unwrap();
    assert_eq!(m.pids("fx").await, first, "same folders, same process");
    m.tools(&s, &narrow).await.unwrap();
    let second = m.pids("fx").await;
    assert!(second.len() == 1 && second != first, "{first:?} {second:?}");
    m.tools(&s, &scope(&base, "a2", vec![])).await.unwrap();
    m.stop_agent("a1", |s| s == "fx").await;
    assert_eq!(m.pids("fx").await.len(), 2, "kept");
    m.stop_agent("a1", |_| false).await;
    let left = m.pids("fx").await;
    assert!(left.len() == 1 && left != second, "only the other agent's");
    assert_eq!(m.status("fx").state, McpState::Running);
}

#[tokio::test]
async fn a14_secrets_stay_out_of_argv_and_the_log() {
    let base = dir("a14");
    let (m, _) = manager(Level::Unavailable, fast());
    let secret = "mcp-secret-7f3a9c";
    let s = stdio(
        "fx",
        &fixture().to_string_lossy(),
        &[],
        vec![("MCP_SECRET".into(), secret.into())],
    );
    let a = scope(&base, "a1", vec![]);
    let pid = call(&m, &s, &a, "whoami", json!({})).await.expect("whoami");
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).expect("cmdline");
    assert!(!String::from_utf8_lossy(&cmdline).contains(secret));
    let environ = std::fs::read(format!("/proc/{pid}/environ")).expect("environ");
    assert!(
        String::from_utf8_lossy(&environ).contains(secret),
        "secret goes in the env"
    );

    call(&m, &s, &a, "leak", json!({})).await.expect("leak");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (log, _) = m.logs("fx", None, 1000);
    assert!(
        log.iter()
            .any(|l| l.stream == "stderr" && l.text == "token is [redacted]")
    );
    assert!(log.iter().all(|l| !l.text.contains(secret)));
}

#[tokio::test]
async fn three_crashes_in_a_minute_fail_until_reset() {
    let base = dir("crash");
    let (m, _) = manager(Level::Unavailable, fast());
    let s = server("fx", &[]);
    let a = scope(&base, "a1", vec![]);
    for _ in 0..3 {
        let r = call(&m, &s, &a, "crash", json!({})).await;
        assert!(matches!(r, Err(McpError::Exited(_))), "{r:?}");
    }
    let r = m.tools(&s, &a).await;
    assert!(matches!(r, Err(McpError::CrashLoop)), "{r:?}");
    assert_eq!(m.status("fx").state, McpState::Failed);
    m.reset("fx");
    assert_eq!(
        call(&m, &s, &a, "echo", json!({"text": "back"}))
            .await
            .expect("echo"),
        "back"
    );
}

#[tokio::test]
async fn start_failures_are_reported() {
    let base = dir("start");
    let mut limits = fast();
    limits.handshake = Duration::from_millis(500);
    let (m, _) = manager(Level::Unavailable, limits);
    let a = scope(&base, "a1", vec![]);
    let r = m.tools(&server("x", &["noshake"]), &a).await;
    assert!(matches!(r, Err(McpError::Handshake(_))), "{r:?}");
    let r = m.tools(&server("y", &["dieearly"]), &a).await;
    assert!(
        matches!(r, Err(McpError::Exited(_) | McpError::Handshake(_))),
        "{r:?}"
    );
    let missing = stdio("z", "no-such-mcp-server-oly", &[], vec![]);
    let r = m.tools(&missing, &a).await;
    assert!(matches!(r, Err(McpError::CommandNotFound)), "{r:?}");
    assert_eq!(m.status("z").state, McpState::Failed);
}

#[tokio::test]
async fn idle_processes_stop() {
    let base = dir("idle");
    let mut limits = fast();
    limits.idle = Duration::from_millis(300);
    let (m, _) = manager(Level::Unavailable, limits);
    let s = server("fx", &[]);
    let a = scope(&base, "a1", vec![]);
    call(&m, &s, &a, "echo", json!({"text": "x"}))
        .await
        .expect("echo");
    assert_eq!(m.pids("fx").await.len(), 1);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(m.pids("fx").await.is_empty());
    assert_eq!(m.status("fx").state, McpState::Stopped);

    // "Sempre": a pinned server is never stopped for idleness.
    m.set_pinned("fx", true);
    call(&m, &s, &a, "echo", json!({"text": "y"}))
        .await
        .expect("echo");
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(m.pids("fx").await.len(), 1);
    assert!(m.memory_mb("fx").await.is_some());
}
