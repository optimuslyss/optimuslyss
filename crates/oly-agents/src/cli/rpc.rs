//! JSON-RPC 2.0 over a CLI's stdio, one message per line (`codex app-server`,
//! ACP). The CLI also sends requests (approvals); the caller answers them.

use std::process::Stdio;
use std::time::Duration;

use oly_sandbox::{Level, Sandboxed, SpawnError};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::task::JoinHandle;

use super::run::{CliProcess, EXIT_GRACE};

/// Kept of stderr for the error shown to the owner (redacted by the core).
const STDERR_TAIL: usize = 4096;

/// One message from the CLI.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// The answer to one of our requests.
    Response {
        id: i64,
        result: Result<Value, Value>,
    },
    /// The CLI asks us something (an approval): answer with [`Rpc::reply`].
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// A notification; `line` is the raw text for the parsers.
    Notification { line: String },
}

/// Why reading stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Closed {
    /// No line for the stall time.
    Stalled,
    /// stdout closed; the stderr tail says why.
    Exited { stderr: String },
}

pub struct Rpc {
    child: Sandboxed,
    stdin: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
    next: i64,
    stderr: Option<JoinHandle<String>>,
}

impl Rpc {
    /// Starts `p` with piped stdio (its `stdin_lines` are ignored).
    pub fn spawn(p: &CliProcess) -> Result<Rpc, SpawnError> {
        let mut cmd = oly_sandbox::command(&p.exe);
        cmd.args(&p.args)
            .current_dir(&p.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = oly_sandbox::spawn(cmd, &p.policy, Level::Unavailable)?;
        let stdin = child.child.stdin.take();
        let stdout = child
            .child
            .stdout
            .take()
            .ok_or_else(|| SpawnError::Sandbox("no stdout".into()))?;
        let err = child.child.stderr.take();
        let stderr = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(mut e) = err {
                let mut chunk = [0u8; 4096];
                while let Ok(n) = e.read(&mut chunk).await {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.len() > STDERR_TAIL {
                        buf.drain(..buf.len() - STDERR_TAIL);
                    }
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        });
        Ok(Rpc {
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            next: 0,
            stderr: Some(stderr),
        })
    }

    async fn write(&mut self, msg: &Value) -> std::io::Result<()> {
        let s = self
            .stdin
            .as_mut()
            .ok_or_else(|| std::io::Error::other("stdin closed"))?;
        s.write_all(msg.to_string().as_bytes()).await?;
        s.write_all(b"\n").await?;
        s.flush().await
    }

    /// Sends a request; returns its id.
    pub async fn send(&mut self, method: &str, params: Value) -> std::io::Result<i64> {
        self.next += 1;
        let id = self.next;
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        Ok(id)
    }

    pub async fn notify(&mut self, method: &str, params: Value) -> std::io::Result<()> {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }

    /// Answers a request of the CLI.
    pub async fn reply(&mut self, id: Value, result: Value) -> std::io::Result<()> {
        self.write(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await
    }

    /// The next message, or why there is none.
    pub async fn next(&mut self, stall: Duration) -> Result<Incoming, Closed> {
        loop {
            let line = match tokio::time::timeout(stall, self.lines.next_line()).await {
                Err(_) => return Err(Closed::Stalled),
                Ok(Ok(Some(l))) => l,
                Ok(_) => {
                    let stderr = match self.stderr.take() {
                        Some(h) => h.await.unwrap_or_default(),
                        None => String::new(),
                    };
                    return Err(Closed::Exited { stderr });
                }
            };
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue; // not JSON-RPC (a stray log line)
            };
            let method = v.get("method").and_then(Value::as_str);
            return Ok(match (v.get("id"), method) {
                (Some(id), Some(m)) => Incoming::Request {
                    id: id.clone(),
                    method: m.to_owned(),
                    params: v.get("params").cloned().unwrap_or(Value::Null),
                },
                (Some(id), None) => Incoming::Response {
                    id: id.as_i64().unwrap_or(-1),
                    result: match v.get("error") {
                        Some(e) => Err(e.clone()),
                        None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                    },
                },
                _ => Incoming::Notification { line },
            });
        }
    }

    /// Sends a request and waits for its answer; other messages go to `other`
    /// (a request of the CLI meanwhile is answered with an error by the caller's
    /// `other`, which may not await).
    pub async fn call(
        &mut self,
        method: &str,
        params: Value,
        stall: Duration,
        mut other: impl FnMut(Incoming),
    ) -> Result<Result<Value, Value>, Closed> {
        let id = self
            .send(method, params)
            .await
            .map_err(|e| Closed::Exited {
                stderr: e.to_string(),
            })?;
        loop {
            match self.next(stall).await? {
                Incoming::Response { id: got, result } if got == id => return Ok(result),
                m => other(m),
            }
        }
    }

    /// Closes stdin, gives the CLI a moment to exit, then the tree dies on drop.
    pub async fn close(mut self) {
        drop(self.stdin.take());
        let _ = tokio::time::timeout(EXIT_GRACE, self.child.child.wait()).await;
    }
}
