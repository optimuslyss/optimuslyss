//! `spawn` against the real kernel. The children are this test binary
//! re-executed on [`probe`], or system tools. On the CI runner (kernel 7.0,
//! Landlock ABI 8) `spawn` itself installs the full socket filter (D-6).

use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

use super::*;
use crate::{Limits, command, spawn as public_spawn};

const EPERM: i32 = libc::EPERM;

/// Child side: runs the check named by `OLY_PROBE` and exits with 0 or the
/// errno it got (other codes: see each arm).
#[test]
fn probe() {
    let Ok(what) = std::env::var("OLY_PROBE") else {
        return;
    };
    let result = match what.as_str() {
        "unix" => UnixDatagram::unbound().map(drop),
        "pair" => UnixStream::pair().map(drop),
        "udp" => std::net::UdpSocket::bind("127.0.0.1:0").map(drop),
        "io_uring" => io_uring_setup(),
        "unshare_user" => errno_of(|| {
            // SAFETY: unshare(2) with a flag constant.
            #[allow(unsafe_code)]
            unsafe {
                libc::unshare(libc::CLONE_NEWUSER) as libc::c_long
            }
        }),
        "keyctl" => errno_of(|| {
            // SAFETY: keyctl(KEYCTL_GET_KEYRING_ID, KEY_SPEC_USER_KEYRING, 0) reads an id.
            #[allow(unsafe_code)]
            unsafe {
                libc::syscall(libc::SYS_keyctl, 0, -4, 0)
            }
        }),
        "ptrace" => errno_of(|| {
            // SAFETY: ptrace(PTRACE_TRACEME) on ourselves; the probe exits right after.
            #[allow(unsafe_code)]
            unsafe {
                libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0)
            }
        }),
        "clone3" => errno_of(|| {
            // SAFETY: clone3 with a null args pointer fails before doing anything.
            #[allow(unsafe_code)]
            unsafe {
                libc::syscall(libc::SYS_clone3, std::ptr::null::<u8>(), 0usize)
            }
        }),
        // Threads must still work: libc falls back from `clone3` (ENOSYS) to `clone`.
        "thread" => std::thread::spawn(|| 7)
            .join()
            .map(|_| ())
            .map_err(|_| io::Error::other("join")),
        "fds" => {
            let leaked: i32 = std::env::var("OLY_FD").unwrap().parse().unwrap();
            let mut st: libc::stat = unsafe_zeroed();
            // SAFETY: fcntl(2) and fstat(2) on plain descriptor numbers, into a local.
            #[allow(unsafe_code)]
            let (leaked_open, stdin_ok) = unsafe {
                (
                    libc::fcntl(leaked, libc::F_GETFD) >= 0,
                    libc::fstat(0, &mut st) == 0
                        && st.st_mode & libc::S_IFMT == libc::S_IFCHR
                        && st.st_rdev == libc::makedev(1, 3),
                )
            };
            std::process::exit(if leaked_open {
                10
            } else if stdin_ok {
                0
            } else {
                11
            });
        }
        other => panic!("unknown probe {other}"),
    };
    std::process::exit(match result {
        Ok(()) => 0,
        Err(e) => e.raw_os_error().unwrap_or(255),
    });
}

