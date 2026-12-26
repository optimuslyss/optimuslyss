//! Process spawning: Landlock, Job Object, clean environment
//!
//! M2: [`spawn`] is the only way the app starts a process for an agent
//! (`shell_run`, MCP stdio; A-08). Linux applies [`landlock`] (plus the socket
//! filter, A-09); Windows puts the child in a Job Object before it runs (A-22).
//! See `docs/arquitetura/m2-plano.md` §4.4.

use std::path::PathBuf;

#[cfg(not(target_os = "linux"))]
use oly_domain::policy::IsolationLevel;
use oly_domain::policy::IsolationStatus;

#[cfg(target_os = "linux")]
pub mod landlock;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod seccomp;
#[cfg(windows)]
mod windows;

/// What an agent's process (`shell_run`, MCP stdio) may touch. No `Default`:
/// every field is chosen by the caller, and what is left out is denied. The
/// socket filter is not here: [`spawn`] derives it from the kernel (D-6).
#[derive(Debug, Clone)]
pub struct SpawnPolicy {
    /// Read and execute, links followed: system dirs only.
    pub read_exec: Vec<PathBuf>,
    /// Read and write (granted folders with write, the task's `run/` dir, the
    /// MCP state dir).
    pub read_write: Vec<PathBuf>,
    /// Read and execute (granted folders without write, the resolved program).
    /// One whose path now leads elsewhere gives nothing.
    pub read_only: Vec<PathBuf>,
    /// `false`: no network socket at all (seccomp, any kernel). `true`: TCP
    /// connect to ports 80 and 443 only (Landlock ABI >= 4).
    pub network: bool,
    /// TCP beyond `network`: none (`shell_run`, MCP), the app's MCP bridge
    /// port, or no TCP filter at all (a CLI with the `NoNetworkFilter` gap).
    pub tcp: ExtraTcp,
    /// Environment variables kept besides [`BASE_ENV`] and `TMPDIR`; values
    /// come from `envs` (MCP secrets), never from the app's environment.
    pub envs: Vec<(String, String)>,
    pub limits: Limits,
}

/// TCP a child gets besides the web ports of [`SpawnPolicy::network`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtraTcp {
    None,
    /// Also connect to these ports (the loopback MCP bridge).
    Ports(Vec<u16>),
    /// TCP not filtered: any port, bind included. Only with the matching [`Gap`].
    Any,
}

/// Limits of the whole process tree (A-08 item 4): `RLIMIT_AS`/`RLIMIT_NPROC`
/// on Linux, Job Object limits on Windows. No `Default`: use [`Limits::AGENT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub memory_bytes: u64,
    pub max_processes: u32,
}

impl Limits {
    /// `shell_run` and MCP stdio (plan §4.3).
    pub const AGENT: Limits = Limits {
        memory_bytes: 2 << 30,
        max_processes: 256,
    };

    /// The agent CLIs (m3-plano §7). No address-space cap: V8 (Node, Bun) and
    /// the Go runtime reserve tens of GiB of virtual memory they never touch,
    /// and fail to start under `RLIMIT_AS`.
    // shortcut: no real memory cap for the CLIs; add a cgroup `memory.max`
    // once the app has a delegated cgroup.
    pub const CLI: Limits = Limits {
        memory_bytes: u64::MAX,
        max_processes: 512,
    };
}

/// Seccomp rules derived by [`spawn`] (A-09, D-6 of 2026-12-17): below kernel
/// 7.1 (Landlock ABI < 9) `deny_unix` and `deny_io_uring`; without network,
/// `deny_network` on every kernel (it also closes UDP, filtered by Landlock only
/// from ABI 10), and then `deny_io_uring` too (its sockets skip seccomp).
/// Never for the CLIs of M3.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SocketFilter {
    pub deny_unix: bool,
    pub deny_network: bool,
    pub deny_io_uring: bool,
}

