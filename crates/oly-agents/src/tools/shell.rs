//! `shell_run` over `oly_sandbox::spawn` (A-08, D-6, D-7).
//!
//! No implicit shell: `argv` goes straight to `execve`, so `|`, `;` or `$()`
//! are plain characters. [`shell_syntax`] only tells the policy to ask. The
//! program is resolved to an absolute path through the same clean `PATH` the
//! sandbox gives the child ([`resolve_program`]), so what the policy classified
//! is what runs. The child gets the sandbox the core built for the agent;
//! dropping it (timeout, cancel, end) kills the whole tree.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use oly_sandbox::{Level, SpawnError, SpawnPolicy};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::sync::CancellationToken;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
pub const MAX_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Bytes kept of stdout and stderr together; the rest is read and dropped.
pub const OUTPUT_MAX: usize = 4 * 1024 * 1024;
/// Bytes of the output sent to the model.
pub const TO_MODEL: usize = 64 * 1024;

/// `shell_run` arguments as the model sends them. Unknown fields are refused.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ShellArgs {
    pub argv: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub network: bool,
    #[serde(default)]
    pub timeout_s: Option<u64>,
    /// The "Por quê" of the approval card; untrusted text.
    #[serde(default)]
    pub reason: Option<String>,
}

impl ShellArgs {
    /// [`DEFAULT_TIMEOUT`], or the asked one up to [`MAX_TIMEOUT`].
    pub fn timeout(&self) -> Duration {
        self.timeout_s
            .map(|s| Duration::from_secs(s.max(1)).min(MAX_TIMEOUT))
            .unwrap_or(DEFAULT_TIMEOUT)
    }
}

/// Shells that run their argument as a script.
const SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "pwsh",
    "powershell",
    "cmd",
];

/// The call looks like shell code: a shell program, or characters a shell
/// would read as pipes, lists, redirections or substitutions. Nothing here
/// runs a shell; this only makes the policy ask (A-08).
pub fn shell_syntax(argv: &[String]) -> bool {
    let program = argv
        .first()
        .and_then(|p| Path::new(p).file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    SHELLS.contains(&program.as_str())
        || argv.iter().skip(1).any(|a| {
            a.contains(['|', ';', '&', '>', '<', '`', '\n']) || a.contains("$(") || a.contains("${")
        })
}

/// The absolute path of `program`: a name is looked up in the clean `PATH`
/// (`oly_sandbox::safe_path`: no empty, relative or agent-writable entry); a
/// relative path with a separator is taken from `cwd`. Symlinks are resolved,
/// so the policy sees the real program. `None` when nothing executable is found.
pub fn resolve_program(program: &str, cwd: &Path, writable: &[PathBuf]) -> Option<PathBuf> {
    let p = Path::new(program);
    let found = if p.is_absolute() {
        Some(p.to_owned())
    } else if p.components().count() > 1 {
        Some(cwd.join(p))
    } else {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&oly_sandbox::safe_path(&path, writable))
            .flat_map(|dir| candidates(&dir, program))
            .find(|c| is_executable(c))
    }?;
    // shortcut: canonicalize follows links outside the agent's folders too; the
    // policy then judges the real file, which is the point.
    #[allow(clippy::disallowed_methods)]
    std::fs::canonicalize(found)
        .ok()
        .filter(|c| is_executable(c))
}

/// Opens `program` in the sandbox. As a granted folder, not a system one: those
/// are checked to still be what was resolved, so a program swapped for a link
/// before the start opens nothing (A-05).
pub fn allow_program(policy: &mut SpawnPolicy, program: &Path) {
    policy.read_only.push(program_grant(program));
}

/// What the sandbox opens so `program` can run: its folder when that is a `bin`
/// (programs there call each other: `uvx` runs `uv`), else the file alone, so a
/// program in `~` or `~/Downloads` does not open the folder around it.
fn program_grant(program: &Path) -> PathBuf {
    program
        .parent()
        .filter(|d| d.file_name().is_some_and(|n| n == "bin"))
        .unwrap_or(program)
        .to_owned()
}

fn candidates(dir: &Path, program: &str) -> Vec<PathBuf> {
    if cfg!(windows) && Path::new(program).extension().is_none() {
        ["exe", "com", "bat", "cmd"]
            .iter()
            .map(|e| dir.join(format!("{program}.{e}")))
            .collect()
    } else {
        vec![dir.join(program)]
    }
}

