//! Linux [`spawn`](crate::spawn) (plan §1 (b2), A-08, A-09, D-6): clean
//! environment, new session, standard streams never shared with the app,
//! inherited descriptors closed at `exec`, resource limits, then the seccomp
//! filter and Landlock. Everything is built in the parent; the forked child
//! only makes syscalls.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use ::landlock::{ABI, LandlockStatus};
use oly_domain::policy::{IsolationLevel, IsolationStatus};

use crate::landlock::{self as ll, Policy, TcpAllow};
use crate::{BASE_ENV, ExtraTcp, Level, Sandboxed, SocketFilter, SpawnError, SpawnPolicy, seccomp};

/// Landlock ABI of the running kernel; `None` without Landlock.
fn landlock_abi() -> Option<u32> {
    match ll::kernel_status() {
        LandlockStatus::Available {
            effective_abi,
            kernel_abi,
        } => Some(kernel_abi.map_or_else(
            || {
                let known = [
                    ABI::V1,
                    ABI::V2,
                    ABI::V3,
                    ABI::V4,
                    ABI::V5,
                    ABI::V6,
                    ABI::V7,
                    ABI::V8,
                    ABI::V9,
                    ABI::V10,
                ];
                known.iter().filter(|a| effective_abi >= **a).count() as u32
            },
            |n| n as u32,
        )),
        _ => None,
    }
}

/// Same rule as [`ll::level`]: `Full` from ABI 9 (pathname UNIX sockets).
fn level_of(abi: Option<u32>) -> Level {
    match abi {
        Some(n) if n >= 9 => Level::Full,
        Some(_) => Level::Partial,
        None => Level::Unavailable,
    }
}

pub(crate) fn spawn(
    cmd: tokio::process::Command,
    policy: &SpawnPolicy,
    min_level: Level,
) -> Result<Sandboxed, SpawnError> {
    let abi = landlock_abi();
    let filter = SocketFilter::for_kernel(abi.is_some_and(|n| n >= 9), policy.network);
    spawn_with(cmd, policy, min_level, abi, filter)
}

