//! Ids, timestamps and the process hardening every host runs first.

use std::time::{SystemTime, UNIX_EPOCH};

/// `<prefix>_<ULID>`: 48-bit milliseconds + 80 random bits, Crockford base32.
pub fn new_id(prefix: &str) -> String {
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        & ((1 << 48) - 1);
    let mut rand = [0u8; 16];
    getrandom::fill(&mut rand[6..]).expect("OS random source");
    let mut n = (ms << 80) | u128::from_be_bytes(rand);
    let mut out = [0u8; 26];
    for c in out.iter_mut().rev() {
        *c = ALPHABET[(n & 31) as usize];
        n >>= 5;
    }
    format!(
        "{prefix}_{}",
        std::str::from_utf8(&out).expect("ascii alphabet")
    )
}

/// UTC, ISO-8601 with milliseconds (`2026-12-16T13:05:09.042Z`).
pub fn iso(t: SystemTime) -> String {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs();
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil date from days since 1970-01-01 (H. Hinnant, `civil_from_days`).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_millis()
    )
}

pub fn now_iso() -> String {
    iso(SystemTime::now())
}

/// Call first thing in `main`, before any thread or file: new files are private
/// to the user (`umask 077`, req. 21) and the process cannot be dumped or
/// ptrace-attached by other processes of the same user (`PR_SET_DUMPABLE 0`, req. 25).
/// Runs before the logger exists: a failure is logged by [`init_logging`].
pub fn harden_process() {
    #[cfg(unix)]
    {
        rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    }
    #[cfg(target_os = "linux")]
    if rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
        .is_err()
    {
        DUMPABLE_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Call before any thread: glibc gives each busy thread its own heap (up to 8 per
/// CPU) and seldom returns them, so the Tokio threads would keep memory they used
/// once. Two heaps for all of them (memory target of SRS §12.2). WebKit runs in
/// other processes, with an allocator of its own.
pub fn limit_heaps() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: only sets a number inside the allocator; no other thread exists yet.
    #[allow(unsafe_code)]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

static DUMPABLE_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `OLY_MEMORY_REPORT=<path>` (Linux): every 30 s the core writes its own memory
/// to `path` (0600). `PR_SET_DUMPABLE 0` makes `/proc/<core>/smaps_rollup`
/// unreadable from outside, so `scripts/measure-rss.sh` reads this file instead.
pub(crate) fn spawn_memory_report() {
    #[cfg(target_os = "linux")]
    if let Some(path) = std::env::var_os("OLY_MEMORY_REPORT").filter(|p| !p.is_empty()) {
        let path = std::path::PathBuf::from(path);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
            loop {
                tick.tick().await;
                if let Err(e) = write_memory_report(&path) {
                    tracing::warn!(error = %e, "memory report not written");
                }
            }
        });
    }
}

/// `key=value` lines, sizes in KiB: `Rss` (VmRSS), `Pss`, `SwapPss`, `RssAnon`
/// and `USS` (Private_Clean + Private_Dirty), plus `pid` and `at`.
#[cfg(target_os = "linux")]
fn write_memory_report(path: &std::path::Path) -> std::io::Result<()> {
    let sm = std::fs::read_to_string("/proc/self/smaps_rollup")?;
    let st = std::fs::read_to_string("/proc/self/status")?;
    let kib = |text: &str, key: &str| -> u64 {
        text.lines()
            .find_map(|l| {
                l.strip_prefix(key)?
                    .strip_prefix(':')?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
            .unwrap_or(0)
    };
    let body = format!(
        "pid={}\nat={}\nRss={}\nPss={}\nSwapPss={}\nRssAnon={}\nUSS={}\n",
        std::process::id(),
        now_iso(),
        kib(&st, "VmRSS"),
        kib(&sm, "Pss"),
        kib(&sm, "SwapPss"),
        kib(&st, "RssAnon"),
        kib(&sm, "Private_Clean") + kib(&sm, "Private_Dirty"),
    );
    write_private(path, body.as_bytes())
}

/// Writes `bytes` to `path` without following links planted there (it also runs
/// in release builds, often under `/tmp`): a destination owned by another user is
/// refused; the data goes to a new file with an unpredictable name in the same
/// directory (`create_new` + `O_NOFOLLOW`, 0600) and is renamed over `path`
/// (a rename replaces a symlink, never writes through it).
#[cfg(target_os = "linux")]
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    if let Ok(m) = std::fs::symlink_metadata(path)
        && m.uid() != rustix::process::getuid().as_raw()
    {
        return Err(std::io::Error::other(
            "the report path belongs to another user",
        ));
    }
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("the report path has no file name"))?;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let tmp = dir.join(format!(".{}.{}.tmp", name.to_string_lossy(), new_id("w")));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(&tmp)
        .and_then(|mut f| f.write_all(bytes))
        .and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Logs go to stderr through the redactor, and so does a panic message (req. 8).
/// Level from `OLY_LOG` (`info` by default).
pub fn init_logging(redactor: &oly_secrets::Redactor) {
    let r = redactor.clone();
    let filter = tracing_subscriber::EnvFilter::try_from_env("OLY_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(move || r.writer(std::io::stderr()))
        .try_init();
    redactor.install_panic_hook();
    if DUMPABLE_FAILED.load(std::sync::atomic::Ordering::Relaxed) {
        tracing::warn!("could not set PR_SET_DUMPABLE to 0");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Req. 21 and 25: after hardening, new files are 0600 and the process is not dumpable.
    #[cfg(target_os = "linux")]
    #[test]
    fn hardening_sets_umask_and_dumpable() {
        use std::os::unix::fs::PermissionsExt;
        harden_process();
        assert_eq!(
            rustix::process::dumpable_behavior().unwrap(),
            rustix::process::DumpableBehavior::NotDumpable
        );
        let f = std::env::temp_dir().join(new_id("oly-umask"));
        std::fs::write(&f, b"x").unwrap();
        let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
        std::fs::remove_file(&f).unwrap();
        assert_eq!(mode, 0o600);
        // A non-dumpable process still recognises its own listener (D6): `/proc/self`
        // is root's now, so the UID must come from elsewhere.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let owner = oly_providers::socket_owner_of(&oly_providers::BaseUrl::parse(&url).unwrap());
        assert_eq!(owner, oly_providers::SocketOwner::SameUser);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn memory_report_has_every_field_and_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(new_id("oly-mem"));
        write_memory_report(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        std::fs::remove_file(&path).unwrap();
        assert_eq!(mode, 0o600);
        let get = |k: &str| -> u64 {
            let line = text
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{k}=")))
                .unwrap();
            line.parse().unwrap_or_else(|_| panic!("{k}={line}"))
        };
        assert_eq!(get("pid"), u64::from(std::process::id()));
        assert!(get("Rss") > 0 && get("Pss") > 0 && get("USS") > 0 && get("RssAnon") > 0);
        let _ = get("SwapPss");
    }

    /// A symlink planted at the report path is replaced, never written through.
    #[cfg(target_os = "linux")]
    #[test]
    fn memory_report_does_not_follow_links() {
        let dir = std::env::temp_dir().join(new_id("oly-mem-link"));
        std::fs::create_dir(&dir).unwrap();
        let victim = dir.join("victim");
        std::fs::write(&victim, b"keep").unwrap();
        let path = dir.join("report");
        std::os::unix::fs::symlink(&victim, &path).unwrap();
        write_memory_report(&path).unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
        let leftovers = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(leftovers, 2, "no temporary file left behind");
    }

    #[test]
    fn iso_matches_known_instants() {
        assert_eq!(iso(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        // 2024-02-29T23:59:59.123Z (leap day).
        let t = UNIX_EPOCH + Duration::from_millis(1_709_251_199_123);
        assert_eq!(iso(t), "2024-02-29T23:59:59.123Z");
        let t = UNIX_EPOCH + Duration::from_secs(1_797_379_200); // 2026-12-16
        assert_eq!(iso(t), "2026-12-16T00:00:00.000Z");
    }

    #[test]
    fn ids_are_prefixed_sortable_and_unique() {
        let a = new_id("tsk");
        std::thread::sleep(Duration::from_millis(2));
        let b = new_id("tsk");
        assert!(a.starts_with("tsk_") && a.len() == 4 + 26);
        assert!(a < b);
    }
}