#[allow(clippy::disallowed_methods)]
fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// How a `shell_run` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    Exited(i32),
    /// Killed by a signal (Unix) or without an exit code.
    Killed,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellResult {
    pub ended: Ended,
    pub stdout: String,
    pub stderr: String,
    /// Bytes past [`OUTPUT_MAX`] were dropped.
    pub truncated: bool,
}

impl ShellResult {
    /// `true` unless the program exited with 0.
    pub fn is_error(&self) -> bool {
        self.ended != Ended::Exited(0)
    }

    /// What the model sees: how it ended, then stdout and stderr, cut to [`TO_MODEL`].
    pub fn to_model(&self) -> String {
        let head = match &self.ended {
            Ended::Exited(c) => format!("exit code {c}"),
            Ended::Killed => "killed".into(),
            Ended::TimedOut => "timed out (the process tree was killed)".into(),
            Ended::Cancelled => "cancelled".into(),
        };
        let mut s = head;
        for (name, text) in [("stdout", &self.stdout), ("stderr", &self.stderr)] {
            if !text.is_empty() {
                s.push_str(&format!("\n--- {name} ---\n{text}"));
            }
        }
        if self.truncated {
            s.push_str(&format!("\n[... output past {OUTPUT_MAX} bytes dropped]"));
        }
        cut(&s, TO_MODEL)
    }
}

fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[... {} bytes cut]", &s[..end], s.len() - end)
}

/// Runs `program` with `args` in `cwd`, inside the sandbox `policy`; the whole
/// tree is killed at `timeout`, on `cancel` and when this returns.
pub async fn run(
    program: &Path,
    args: &[String],
    cwd: &Path,
    policy: &SpawnPolicy,
    min_level: Level,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<ShellResult, SpawnError> {
    let mut cmd = oly_sandbox::command(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut sandboxed = oly_sandbox::spawn(cmd, policy, min_level)?;
    let stdout = sandboxed.child.stdout.take();
    let stderr = sandboxed.child.stderr.take();
    // Kept outside the raced future, so a timeout or a cancel keeps the
    // partial output; both streams share one budget.
    let captured = Mutex::new(Captured {
        room: OUTPUT_MAX,
        ..Captured::default()
    });
    let work = async {
        let (_, _, status) = tokio::join!(
            drain(stdout, &captured, Which::Out),
            drain(stderr, &captured, Which::Err),
            sandboxed.child.wait()
        );
        status
    };
    let ended = tokio::select! {
        biased;
        _ = cancel.cancelled() => Ended::Cancelled,
        r = tokio::time::timeout(timeout, work) => match r {
            Err(_) => Ended::TimedOut,
            Ok(status) => match status.ok().and_then(|s| s.code()) {
                Some(c) => Ended::Exited(c),
                None => Ended::Killed,
            },
        },
    };
    // Dropping `sandboxed` at the end of this function kills the tree.
    let c = captured.into_inner().unwrap_or_else(|e| e.into_inner());
    Ok(ShellResult {
        ended,
        stdout: String::from_utf8_lossy(&c.out).into_owned(),
        stderr: String::from_utf8_lossy(&c.err).into_owned(),
        truncated: c.dropped,
    })
}

#[derive(Default)]
struct Captured {
    room: usize,
    out: Vec<u8>,
    err: Vec<u8>,
    dropped: bool,
}

#[derive(Clone, Copy)]
enum Which {
    Out,
    Err,
}

/// Reads a stream to its end, keeping what fits the shared budget.
async fn drain(stream: Option<impl AsyncRead + Unpin>, captured: &Mutex<Captured>, which: Which) {
    let Some(mut stream) = stream else {
        return;
    };
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match stream.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let mut c = captured.lock().unwrap_or_else(|e| e.into_inner());
        let keep = c.room.min(n);
        c.room -= keep;
        c.dropped |= keep < n;
        match which {
            Which::Out => c.out.extend_from_slice(&buf[..keep]),
            Which::Err => c.err.extend_from_slice(&buf[..keep]),
        }
    }
}

#[cfg(test)]
mod tests;
