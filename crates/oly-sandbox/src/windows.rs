//! Windows `spawn` (A-08, A-22): clean environment, then the child is created
//! suspended, put in a Job Object and only then resumed, so it never runs a
//! line of its own code outside the job.
//!
//! What the job guarantees: closing it kills the whole tree (`KILL_ON_JOB_CLOSE`,
//! no `BREAKAWAY_OK`/`SILENT_BREAKAWAY_OK`, so `CREATE_BREAKAWAY_FROM_JOB` fails),
//! at most [`Limits`] processes and memory, [`CPU_TIME`] of user CPU for the
//! tree, no crash dialog, and the UI restrictions (no clipboard, no USER handles
//! of other processes, no desktop switch, global atoms, system parameters,
//! display settings or `ExitWindows`).
//!
//! What it does **not** guarantee (A-22, hence `Level::Unavailable`): files,
//! the user's registry (`HKCU\...\Run`), network, named pipes, the Credential
//! Manager (the app's master key), and processes started through WMI, the Task
//! Scheduler or COM, which are born outside the job and survive it.
//!
//! Known risk (plan §1 (e)): an antivirus may inject a DLL into the suspended
//! process or delay `ResumeThread`; the injected code runs inside the job, but
//! startup gets slower. Only the real Windows of M8 measures it.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_JOB_MEMORY,
    JOB_OBJECT_LIMIT_JOB_TIME, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_DESKTOP,
    JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
    JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
    JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOBOBJECTINFOCLASS,
    JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread,
    THREAD_SUSPEND_RESUME,
};

use crate::{BASE_ENV, Level, Limits, Sandboxed, SpawnError, SpawnPolicy};

/// User CPU time of the whole tree, in 100 ns units: the longest `shell_run`
/// (30 min, A-08 item 4). An MCP server that reaches it exits and the core
/// restarts it on demand.
const CPU_TIME: i64 = 30 * 60 * 10_000_000;

/// Kept from the app's environment besides [`BASE_ENV`]: without `SystemRoot`
/// Winsock and most programs fail; `PATHEXT` and `ComSpec` resolve commands.
const WINDOWS_ENV: &[&str] = &[
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
];

/// The caller sets the standard streams: the app is a GUI process, so an
/// unset stream inherits nothing.
pub(crate) fn spawn(
    mut cmd: tokio::process::Command,
    policy: &SpawnPolicy,
    min_level: Level,
) -> Result<Sandboxed, SpawnError> {
    // The Job Object isolates no file (A-22, D-M2-17).
    let level = Level::Unavailable;
    if level < min_level {
        return Err(SpawnError::BelowMinimum {
            got: level,
            required: min_level,
        });
    }
    let job = job(policy.limits).map_err(|e| SpawnError::Sandbox(e.to_string()))?;

    cmd.env_clear();
    for name in BASE_ENV.iter().chain(WINDOWS_ENV) {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd.envs(policy.envs.iter().map(|(k, v)| (k, v)));
    cmd.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);

    let mut child = cmd.spawn().map_err(SpawnError::Io)?;
    if let Err(e) = enter(&job, &child) {
        // Still suspended: it never ran. Closing `job` also kills it if it got in.
        let _ = child.start_kill();
        return Err(SpawnError::Sandbox(e.to_string()));
    }
    Ok(Sandboxed { child, level, job })
}

impl Drop for Sandboxed {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: `job` is an open job handle owned by `self`. Closing it right
        // after would kill the tree too (`KILL_ON_JOB_CLOSE`); this is explicit.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
    }
}

fn job(limits: Limits) -> io::Result<OwnedHandle> {
    // SAFETY: no security attributes (the handle is not inheritable), no name.
    #[allow(unsafe_code)]
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a fresh, valid handle that nothing else owns.
    #[allow(unsafe_code)]
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };

    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    let basic = &mut info.BasicLimitInformation;
    // No BREAKAWAY_OK nor SILENT_BREAKAWAY_OK: nothing leaves the job.
    basic.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_JOB_MEMORY
        | JOB_OBJECT_LIMIT_JOB_TIME;
    basic.ActiveProcessLimit = limits.max_processes;
    basic.PerJobUserTimeLimit = CPU_TIME;
    info.JobMemoryLimit = usize::try_from(limits.memory_bytes).unwrap_or(usize::MAX);
    set(&job, JobObjectExtendedLimitInformation, &info)?;

    let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
            | JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_EXITWINDOWS,
    };
    set(&job, JobObjectBasicUIRestrictions, &ui)?;
    Ok(job)
}

fn set<T>(job: &OwnedHandle, class: JOBOBJECTINFOCLASS, info: &T) -> io::Result<()> {
    // SAFETY: `info` is the struct `class` expects, alive for the whole call.
    #[allow(unsafe_code)]
    let ok = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            class,
            std::ptr::from_ref(info).cast(),
            size_of::<T>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Puts the suspended child in `job`, then resumes its only thread.
fn enter(job: &OwnedHandle, child: &tokio::process::Child) -> io::Result<()> {
    let gone = || io::Error::other("the child exited before entering the job");
    let process = child.raw_handle().ok_or_else(gone)?;
    let pid = child.id().ok_or_else(gone)?;
    // SAFETY: both handles are open for the whole call (`child` owns `process`).
    #[allow(unsafe_code)]
    let ok = unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    resume(pid)
}

/// std does not expose the main thread handle: find it in a thread snapshot.
/// A process created suspended has exactly one thread.
#[allow(unsafe_code)]
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: plain call; the result is checked before use.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `snap` is a fresh, valid handle that nothing else owns.
    let snap = unsafe { OwnedHandle::from_raw_handle(snap) };
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    // SAFETY: `entry` is ours, with `dwSize` set as the API requires.
    let mut more = unsafe { Thread32First(snap.as_raw_handle(), &mut entry) };
    while more != 0 {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: plain call; the result is checked before use.
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if thread.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `thread` is a fresh, valid handle that nothing else owns.
            let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
            // SAFETY: `thread` is open with THREAD_SUSPEND_RESUME.
            if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            return Ok(());
        }
        // SAFETY: as for Thread32First.
        more = unsafe { Thread32Next(snap.as_raw_handle(), &mut entry) };
    }
    Err(io::Error::other("the child's main thread was not found"))
}

