//! A Codex turn through the core against a fake `codex app-server` that
//! speaks the protocol recorded in spike S-04 (`fixtures/codex/0.175.0`):
//! thread start and resume, deltas, usage, and an approval request answered
//! by the owner's policy (m3-plano §6.2).

#![allow(clippy::disallowed_methods)] // the fake on disk

use std::path::Path;
use std::time::Duration;

use oly_domain::events::{EventData, TaskStatus};
use oly_domain::{Billing, CliAuthState, CliIntegrity, ProviderKind, ProviderStatus, Vendor};
use oly_store::repo::cli_runtimes::{self, CliRuntime};
use oly_store::repo::providers::{self, NewProvider};

use super::{model, streamed, subscribe};
use crate::fake::TestCore;

const FAKE: &str = r#"#!/usr/bin/env python3
import json, sys, os
def send(m):
    sys.stdout.write(json.dumps(m) + "\n"); sys.stdout.flush()
log = open(os.path.join(os.environ.get("CODEX_HOME", "/tmp"), "calls.log"), "a")
for line in sys.stdin:
    m = json.loads(line)
    log.write(m.get("method", "reply") + " " + json.dumps(m.get("params", m.get("result", {}))) + "\n"); log.flush()
    meth, mid = m.get("method"), m.get("id")
    if meth == "initialize":
        send({"id": mid, "result": {"userAgent": "fake/0.175.0"}})
    elif meth == "thread/start":
        send({"id": mid, "result": {"thread": {"id": "thr_fake"}}})
        send({"method": "thread/started", "params": {"thread": {"id": "thr_fake"}}})
    elif meth == "thread/resume":
        send({"id": mid, "result": {"thread": {"id": m["params"]["threadId"]}}})
    elif meth == "turn/start":
        send({"id": mid, "result": {"turn": {"id": "turn1"}}})
        text = m["params"]["input"][0]["text"]
        if "rode" in text:
            send({"id": 99, "method": "item/commandExecution/requestApproval", "params": {"itemId": "item1", "command": "echo oi", "threadId": "thr_fake", "turnId": "turn1"}})
            reply = json.loads(sys.stdin.readline())
            log.write("reply " + json.dumps(reply.get("result")) + "\n"); log.flush()
            if reply["result"]["decision"] == "accept":
                send({"method": "item/started", "params": {"item": {"id": "item1", "type": "commandExecution", "command": "echo oi"}}})
                send({"method": "item/completed", "params": {"item": {"id": "item1", "type": "commandExecution", "aggregatedOutput": "oi\n", "exitCode": 0}}})
                answer = "rodei: oi"
            else:
                answer = "recusado"
        else:
            answer = "OK"
        for part in [answer[:2], answer[2:]]:
            send({"method": "item/agentMessage/delta", "params": {"delta": part}})
        send({"method": "thread/tokenUsage/updated", "params": {"tokenUsage": {"last": {"inputTokens": 10, "outputTokens": 2, "cachedInputTokens": 0}}}})
        send({"method": "turn/completed", "params": {"turn": {"status": "completed"}}})
"#;