/// A child started by [`spawn`]. Dropping it kills the whole tree (Linux:
/// `kill(-pgid)` plus a sweep of the child's session, which no descendant can
/// leave because the filter denies `setsid`; Windows: closing the Job Object with
/// `KILL_ON_JOB_CLOSE`).
#[derive(Debug)]
pub struct Sandboxed {
    pub child: tokio::process::Child,
    /// What the kernel enforces for this child.
    pub level: Level,
    /// The child's session: every descendant stays in it (no `setsid`).
    #[cfg(target_os = "linux")]
    session: i32,
    /// The child's Job Object: every descendant is in it (no breakaway).
    #[cfg(windows)]
    job: std::os::windows::io::OwnedHandle,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum SpawnError {
    /// The kernel gives less than the caller requires.
    BelowMinimum {
        got: Level,
        required: Level,
    },
    /// Landlock, seccomp or Job Object setup failed; the child did not start.
    Sandbox(String),
    Io(std::io::Error),
    /// Contract placeholder until the sandbox slices land.
    NotImplemented,
}

impl std::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BelowMinimum { got, required } => {
                write!(f, "isolation {got:?} is below the required {required:?}")
            }
            Self::Sandbox(e) => write!(f, "sandbox setup: {e}"),
            Self::Io(e) => write!(f, "spawn: {e}"),
            Self::NotImplemented => f.write_str("sandboxed spawn not implemented yet"),
        }
    }
}

impl std::error::Error for SpawnError {}

/// Starts `cmd` under `policy`: clean environment, new session and no terminal,
/// `stdin` null unless the caller piped it (MCP stdio), inherited descriptors
/// closed, then seccomp + Landlock (Linux) or the Job Object (Windows: created
/// suspended, assigned, then resumed, so it never runs outside the job). The
/// only way the app starts an agent's process (A-08: `Command` is banned
/// elsewhere by `clippy::disallowed_types`).
pub fn spawn(
    cmd: tokio::process::Command,
    policy: &SpawnPolicy,
    min_level: Level,
) -> Result<Sandboxed, SpawnError> {
    #[cfg(target_os = "linux")]
    {
        linux::spawn(cmd, policy, min_level)
    }
    #[cfg(windows)]
    {
        windows::spawn(cmd, policy, min_level)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (cmd, policy, min_level);
        Err(SpawnError::NotImplemented)
    }
}

/// A command for [`spawn`]: the caller adds `args`, `current_dir` and stdio
/// pipes. The only way to build one outside this crate (A-08; checked by
/// `tests/one_spawn_path.rs`).
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    tokio::process::Command::new(program)
}

/// Runs `program` as the owner, **outside the sandbox**, with their network,
/// environment and logins, and waits for it. One use only: sending a finished
/// session to GitHub (`workspace.finish`), after the owner's native confirmation.
/// Nothing an agent wrote may be the program, an option, or a file it runs; text
/// goes in through `stdin` or as `--name=value`.
pub async fn run_as_owner(
    program: &std::path::Path,
    args: &[String],
    cwd: &std::path::Path,
    stdin: Option<String>,
    timeout: std::time::Duration,
) -> std::io::Result<std::process::Output> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .current_dir(cwd)
        // No terminal to answer on: fail instead of waiting.
        .envs([
            ("LC_ALL", "C"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GH_PROMPT_DISABLED", "1"),
            ("GH_NO_UPDATE_NOTIFIER", "1"),
        ])
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        // A program that does not read it still gives its own error below.
        let _ = pipe.write_all(text.as_bytes()).await;
    }
    tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))?
}