#[cfg(test)]
#[allow(unsafe_code)]
mod tests {
    use std::process::Stdio;

    use tokio::io::AsyncReadExt;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::JobObjects::{
        JobObjectBasicProcessIdList, QueryInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    use super::*;
    use crate::command;

    fn policy(limits: Limits) -> SpawnPolicy {
        SpawnPolicy {
            read_exec: vec![],
            read_write: vec![],
            read_only: vec![],
            network: false,
            tcp: crate::ExtraTcp::None,
            envs: vec![],
            limits,
        }
    }

    fn cmd(args: &[&str]) -> tokio::process::Command {
        let mut cmd = command("cmd.exe");
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    }

    /// Processes still in the job, opened so a reused PID cannot fool the test.
    fn members(job: &OwnedHandle) -> Vec<OwnedHandle> {
        #[repr(C)]
        struct List {
            assigned: u32,
            listed: u32,
            ids: [usize; 64],
        }
        let mut list = List {
            assigned: 0,
            listed: 0,
            ids: [0; 64],
        };
        // SAFETY: `list` has the layout of JOBOBJECT_BASIC_PROCESS_ID_LIST with room for 64 ids.
        let ok = unsafe {
            QueryInformationJobObject(
                job.as_raw_handle(),
                JobObjectBasicProcessIdList,
                std::ptr::from_mut(&mut list).cast(),
                size_of::<List>() as u32,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        list.ids[..list.listed as usize]
            .iter()
            .filter_map(|&pid| {
                // SAFETY: plain call; a process that already exited yields null.
                let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid as u32) };
                // SAFETY: a fresh, valid handle that nothing else owns.
                (!h.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(h) })
            })
            .collect()
    }

    #[test]
    fn windows_is_never_above_unavailable() {
        let got = spawn(cmd(&["/C", "exit"]), &policy(Limits::AGENT), Level::Partial);
        assert!(
            matches!(
                got,
                Err(SpawnError::BelowMinimum {
                    got: Level::Unavailable,
                    required: Level::Partial
                })
            ),
            "{got:?}"
        );
    }

    #[tokio::test]
    async fn closing_the_job_kills_the_orphaned_grandchild() {
        // `start /B` leaves ping running after cmd exits: an orphan in the job.
        let args = ["/C", "start", "/B", "ping", "-n", "120", "127.0.0.1"];
        let mut sandboxed =
            crate::spawn(cmd(&args), &policy(Limits::AGENT), Level::Unavailable).expect("spawn");
        assert_eq!(sandboxed.level, Level::Unavailable);
        assert!(sandboxed.child.wait().await.expect("wait").success());
        let left = members(&sandboxed.job);
        assert!(!left.is_empty(), "ping should still run in the job");

        drop(sandboxed);
        for process in left {
            // SAFETY: `process` is open with SYNCHRONIZE.
            let waited = unsafe { WaitForSingleObject(process.as_raw_handle(), 10_000) };
            assert_eq!(waited, WAIT_OBJECT_0, "a process of the tree survived");
        }
    }

    async fn nested_exit(max_processes: u32) -> Option<i32> {
        let limits = Limits {
            max_processes,
            ..Limits::AGENT
        };
        let args = ["/C", "cmd.exe", "/C", "exit", "7"];
        let mut sandboxed =
            crate::spawn(cmd(&args), &policy(limits), Level::Unavailable).expect("spawn");
        sandboxed.child.wait().await.expect("wait").code()
    }

    #[tokio::test]
    async fn the_process_limit_stops_the_grandchild() {
        assert_eq!(nested_exit(4).await, Some(7));
        assert_ne!(nested_exit(1).await, Some(7));
    }

    #[tokio::test]
    async fn the_child_gets_a_clean_environment() {
        let mut c = cmd(&["/C", "set"]);
        c.stdout(Stdio::piped());
        let mut policy = policy(Limits::AGENT);
        policy.envs = vec![("OLY_GIVEN".into(), "yes".into())];
        let mut sandboxed = crate::spawn(c, &policy, Level::Unavailable).expect("spawn");
        let mut env = String::new();
        let mut stdout = sandboxed.child.stdout.take().expect("stdout");
        stdout.read_to_string(&mut env).await.expect("read");
        assert!(sandboxed.child.wait().await.expect("wait").success());

        let env = env.to_uppercase();
        assert!(env.contains("SYSTEMROOT="), "{env}");
        assert!(env.contains("OLY_GIVEN=YES"), "{env}");
        // Always set for a Windows session, never passed on.
        assert!(!env.contains("COMPUTERNAME="), "{env}");
        assert!(!env.contains("USERNAME="), "{env}");
    }
}