fn spawn_with(
    mut cmd: tokio::process::Command,
    policy: &SpawnPolicy,
    min_level: Level,
    abi: Option<u32>,
    filter: SocketFilter,
) -> Result<Sandboxed, SpawnError> {
    let level = level_of(abi);
    if level < min_level {
        return Err(SpawnError::BelowMinimum {
            got: level,
            required: min_level,
        });
    }
    let sandbox = |e: &dyn std::fmt::Display| SpawnError::Sandbox(e.to_string());
    let bpf = seccomp::compile(filter).map_err(|e| sandbox(&e))?;
    let mut ruleset = match level {
        Level::Unavailable => None,
        _ => Some(ll::build(&landlock_policy(policy)).map_err(|e| sandbox(&e))?),
    };

    cmd.env_clear();
    for name in BASE_ENV.iter().copied().chain(["TMPDIR"]) {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd.envs(policy.envs.iter().map(|(k, v)| (k, v)));
    // The program the policy classified by name must be the one that runs:
    // no relative, empty or agent-writable entry in `PATH` (review of #44).
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", crate::safe_path(&path, &policy.read_write));
    }

    // A standard stream still pointing where the app's does was not set by the
    // caller (inherited): the child gets /dev/null instead (A-08 item 3).
    let app_streams = [0, 1, 2].map(|fd| {
        fs::metadata(format!("/proc/self/fd/{fd}"))
            .ok()
            .map(|m| (m.dev(), m.ino()))
    });
    // `want`, never above the current hard limit (raising it needs privileges).
    let capped = |resource, want: u64| {
        let mut current = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit(2) writes into the struct we own. On failure the
        // limit stays 0 and the child cannot run (fails closed).
        #[allow(unsafe_code)]
        unsafe {
            libc::getrlimit(resource, &mut current)
        };
        let value = want.min(current.rlim_max);
        libc::rlimit {
            rlim_cur: value,
            rlim_max: value,
        }
    };
    let limits = [
        (libc::RLIMIT_AS, policy.limits.memory_bytes),
        (
            libc::RLIMIT_NPROC,
            user_tasks() + u64::from(policy.limits.max_processes),
        ),
    ]
    .map(|(resource, want)| (resource, capped(resource, want)));

    let pre_exec = move || -> io::Result<()> {
        let last = io::Error::last_os_error;
        // SAFETY: only async-signal-safe syscalls on memory the closure owns
        // (fstat into a local, open of a static C string, dup2, close,
        // close_range, setrlimit); errors come from raw OS codes, nothing
        // allocates between fork and exec.
        #[allow(unsafe_code)]
        unsafe {
            // No controlling terminal: /dev/tty and the parent's terminal are out of reach.
            if libc::setsid() < 0 {
                return Err(last());
            }
            for (fd, app) in (0..).zip(app_streams) {
                let mut st: libc::stat = std::mem::zeroed();
                let inherited = libc::fstat(fd, &mut st) < 0 || app == Some((st.st_dev, st.st_ino));
                if inherited {
                    let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
                    if null < 0 || (null != fd && libc::dup2(null, fd) < 0) {
                        return Err(last());
                    }
                    if null != fd {
                        libc::close(null);
                    }
                }
            }
            // Close-on-exec rather than close: std's exec error pipe and the
            // Landlock ruleset are still needed until `exec`.
            // shortcut: needs kernel 5.11 (ENOSYS before); Landlock already needs 5.13.
            let flags = libc::CLOSE_RANGE_CLOEXEC;
            if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, flags) < 0 {
                return Err(last());
            }
            for (resource, limit) in &limits {
                if libc::setrlimit(*resource, limit) < 0 {
                    return Err(last());
                }
            }
        }
        for program in &bpf {
            seccompiler::apply_filter(program)
                .map_err(|_| io::Error::from_raw_os_error(libc::EPERM))?;
        }
        if level > Level::Unavailable {
            ll::restrict(&mut ruleset, level)?;
        }
        Ok(())
    };
    // SAFETY: see the closure; it runs between fork and exec.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(pre_exec);
    }

    let child = cmd.spawn().map_err(SpawnError::Io)?;
    let session = child
        .id()
        .and_then(|p| i32::try_from(p).ok())
        .ok_or_else(|| SpawnError::Sandbox("child has no pid".into()))?;
    Ok(Sandboxed {
        child,
        level,
        session,
    })
}

/// Read-only folders get execute too: it adds nothing, since the dynamic
/// loader runs any readable ELF. TCP: only connect to 80/443, and only with
/// network (ABI >= 4; below that the filter closes it when there is no network).
fn landlock_policy(policy: &SpawnPolicy) -> Policy {
    let mut read_only = policy.read_only.clone();
    if policy.network {
        read_only.extend(resolver_config());
    }
    Policy {
        read_exec: policy.read_exec.clone(),
        read_write: policy.read_write.clone(),
        read_only,
        tcp: match &policy.tcp {
            ExtraTcp::Any => None,
            extra => Some(TcpAllow {
                bind: vec![],
                connect: match (policy.network, extra) {
                    (true, ExtraTcp::Ports(p)) => {
                        [80, 443].into_iter().chain(p.iter().copied()).collect()
                    }
                    (true, _) => vec![80, 443],
                    (false, ExtraTcp::Ports(p)) => p.clone(),
                    (false, _) => vec![],
                },
            }),
        },
        ..Policy::default()
    }
}

/// Where `/etc/resolv.conf` really is, when it is a link out of `/etc`
/// (systemd-resolved: `/run/systemd/resolve/stub-resolv.conf` on Fedora and
/// Ubuntu). Landlock judges the target, so without it a child with network
/// has no DNS. Only that file opens, never its folder.
fn resolver_config() -> Option<std::path::PathBuf> {
    let real = fs::canonicalize("/etc/resolv.conf").ok()?;
    (!real.starts_with("/etc")).then_some(real)
}

