//! Running one turn of a line-based agent CLI (Claude's stream-json) inside
//! the sandbox (m3-plano §6.1). The CLI is an agent runtime only (ADR-09):
//! it gets a whole user message and runs its own loop; nothing here asks it
//! for a completion.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use oly_sandbox::{Level, SpawnError, SpawnPolicy};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

use super::{AgentEvent, ParseError};

/// No line from the CLI for this long: the turn ends with `cli_stalled`.
pub const STALL: Duration = Duration::from_secs(30 * 60);
/// After the turn ended or was cancelled, the CLI gets this long to exit.
pub const EXIT_GRACE: Duration = Duration::from_secs(3);
/// Kept of stderr, for the error shown to the owner (redacted by the core).
const STDERR_TAIL: usize = 4096;
/// A longer stdout line is a broken CLI.
const MAX_LINE: usize = 16 * 1024 * 1024;

/// One process for one turn.
#[derive(Debug, Clone)]
pub struct CliProcess {
    pub exe: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub policy: SpawnPolicy,
    /// Written to stdin, one per line; stdin closes when the turn ends.
    pub stdin_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEnd {
    /// The CLI sent its end of turn.
    TurnEnded,
    Cancelled,
    /// No output for [`STALL`].
    Stalled,
    /// stdout closed before the end of turn.
    Exited {
        code: Option<i32>,
        stderr: String,
    },
}

/// Starts the process, feeds it, and hands every parsed event to `on`, in order.
/// Lines that do not parse are skipped.
pub async fn run_lines(
    p: CliProcess,
    parse: fn(&str) -> Result<Vec<AgentEvent>, ParseError>,
    cancel: &CancellationToken,
    mut on: impl FnMut(AgentEvent),
) -> Result<RunEnd, SpawnError> {
    let mut cmd = oly_sandbox::command(&p.exe);
    cmd.args(&p.args)
        .current_dir(&p.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = oly_sandbox::spawn(cmd, &p.policy, Level::Unavailable)?;
    let mut stdin = child.child.stdin.take();
    let stdout = child
        .child
        .stdout
        .take()
        .ok_or_else(|| SpawnError::Sandbox("no stdout".into()))?;
    let stderr = child.child.stderr.take();
    if let Some(s) = stdin.as_mut() {
        for line in &p.stdin_lines {
            s.write_all(line.as_bytes()).await.map_err(SpawnError::Io)?;
            s.write_all(b"\n").await.map_err(SpawnError::Io)?;
        }
        s.flush().await.map_err(SpawnError::Io)?;
    }
    let tail = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(mut e) = stderr {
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
    let mut lines = BufReader::new(stdout).lines();
    let end = loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => break RunEnd::Cancelled,
            r = tokio::time::timeout(STALL, lines.next_line()) => r,
        };
        let line = match next {
            Err(_) => break RunEnd::Stalled,
            Ok(Ok(Some(l))) => l,
            Ok(_) => {
                let code = tokio::time::timeout(EXIT_GRACE, child.child.wait())
                    .await
                    .ok()
                    .and_then(|s| s.ok())
                    .and_then(|s| s.code());
                break RunEnd::Exited {
                    code,
                    stderr: tail.await.unwrap_or_default(),
                };
            }
        };
        if line.len() > MAX_LINE {
            break RunEnd::Exited {
                code: None,
                stderr: "line too long".into(),
            };
        }
        let mut ended = false;
        // A line this build cannot read (a newer CLI) is skipped; the
        // contract tests catch new kinds per version (S-04).
        if let Ok(events) = parse(&line) {
            for ev in events {
                ended |= matches!(ev, AgentEvent::TurnEnd { .. });
                on(ev);
            }
        }
        if ended {
            break RunEnd::TurnEnded;
        }
    };
    // Closing stdin ends a stream-json CLI; it gets a moment, then the tree dies.
    drop(stdin);
    let _ = tokio::time::timeout(EXIT_GRACE, child.child.wait()).await;
    Ok(end)
}