/// What this machine gives to the processes [`spawn`] starts, for the
/// interface (plan §4.4, A-23).
pub fn isolation_status() -> IsolationStatus {
    #[cfg(target_os = "linux")]
    {
        linux::isolation_status()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let open: &[&str] = if cfg!(windows) {
            &["files", "registry", "named_pipes", "credential_manager"]
        } else {
            &["everything"]
        };
        IsolationStatus {
            level: IsolationLevel::Unavailable,
            reason: cfg!(windows).then(|| "windows".to_owned()),
            kernel: None,
            landlock_abi: None,
            open: open.iter().map(|c| (*c).to_owned()).collect(),
            closed_by_filter: vec![],
        }
    }
}

/// Isolation level shown to the user (ADR-07: "completo", "parcial", "indisponível").
/// Ordered: `Unavailable < Partial < Full`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// No OS sandbox (Windows/macOS in the MVP, or Linux without Landlock).
    Unavailable,
    /// Landlock enforced, but the kernel lacks part of the rights we require
    /// (e.g. pathname UNIX sockets or TCP ports stay reachable).
    Partial,
    /// Every right of the policy is enforced by the kernel and the CLI's
    /// policy has no known gap.
    Full,
}

/// A known hole in a CLI's policy that the kernel cannot close (spike S-03).
/// Any gap caps the level at `Partial`, so the UI never says "completo" for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Gap {
    /// The CLI's config root must stay writable (Codex: SQLite files next to
    /// `config.toml` and `hooks.json`), so hooks or MCP servers can be planted.
    WritableConfigRoot,
    /// `/dev/pts` is granted (agy's shell tool): the user's other terminals are reachable.
    SharedTerminals,
    /// TCP is not filtered (OpenCode connects to its own ephemeral port).
    NoNetworkFilter,
    /// `/proc` is readable (OpenCode's Bun runtime aborts without it): the
    /// command lines and environments of the user's other processes too.
    ProcVisible,
}

impl Level {
    /// The level after the policy's known gaps: any gap caps it at `Partial`.
    pub fn with_gaps(self, gaps: &[Gap]) -> Level {
        if gaps.is_empty() {
            self
        } else {
            self.min(Level::Partial)
        }
    }
}

/// Variables every sandboxed child keeps; everything else is dropped (ADR-07,
/// SRS §8.3 rule 1c). Callers add the few a CLI needs.
pub const BASE_ENV: &[&str] = &[
    "PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "TERM", "TZ",
];

/// `PATH` without empty, relative or missing entries and without any entry
/// inside a folder the agent can write, where it could plant a `git`.
pub fn safe_path(path: &std::ffi::OsStr, writable: &[PathBuf]) -> std::ffi::OsString {
    let kept = std::env::split_paths(path).filter(|dir| {
        dir.is_absolute()
            && dir.is_dir()
            && !writable.iter().any(|w| {
                // Compare resolved paths so a symlink into a writable folder counts.
                match (dir.canonicalize(), w.canonicalize()) {
                    (Ok(d), Ok(c)) => d.starts_with(c),
                    _ => dir.starts_with(w),
                }
            })
    });
    std::env::join_paths(kept).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_path_drops_relative_empty_missing_and_writable_entries() {
        let tmp = std::env::temp_dir().join(format!("oly-path-{}", std::process::id()));
        let (bin, agent) = (tmp.join("bin"), tmp.join("agent"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(agent.join("tools")).unwrap();
        let path = std::env::join_paths([
            bin.clone(),
            PathBuf::from(""),
            PathBuf::from("rel/bin"),
            tmp.join("missing"),
            agent.join("tools"),
        ])
        .unwrap();
        let kept: Vec<_> =
            std::env::split_paths(&safe_path(&path, std::slice::from_ref(&agent))).collect();
        assert_eq!(kept, vec![bin]);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn any_gap_caps_full_at_partial() {
        assert_eq!(Level::Full.with_gaps(&[]), Level::Full);
        assert_eq!(
            Level::Full.with_gaps(&[Gap::NoNetworkFilter]),
            Level::Partial
        );
        assert_eq!(
            Level::Unavailable.with_gaps(&[Gap::SharedTerminals]),
            Level::Unavailable
        );
    }
}