fn errno_of(f: impl FnOnce() -> libc::c_long) -> io::Result<()> {
    if f() < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn unsafe_zeroed() -> libc::stat {
    // SAFETY: `stat` is plain old data; all zeroes is a valid value.
    #[allow(unsafe_code)]
    unsafe {
        std::mem::zeroed()
    }
}

fn io_uring_setup() -> io::Result<()> {
    let mut params = [0u8; 120];
    // SAFETY: io_uring_setup(2) reads and writes the 120-byte params struct we own.
    #[allow(unsafe_code)]
    let fd = unsafe { libc::syscall(libc::SYS_io_uring_setup, 1u32, params.as_mut_ptr()) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: closes the ring we just created.
    #[allow(unsafe_code)]
    unsafe {
        libc::close(fd as i32)
    };
    Ok(())
}

fn policy(network: bool) -> SpawnPolicy {
    let exe = std::env::current_exe().unwrap();
    SpawnPolicy {
        read_exec: ["/usr", "/bin", "/lib", "/lib64", "/etc", "/proc"]
            .into_iter()
            .map(PathBuf::from)
            .chain(exe.parent().map(Path::to_owned))
            .filter(|p| p.exists())
            .collect(),
        read_write: vec!["/dev/null".into()],
        read_only: vec![],
        network,
        tcp: crate::ExtraTcp::None,
        envs: vec![],
        limits: Limits::AGENT,
    }
}

/// Runs [`probe`] under `policy`; `filter` forces one instead of the kernel's.
async fn run(what: &str, policy: &SpawnPolicy, filter: Option<SocketFilter>) -> Option<i32> {
    let mut cmd = command(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        "linux::tests::probe",
        "--quiet",
        "--test-threads=1",
    ]);
    let mut policy = policy.clone();
    policy.envs.push(("OLY_PROBE".into(), what.into()));
    let mut sb = match filter {
        Some(f) => spawn_with(cmd, &policy, Level::Unavailable, landlock_abi(), f),
        None => public_spawn(cmd, &policy, Level::Unavailable),
    }
    .unwrap();
    sb.child.wait().await.unwrap().code()
}

#[tokio::test]
async fn filter_denies_unix_network_and_io_uring_for_real() {
    let all = SocketFilter {
        deny_unix: true,
        deny_network: true,
        deny_io_uring: true,
    };
    let p = policy(false);
    assert_eq!(run("unix", &p, Some(all)).await, Some(EPERM));
    assert_eq!(
        run("pair", &p, Some(all)).await,
        Some(0),
        "socketpair stays"
    );
    assert_eq!(run("udp", &p, Some(all)).await, Some(EPERM));
    assert_eq!(run("io_uring", &p, Some(all)).await, Some(EPERM));

    // Control: the same children succeed when the filter lets them.
    let none = SocketFilter {
        deny_unix: false,
        deny_network: false,
        deny_io_uring: false,
    };
    let p = policy(true);
    assert_eq!(run("unix", &p, Some(none)).await, Some(0));
    assert_eq!(run("udp", &p, Some(none)).await, Some(0));
    if io_uring_setup().is_ok() {
        assert_eq!(run("io_uring", &p, Some(none)).await, Some(0));
    } else {
        println!("SKIP io_uring control: not available to this user");
    }
}

/// What `spawn` derives on this machine: on the CI runner (ABI 8) the UNIX
/// socket and `io_uring` are denied whatever the network says.
#[tokio::test]
async fn spawn_derives_the_filter_from_the_kernel() {
    let unix_ok = landlock_abi().is_some_and(|n| n >= 9);
    let code = |ok: bool| Some(if ok { 0 } else { EPERM });
    let io_uring = io_uring_setup().is_ok();
    for network in [false, true] {
        let p = policy(network);
        assert_eq!(
            run("unix", &p, None).await,
            code(unix_ok),
            "network {network}"
        );
        assert_eq!(run("pair", &p, None).await, Some(0));
        assert_eq!(
            run("udp", &p, None).await,
            code(network),
            "network {network}"
        );
        if io_uring {
            assert_eq!(
                run("io_uring", &p, None).await,
                code(unix_ok && network),
                "network {network}"
            );
        }
    }
}

/// Review of #44: namespaces, the kernel keyring and ptrace are always denied;
/// `clone3` answers ENOSYS so threads still start through `clone`.
#[tokio::test]
async fn namespaces_keyring_and_ptrace_are_denied_but_threads_work() {
    let p = policy(false);
    assert_eq!(run("unshare_user", &p, None).await, Some(EPERM));
    assert_eq!(run("keyctl", &p, None).await, Some(EPERM));
    assert_eq!(run("ptrace", &p, None).await, Some(EPERM));
    assert_eq!(run("clone3", &p, None).await, Some(libc::ENOSYS));
    assert_eq!(run("thread", &p, None).await, Some(0));
}

#[tokio::test]
async fn setsid_is_denied_so_the_tree_stays_in_the_session() {
    // Control: util-linux `setsid -w` works here outside the sandbox.
    let control = std::process::Command::new("setsid")
        .args(["-w", "true"])
        .status()
        .unwrap();
    assert!(control.success());
    let mut cmd = command("setsid");
    cmd.args(["-w", "true"]);
    let mut sb = public_spawn(cmd, &policy(true), Level::Unavailable).unwrap();
    assert!(!sb.child.wait().await.unwrap().success());
}

/// `sleep <arg>` processes alive (not zombies).
fn sleeping(arg: &str) -> usize {
    let want = format!("sleep\0{arg}\0");
    proc_entries()
        .filter(|(pid, dir)| {
            fs::read(dir.join("cmdline")).is_ok_and(|c| c == want.as_bytes()) && !is_zombie(*pid)
        })
        .count()
}

fn is_zombie(pid: libc::pid_t) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|s| Some(s.rsplit_once(')')?.1.split_whitespace().next()? == "Z"))
        .unwrap_or(true)
}

async fn eventually(what: &str, f: impl Fn() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out: {what}");
}

#[tokio::test]
async fn drop_kills_background_double_forked_and_setsid_children() {
    let tag = std::process::id() % 10_000 + 70_000;
    let n = |i: u32| (tag * 10 + i).to_string();
    let script = format!(
        "sleep {a} & (sleep {b} &); setsid -f sleep {c}; nohup sleep {d} >/dev/null 2>&1 & \
         echo ready; exec sleep {e}",
        a = n(1),
        b = n(2),
        c = n(3),
        d = n(4),
        e = n(5)
    );
    let mut cmd = command("/bin/sh");
    cmd.arg("-c").arg(script).stdout(Stdio::piped());
    let mut sb = public_spawn(cmd, &policy(false), Level::Unavailable).unwrap();
    let mut out = BufReader::new(sb.child.stdout.take().unwrap()).lines();
    assert_eq!(out.next_line().await.unwrap().as_deref(), Some("ready"));
    eventually("the tree started", || {
        [1, 2, 4, 5].iter().all(|i| sleeping(&n(*i)) == 1)
    })
    .await;
    assert_eq!(sleeping(&n(3)), 0, "setsid must fail inside the sandbox");

    drop(sb);
    eventually("the tree is gone", || (1..=5).all(|i| sleeping(&n(i)) == 0)).await;
}

