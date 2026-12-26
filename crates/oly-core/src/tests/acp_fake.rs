//! An ACP turn (OpenCode) through the core against a fake `opencode acp`
//! that speaks the protocol recorded in spike S-04: session new and load,
//! chunks, usage, and a permission request answered by the policy.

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
log = open(os.path.join(os.getcwd(), "acp-calls.log"), "a")
log.write("env " + json.dumps({k: os.environ.get(k) for k in ("OPENCODE_CONFIG_CONTENT", "OPENCODE_DISABLE_PROJECT_CONFIG", "XDG_STATE_HOME")}) + "\n"); log.flush()
for line in sys.stdin:
    m = json.loads(line)
    meth, mid = m.get("method"), m.get("id")
    log.write((meth or "reply") + " " + json.dumps(m.get("params", m.get("result", {}))) + "\n"); log.flush()
    if meth == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}})
    elif meth == "session/new":
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "ses_fake"}})
    elif meth == "session/load":
        send({"jsonrpc": "2.0", "id": mid, "result": {}})
    elif meth == "session/prompt":
        text = m["params"]["prompt"][0]["text"]
        answer = "OK"
        if "rode" in text:
            send({"jsonrpc": "2.0", "id": 99, "method": "session/request_permission", "params": {"sessionId": "ses_fake",
                  "toolCall": {"toolCallId": "tc1", "kind": "execute", "title": "echo oi", "rawInput": {"command": "echo oi"}},
                  "options": [{"optionId": "allow", "kind": "allow_once"}, {"optionId": "deny", "kind": "reject_once"}]}})
            reply = json.loads(sys.stdin.readline())
            log.write("reply " + json.dumps(reply.get("result")) + "\n"); log.flush()
            if reply["result"]["outcome"].get("optionId") == "allow":
                send({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "tool_call", "toolCallId": "tc1", "title": "echo oi", "rawInput": {"command": "echo oi"}}}})
                send({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "tool_call_update", "toolCallId": "tc1", "status": "completed", "content": [{"content": {"text": "oi"}}]}}})
                answer = "rodei: oi"
            else:
                answer = "recusado"
        send({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "agent_message_chunk", "content": {"text": answer}}}})
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn", "usage": {"inputTokens": 7, "outputTokens": 2}}})
"#;

async fn work_dir(t: &TestCore) -> std::path::PathBuf {
    let a = t.core.agent_list(false).await.unwrap().remove(0);
    let w = t.core.agent_row(&a.id).await.unwrap().workdir;
    std::path::PathBuf::from(w)
}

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

async fn fake_acp(t: &TestCore, dir: &Path) -> String {
    let exe = dir.join("opencode");
    std::fs::write(&exe, FAKE).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sha = oly_agents::cli::detect::sha256_file(&exe).unwrap();
    let row = NewProvider {
        id: "prv_oc".into(),
        kind: ProviderKind::Cli,
        vendor: Vendor::Opencode,
        billing: Billing::Subscription,
        label: "OpenCode".into(),
        base_url: None,
        secret_id: None,
        status: ProviderStatus::Connected,
        status_detail: None,
        config: serde_json::json!({}),
    };
    let rt = CliRuntime {
        provider_id: "prv_oc".into(),
        exe_path: exe.to_string_lossy().into_owned(),
        version: Some("2.0.5".into()),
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
    "prv_oc".into()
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
async fn an_acp_turn_streams_resumes_and_asks_the_owner_before_a_command() {
    let t = TestCore::start().await;
    let ev = subscribe(&t.core);
    let bin = t.dir.join("fakebin");
    std::fs::create_dir_all(&bin).unwrap();
    let pid = fake_acp(&t, &bin).await;
    let (sent, up) = turn(&t, &ev, None, &pid, "Responda OK").await;
    assert_eq!(up.status, TaskStatus::Done, "{:?}", up.error);
    assert_eq!(streamed(&ev, &sent.task_id), "OK");
    // The same thread loads the ACP session; the agent may not run commands.
    let thread = Some(sent.thread_id.clone());
    let (sent, up) = turn(&t, &ev, thread, &pid, "rode echo oi").await;
    assert_eq!(up.status, TaskStatus::Done, "{:?}", up.error);
    assert_eq!(streamed(&ev, &sent.task_id), "recusado");
    let calls = std::fs::read_to_string(work_dir(&t).await.join("acp-calls.log")).unwrap();
    assert!(
        calls
            .lines()
            .any(|l| l.starts_with("session/load ") && l.contains("\"sessionId\": \"ses_fake\"")),
        "{calls}"
    );
    assert!(calls.contains("\"name\": \"Authorization\""), "{calls}");
    // OpenCode runs commands and edits without asking unless it is told to ask,
    // and the folder's own configuration could say otherwise.
    let env = calls.lines().find_map(|l| l.strip_prefix("env ")).unwrap();
    let env: serde_json::Value = serde_json::from_str(env).unwrap();
    assert_eq!(env["OPENCODE_DISABLE_PROJECT_CONFIG"], "1");
    assert!(env["XDG_STATE_HOME"].is_string(), "never the owner's");
    let conf: serde_json::Value =
        serde_json::from_str(env["OPENCODE_CONFIG_CONTENT"].as_str().unwrap()).unwrap();
    let rule = |action: &str, rules: &serde_json::Value| {
        let rules = rules.as_array().unwrap();
        let last = rules
            .iter()
            .rfind(|r| (r["action"] == action || r["action"] == "*") && r["resource"] == "*");
        last.unwrap()["effect"].as_str().unwrap().to_owned()
    };
    for rules in [
        &conf["permissions"],
        &conf["agents"]["build"]["permissions"],
    ] {
        assert_eq!(rule("shell", rules), "deny", "the agent may not run any");
        assert_eq!(rule("edit", rules), "ask");
    }
    assert!(
        calls.contains("reply {\"outcome\": {\"optionId\": \"deny\", \"outcome\": \"selected\"}}"),
        "{calls}"
    );

    // With commands on, the owner's card decides, and the CLI runs it.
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
