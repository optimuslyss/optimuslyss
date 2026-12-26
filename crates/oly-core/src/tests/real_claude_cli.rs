//! A turn through the real Claude Code CLI, on the owner's subscription (ignored in CI).
//!
//! `cargo test -p oly-core --lib real_claude_cli -- --ignored --nocapture`
//! Three short Haiku turns: an answer, the same session resumed, and a shell
//! command that the agent may not run (refused by the bridge's permission tool).

use std::time::Duration;

use oly_domain::events::{EventData, TaskStatus, ToolStatus};
use oly_domain::{ProviderStatus, Vendor};

use super::{model, streamed, subscribe};
use crate::fake::TestCore;

async fn wait<T>(mut f: impl FnMut() -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(180), async {
        loop {
            if let Some(v) = f() {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("timed out")
}

#[tokio::test]
#[ignore = "runs the Claude Code CLI installed and logged in on this machine"]
async fn real_claude_cli() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let t = TestCore::start().await;
    let ev = subscribe(&t.core);
    let read_at = t
        .core
        .catalog()
        .terms_entry("claude_code", "subscription")
        .unwrap()
        .read_at
        .clone();
    let p = t
        .core
        .provider_cli_connect(Vendor::ClaudeCode, read_at)
        .await
        .expect("connect");
    assert_eq!(
        p.row.status,
        ProviderStatus::Connected,
        "{:?}",
        p.row.status_detail
    );
    let mut thread = None;
    for prompt in [
        "Responda só: OK",
        "Repita exatamente a palavra que você respondeu antes, e nada mais.",
        "Use a ferramenta Bash para rodar `echo oi` e diga o resultado em uma linha.",
    ] {
        let sent = t
            .core
            .chat_send(
                thread.clone(),
                prompt.into(),
                model(&p.row.id, "haiku"),
                None,
            )
            .await
            .expect("chat.send");
        thread = Some(sent.thread_id.clone());
        let up = wait(|| {
            ev.lock().unwrap().iter().find_map(|e| match &e.data {
                EventData::TaskUpdated(u)
                    if u.task_id == sent.task_id
                        && !matches!(
                            u.status,
                            TaskStatus::Running | TaskStatus::WaitingApproval
                        ) =>
                {
                    Some(u.clone())
                }
                _ => None,
            })
        })
        .await;
        let steps: Vec<(String, ToolStatus)> = ev
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match &e.data {
                EventData::TaskStream(b) if b.task_id == sent.task_id => Some(b.deltas.clone()),
                _ => None,
            })
            .flatten()
            .filter_map(|d| d.tool.map(|s| (s.name, s.status)))
            .collect();
        println!(
            "{prompt:?} -> {:?} {:?}: {:?}; steps {steps:?}",
            up.status,
            up.error.as_ref().map(|e| &e.code),
            streamed(&ev, &sent.task_id)
        );
        assert_eq!(up.status, TaskStatus::Done, "{:?}", up.error);
        // The agent may not run commands: no shell step ever runs.
        assert!(
            !steps
                .iter()
                .any(|(n, s)| n == "shell_run" && *s == ToolStatus::Done)
        );
    }

    // With commands on, the command goes through the owner's card first.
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
        for _ in 0..9000 {
            let pending = core
                .approval_list(Some(oly_domain::policy::ApprovalStatus::Pending), None)
                .await
                .unwrap();
            if let Some(a) = pending.first() {
                let items: Vec<String> = a.items.iter().map(|i| format!("{:?}", i.kind)).collect();
                println!("card: {:?} {items:?}", a.action);
                return core
                    .approval_decide(&a.id, oly_domain::policy::ApprovalDecision::Once)
                    .await
                    .is_ok();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    });
    let sent = t
        .core
        .chat_send(
            thread.clone(),
            "Agora você pode: use a ferramenta Bash para rodar `echo oi` e diga o resultado em uma linha.".into(),
            model(&p.row.id, "haiku"),
            None,
        )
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
    println!(
        "with exec -> {:?}: {:?}",
        up.status,
        streamed(&ev, &sent.task_id)
    );
    assert!(approver.await.unwrap(), "no approval card for the command");
}