#[tokio::test]
async fn environment_is_base_plus_given_and_streams_are_not_shared() {
    let mut cmd = command("/usr/bin/env");
    cmd.env("OLY_LEAK", "1").stdout(Stdio::piped());
    let mut p = policy(false);
    p.envs.push(("OLY_GIVEN".into(), "1".into()));
    let mut sb = public_spawn(cmd, &p, Level::Unavailable).unwrap();
    let mut out = String::new();
    sb.child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .await
        .unwrap();
    let names: Vec<&str> = out
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, _)| k)
        .collect();
    assert!(names.contains(&"OLY_GIVEN"), "{names:?}");
    for name in &names {
        assert!(
            BASE_ENV.contains(name) || ["TMPDIR", "OLY_GIVEN"].contains(name),
            "{name} leaked"
        );
    }

    // A descriptor the app leaked without CLOEXEC, and stdin, are not the child's.
    // A high number, so nothing in the child reuses it before the probe looks.
    let file = fs::File::open("/dev/null").unwrap();
    let fd = 900;
    // SAFETY: dup2(2) gives fd 900 the same file, without FD_CLOEXEC; closed below.
    #[allow(unsafe_code)]
    unsafe {
        assert_eq!(libc::dup2(file.as_raw_fd(), fd), fd)
    };
    let mut p = policy(false);
    p.envs.push(("OLY_FD".into(), fd.to_string()));
    let code = run("fds", &p, None).await;
    // SAFETY: closes the descriptor made above.
    #[allow(unsafe_code)]
    unsafe {
        libc::close(fd)
    };
    assert_eq!(code, Some(0), "10: fd leaked, 11: stdin");
}

#[tokio::test]
async fn landlock_applies_the_folders() {
    if level_of(landlock_abi()) == Level::Unavailable {
        println!("SKIP: no Landlock");
        return;
    }
    let dir = std::env::temp_dir().join(format!("oly-spawn-{}", std::process::id()));
    let (inside, outside) = (dir.join("in"), dir.join("out"));
    fs::create_dir_all(&inside).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let mut p = policy(false);
    p.read_write.push(inside.clone());
    let mut cmd = command("/bin/sh");
    cmd.arg("-c").arg(format!(
        "echo x > {i}/f || exit 10; echo x > {o}/f 2>/dev/null && exit 11; exit 0",
        i = inside.display(),
        o = outside.display()
    ));
    let mut sb = public_spawn(cmd, &p, Level::Partial).unwrap();
    let code = sb.child.wait().await.unwrap().code();
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(code, Some(0), "10: inside denied, 11: outside allowed");
}

#[test]
fn below_minimum_is_refused() {
    if level_of(landlock_abi()) == Level::Full {
        return; // nothing above Full to ask for
    }
    let r = public_spawn(command("/bin/true"), &policy(false), Level::Full);
    assert!(matches!(r, Err(SpawnError::BelowMinimum { .. })), "{r:?}");
}

#[test]
fn isolation_status_follows_the_plan_table() {
    let s = |abi| status_for(abi, None, false);
    let row = |abi| {
        let st = s(abi);
        (st.level, st.reason, st.open, st.closed_by_filter)
    };
    let v = |l: &[&str]| l.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
    let partial = (IsolationLevel::Partial, Some("old_kernel".to_owned()));
    assert_eq!(row(Some(10)), (IsolationLevel::Full, None, v(&[]), v(&[])));
    assert_eq!(
        row(Some(9)),
        (IsolationLevel::Full, None, v(&["udp"]), v(&["udp"]))
    );
    let r8 = row(Some(8));
    assert_eq!((r8.0, r8.1), partial);
    assert_eq!(
        (r8.2, r8.3),
        (v(&["unix_sockets", "udp"]), v(&["unix_sockets", "udp"]))
    );
    let r5 = row(Some(5));
    assert_eq!(
        r5.2,
        v(&["unix_sockets", "abstract_sockets", "signals", "udp"])
    );
    assert_eq!(r5.3, v(&["unix_sockets", "udp"]));
    let r3 = row(Some(3));
    assert_eq!(
        r3.2,
        v(&["unix_sockets", "abstract_sockets", "signals", "tcp", "udp"])
    );
    assert_eq!(r3.3, v(&["unix_sockets", "tcp", "udp"]));
    assert_eq!(
        row(None),
        (
            IsolationLevel::Unavailable,
            Some("no_landlock".to_owned()),
            v(&["everything"]),
            v(&[])
        )
    );
    assert_eq!(
        status_for(Some(8), None, true).reason.as_deref(),
        Some("container")
    );
    assert_eq!(status_for(Some(9), None, true).reason, None);

    let live = isolation_status();
    assert_eq!(live.landlock_abi, landlock_abi());
    assert!(live.kernel.is_some());
}