async fn wait<T>(mut f: impl FnMut() -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Some(v) = f() {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("timed out")
}

async fn fake_codex(t: &TestCore, dir: &Path) -> String {
    let exe = dir.join("codex");
    std::fs::write(&exe, FAKE).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sha = oly_agents::cli::detect::sha256_file(&exe).unwrap();
    let row = NewProvider {
        id: "prv_codex".into(),
        kind: ProviderKind::Cli,
        vendor: Vendor::Codex,
        billing: Billing::Subscription,
        label: "Codex".into(),
        base_url: None,
        secret_id: None,
        status: ProviderStatus::Connected,
        status_detail: None,
        config: serde_json::json!({}),
    };
    let rt = CliRuntime {
        provider_id: "prv_codex".into(),
        exe_path: exe.to_string_lossy().into_owned(),
        version: Some("0.175.0".into()),
        sha256: Some(sha),
        integrity: CliIntegrity::Unverifiable,
        auth_state: CliAuthState::LoggedIn,
        terms_read_at: Some("2026-12-03".into()),
        checked_at: String::new(),
    };
    t.core
        .store
        .write(move |tx| {
            providers::insert(tx, &row)?;
            cli_runtimes::put(tx, &rt)
        })
        .await
        .unwrap();
    "prv_codex".into()
}

async fn turn(
    t: &TestCore,
    ev: &super::Events,
    thread: Option<String>,
    pid: &str,
    prompt: &str,
) -> (crate::Sent, oly_domain::events::TaskUpdate) {
    let sent = t
        .core
        .chat_send(thread, prompt.into(), model(pid, "default"), None)
        .await
        .expect("chat.send");
    let up = wait(|| {
        ev.lock().unwrap().iter().find_map(|e| match &e.data {
            EventData::TaskUpdated(u)
                if u.task_id == sent.task_id
                    && !matches!(u.status, TaskStatus::Running | TaskStatus::WaitingApproval) =>
            {
                Some(u.clone())
            }
            _ => None,
        })
    })
    .await;
    (sent, up)
}

#[tokio::test]
async fn a_codex_turn_streams_resumes_and_asks_the_owner_before_a_command() {
    let t = TestCore::start().await;
    let ev = subscribe(&t.core);
    let bin = t.dir.join("fakebin");
    std::fs::create_dir_all(&bin).unwrap();
    let pid = fake_codex(&t, &bin).await;
    let (sent, up) = turn(&t, &ev, None, &pid, "Responda OK").await;
    assert_eq!(up.status, TaskStatus::Done, "{:?}", up.error);
    assert_eq!(streamed(&ev, &sent.task_id), "OK");
    // The same thread resumes the Codex thread; the agent may not run commands.
    let thread = Some(sent.thread_id.clone());
    let (sent, up) = turn(&t, &ev, thread, &pid, "rode echo oi").await;
    assert_eq!(up.status, TaskStatus::Done, "{:?}", up.error);
    assert_eq!(streamed(&ev, &sent.task_id), "recusado");
    let calls =
        std::fs::read_to_string(t.dir.join("cli").join("codex").join(&pid).join("calls.log"))
            .unwrap();
    let resumed = calls
        .lines()
        .find_map(|l| l.strip_prefix("thread/resume "))
        .expect("resumed");
    let resumed: serde_json::Value = serde_json::from_str(resumed).unwrap();
    assert_eq!(resumed["threadId"], "thr_fake");
    // Codex keeps none of these across a resume.
    assert_eq!(resumed["approvalPolicy"], "untrusted");
    assert!(resumed["sandbox"].is_string() && resumed["developerInstructions"].is_string());
    assert!(resumed["config"]["mcp_servers"]["oly"]["url"].is_string());
    assert!(
        calls.contains("\"bearer_token_env_var\": \"OLY_BRIDGE_TOKEN\""),
        "{calls}"
    );
    assert!(
        calls.contains("\"approvalPolicy\": \"untrusted\""),
        "{calls}"
    );
    assert!(
        calls.contains("reply {\"decision\": \"decline\"}"),
        "{calls}"
    );

    // With commands on, the owner's card decides, and Codex runs it.
    t.core
        .store
        .write(|tx| {
            tx.execute("UPDATE agents SET exec_enabled = 1", [])
                .map(|_| ())
        })
        .await
        .unwrap();
    let core = t.core.clone();
    let approver = tokio::spawn(async move {
        for _ in 0..3000 {
            let pending = core
                .approval_list(Some(oly_domain::policy::ApprovalStatus::Pending), None)
                .await
                .unwrap();
            if let Some(a) = pending.first() {
                return core
                    .approval_decide(&a.id, oly_domain::policy::ApprovalDecision::Once)
                    .await
                    .is_ok();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    });
    let (sent, up) = turn(
        &t,
        &ev,
        Some(sent.thread_id.clone()),
        &pid,
        "agora rode echo oi",
    )
    .await;
    assert!(approver.await.unwrap(), "no card for the command");
    assert_eq!(up.status, TaskStatus::Done, "{:?}", up.error);
    assert_eq!(streamed(&ev, &sent.task_id), "rodei: oi");
}