/// Tasks (threads included) of this real user: `RLIMIT_NPROC` counts all of
/// them, so the child gets this many plus its own budget.
// shortcut: a per-user limit only approximates a per-tree one; use a cgroup
// (`pids.max`) once the app has a delegated one.
fn user_tasks() -> u64 {
    let field = |status: &str, name: &str| -> Option<u64> {
        let line = status.lines().find_map(|l| l.strip_prefix(name))?;
        line.split_whitespace().next()?.parse().ok()
    };
    let Some(me) = fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| field(&s, "Uid:"))
    else {
        return 0;
    };
    proc_entries()
        .filter_map(|(_, dir)| fs::read_to_string(dir.join("status")).ok())
        .filter(|s| field(s, "Uid:") == Some(me))
        .filter_map(|s| field(&s, "Threads:"))
        .sum()
}

/// `(pid, /proc/<pid>)` of every process.
fn proc_entries() -> impl Iterator<Item = (libc::pid_t, std::path::PathBuf)> {
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, e.path())))
}

/// Live (not zombie) processes of session `sid`.
fn session_members(sid: libc::pid_t) -> Vec<libc::pid_t> {
    proc_entries()
        .filter_map(|(pid, dir)| {
            let stat = fs::read_to_string(dir.join("stat")).ok()?;
            // After the command name: state, ppid, pgrp, session.
            let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
            let state = fields.next()?;
            let session: libc::pid_t = fields.nth(2)?.parse().ok()?;
            (session == sid && !matches!(state, "Z" | "X")).then_some(pid)
        })
        .collect()
}

impl Drop for Sandboxed {
    fn drop(&mut self) {
        let sid = self.session;
        // Once the leader is reaped its number is freed only when no process of
        // the session is left to pin it: a process owning it then is a stranger.
        if self.child.id().is_none() && Path::new(&format!("/proc/{sid}")).exists() {
            return;
        }
        let kill = |pid| {
            // SAFETY: kill(2) only sends a signal.
            #[allow(unsafe_code)]
            unsafe {
                libc::kill(pid, libc::SIGKILL)
            };
        };
        kill(-sid);
        // Forks racing the first kill land in the same session: sweep until empty.
        for _ in 0..100 {
            let members = session_members(sid);
            if members.is_empty() {
                return;
            }
            members.into_iter().for_each(kill);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

pub(crate) fn isolation_status() -> IsolationStatus {
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|s| s.trim().to_owned());
    let container = Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists();
    status_for(landlock_abi(), kernel, container)
}

/// Plan §4.4: what stays open on this kernel, and what the filter closes for a
/// command without network (D-6, D-M2-18).
fn status_for(abi: Option<u32>, kernel: Option<String>, container: bool) -> IsolationStatus {
    let (level, open, closed_by_filter): (_, Vec<String>, Vec<String>) = match abi {
        None => (
            IsolationLevel::Unavailable,
            vec!["everything".into()],
            vec![],
        ),
        Some(abi) => {
            let filter = SocketFilter::for_kernel(abi >= 9, false);
            let gaps = [
                (abi < 9, "unix_sockets", filter.deny_unix),
                (abi < 6, "abstract_sockets", false),
                (abi < 6, "signals", false),
                (abi < 4, "tcp", filter.deny_network),
                (abi < 10, "udp", filter.deny_network),
            ];
            let pick = |closed_only: bool| -> Vec<String> {
                gaps.iter()
                    .filter(|(open, _, closed)| *open && (!closed_only || *closed))
                    .map(|(_, code, _)| (*code).to_owned())
                    .collect()
            };
            let level = match level_of(Some(abi)) {
                Level::Full => IsolationLevel::Full,
                _ => IsolationLevel::Partial,
            };
            (level, pick(false), pick(true))
        }
    };
    let reason = match (level, abi) {
        (IsolationLevel::Full, _) => None,
        _ if container => Some("container"),
        (_, None) => Some("no_landlock"),
        _ => Some("old_kernel"),
    };
    IsolationStatus {
        level,
        reason: reason.map(str::to_owned),
        kernel,
        landlock_abi: abi,
        open,
        closed_by_filter,
    }
}

#[cfg(test)]
mod tests;
