//! `fs_list`, `fs_read`, `fs_search`, `fs_write`, `fs_edit`, `fs_delete` (A-05).
//!
//! These run in the core's process, without Landlock, so every operation goes
//! through a `cap_std::fs::Dir` opened on a granted root: the kernel refuses any
//! path that leaves it (`..`, absolute, a symlink or a directory swapped for one
//! mid-walk). No link is followed inside the root either, so the path the policy
//! decided on is the path that is opened (`meta -> .git` is refused, not written
//! through). The agent's path is first split into a root and a path relative
//! to it ([`resolve`]); the policy (core) decides on the canonical path before
//! any of these runs. Reads open with `O_NOFOLLOW | O_NONBLOCK` and keep only
//! regular files; writes go to a temporary file in the same folder, then a
//! `rename`, so a hard link to a file outside is replaced, never written through.

use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cap_std::ambient_authority;
use cap_std::fs::{Dir, File, OpenOptions};

/// `fs_read`: bytes read from the file per call (A-05 item 5).
pub const READ_MAX: u64 = 1024 * 1024;
/// `fs_read`: bytes of it sent to the model.
pub const READ_TO_MODEL: usize = 256 * 1024;
/// `fs_write` / `fs_edit`: size of the file written.
pub const WRITE_MAX: usize = 10 * 1024 * 1024;
/// `fs_list`: entries.
pub const LIST_MAX: usize = 5_000;
/// `fs_search`: files looked at, folder depth, wall time, matches returned,
/// size of a file it reads, characters of a matching line.
pub const SEARCH_FILES_MAX: usize = 20_000;
pub const SEARCH_DEPTH_MAX: usize = 32;
pub const SEARCH_TIME_MAX: Duration = Duration::from_secs(10);
pub const SEARCH_MATCHES_MAX: usize = 200;
pub const SEARCH_FILE_MAX: u64 = 1024 * 1024;
const SEARCH_LINE_CHARS: usize = 300;

/// Why an `fs_*` call failed; [`FsError::code`] is what the model and the audit see.
#[derive(Debug)]
#[non_exhaustive]
pub enum FsError {
    /// Empty, NUL, `..`, or a root-relative trick: refused before any open.
    InvalidPath,
    /// An absolute path in no granted folder.
    NotGranted,
    NotFound,
    /// A symlink, FIFO, device, socket (or a folder where a file is expected).
    NotRegularFile,
    NotAFolder,
    TooLarge,
    /// Not UTF-8, or NUL bytes in the first KiB.
    NotText,
    /// `fs_edit`: the old text is not in the file, or is there more than once.
    EditNoMatch,
    EditAmbiguous(usize),
    /// The kernel refused (outside the root, permission) or another I/O error.
    Io(io::Error),
}

impl FsError {
    pub fn code(&self) -> &'static str {
        match self {
            FsError::InvalidPath => "invalid_path",
            FsError::NotGranted => "outside_grants",
            FsError::NotFound => "not_found",
            FsError::NotRegularFile => "not_regular_file",
            FsError::NotAFolder => "not_a_folder",
            FsError::TooLarge => "too_large",
            FsError::NotText => "not_text",
            FsError::EditNoMatch => "edit_no_match",
            FsError::EditAmbiguous(_) => "edit_ambiguous",
            FsError::Io(_) => "io_error",
        }
    }
}

impl std::fmt::Display for FsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FsError::EditAmbiguous(n) => write!(f, "edit_ambiguous: the text appears {n} times"),
            // No OS message: it may carry a path outside the root.
            other => f.write_str(other.code()),
        }
    }
}

impl std::error::Error for FsError {}

impl From<io::Error> for FsError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound => FsError::NotFound,
            _ if is_errno(&e, LOOP) => FsError::NotRegularFile,
            _ => FsError::Io(e),
        }
    }
}

#[cfg(unix)]
const LOOP: i32 = libc_loop();
#[cfg(not(unix))]
const LOOP: i32 = -1;

#[cfg(unix)]
const fn libc_loop() -> i32 {
    // ELOOP: O_NOFOLLOW met a symlink as the last component (40 on Linux, 62 on BSD/macOS).
    if cfg!(any(target_os = "linux", target_os = "android")) {
        40
    } else {
        62
    }
}

fn is_errno(e: &io::Error, n: i32) -> bool {
    e.raw_os_error() == Some(n)
}

/// Splits the path the agent sent into (granted root, path relative to it).
/// Relative paths are in the agent's `work_dir`; absolute ones must be inside
/// a granted folder (the longest match wins). Refused: empty, NUL, any `..`,
/// and on Windows the A-07 names (`fs_windows::check_path`).
pub fn resolve(
    agent_path: &str,
    work_dir: &Path,
    roots: &[PathBuf],
) -> Result<(PathBuf, PathBuf), FsError> {
    if agent_path.is_empty() || agent_path.contains('\0') {
        return Err(FsError::InvalidPath);
    }
    #[cfg(windows)]
    super::fs_windows::check_path(Path::new(agent_path).strip_prefix_drive())
        .map_err(|_| FsError::InvalidPath)?;
    let path = Path::new(agent_path);
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(FsError::InvalidPath);
    }
    let (root, rel) = if path.is_absolute() {
        let root = roots
            .iter()
            .filter(|r| path.starts_with(r))
            .max_by_key(|r| r.components().count())
            .ok_or(FsError::NotGranted)?;
        (
            root.clone(),
            path.strip_prefix(root).unwrap_or(path).to_owned(),
        )
    } else {
        (work_dir.to_owned(), path.to_owned())
    };
    let rel: PathBuf = rel
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .collect();
    Ok((root, rel))
}

#[cfg(windows)]
trait StripDrive {
    fn strip_prefix_drive(&self) -> &Path;
}

#[cfg(windows)]
impl StripDrive for Path {
    /// `C:\x\y` is checked as `x\y`: the drive letter is the only `:` allowed.
    fn strip_prefix_drive(&self) -> &Path {
        let mut c = self.components();
        match c.next() {
            Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)) => {
                c.as_path().strip_prefix("\\").unwrap_or(c.as_path())
            }
            _ => self,
        }
    }
}

/// The granted folder itself: refused when its path now leads somewhere else
/// (it, or a folder above it, swapped for a link).
fn open_root(root: &Path) -> Result<Dir, FsError> {
    let dir = Dir::open_ambient_dir(root, ambient_authority())?;
    if !is_at(&dir, root) {
        return Err(FsError::NotGranted);
    }
    Ok(dir)
}

/// The kernel's own path for the opened folder, so a swap cannot race the check.
#[cfg(target_os = "linux")]
#[allow(clippy::disallowed_methods)]
fn is_at(dir: &Dir, root: &Path) -> bool {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", dir.as_raw_fd())).is_ok_and(|p| p == root)
}

// shortcut: checks only the folder itself, by path and after the open; use the
// handle's final path when agents get `shell_run` or local MCP on by default here.
#[cfg(not(target_os = "linux"))]
#[allow(clippy::disallowed_methods)]
fn is_at(_: &Dir, root: &Path) -> bool {
    std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir())
}

/// Folder `rel` under `dir`, opened one component at a time without following
/// any link.
fn open_folder(dir: Dir, rel: &Path) -> Result<Dir, FsError> {
    rel.components().try_fold(dir, |dir, c| {
        let Component::Normal(name) = c else {
            return Err(FsError::InvalidPath);
        };
        let mut opts = OpenOptions::new();
        opts.read(true);
        no_follow(&mut opts);
        let file = dir.open_with(name, &opts).map_err(|e| match e.into() {
            FsError::NotRegularFile => FsError::NotAFolder,
            other => other,
        })?;
        if !file.metadata()?.is_dir() {
            return Err(FsError::NotAFolder);
        }
        Ok(Dir::from_std_file(file.into_std()))
    })
}

/// The folder that holds `rel`, and the last component.
fn open_parent(root: &Path, rel: &Path) -> Result<(Dir, PathBuf), FsError> {
    let name = rel.file_name().ok_or(FsError::InvalidPath)?;
    let parent = open_folder(open_root(root)?, rel.parent().unwrap_or(Path::new("")))?;
    Ok((parent, name.into()))
}

/// Opens the existing regular file `name` of `dir`, never following a symlink in
/// the last component and never blocking on a FIFO; the checks run on the
/// opened descriptor, so a swap between check and open cannot fool them.
fn open_regular(dir: &Dir, name: &Path) -> Result<File, FsError> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    no_follow(&mut opts);
    let file = dir.open_with(name, &opts)?;
    if !file.metadata()?.is_file() {
        return Err(FsError::NotRegularFile);
    }
    Ok(file)
}

#[cfg(unix)]
fn no_follow(opts: &mut OpenOptions) {
    use cap_std::fs::OpenOptionsExt;
    // O_NOFOLLOW | O_NONBLOCK (a FIFO opens at once and then fails the regular-file check).
    let (nofollow, nonblock) = if cfg!(all(
        any(target_os = "linux", target_os = "android"),
        any(target_arch = "aarch64", target_arch = "arm")
    )) {
        (0o100000, 0o4000)
    } else if cfg!(any(target_os = "linux", target_os = "android")) {
        (0o400000, 0o4000)
    } else {
        (0x0100, 0x0004)
    };
    opts.custom_flags(nofollow | nonblock);
}

#[cfg(windows)]
fn no_follow(opts: &mut OpenOptions) {
    use cap_std::fs::OpenOptionsExt;
    // FILE_FLAG_OPEN_REPARSE_POINT: the link itself, which then fails `is_file`
    // and `is_dir`. FILE_FLAG_BACKUP_SEMANTICS: needed to open a folder.
    opts.custom_flags(0x0220_0000);
}

/// `fs_list`: the folder's entries, folders first then files, by name.
pub fn list(root: &Path, rel: &Path) -> Result<String, FsError> {
    let sub = open_folder(open_root(root)?, rel)?;
    let mut entries = Vec::new();
    let mut more = false;
    for entry in sub.entries()? {
        if entries.len() == LIST_MAX {
            more = true;
            break;
        }
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let ty = entry.file_type()?;
        let line = if ty.is_dir() {
            (0, format!("{name}/"))
        } else if ty.is_symlink() {
            (1, format!("{name} (link, not followed)"))
        } else if ty.is_file() {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            (1, format!("{name}  {size} B"))
        } else {
            (1, format!("{name} (special file)"))
        };
        entries.push(line);
    }
    entries.sort();
    let mut out: Vec<String> = entries.into_iter().map(|(_, l)| l).collect();
    if more {
        out.push(format!(
            "[... more than {LIST_MAX} entries, list a subfolder]"
        ));
    }
    if out.is_empty() {
        out.push("(empty folder)".into());
    }
    Ok(out.join("\n"))
}

/// `fs_read`: the text of a regular file, at most [`READ_MAX`] read and
/// [`READ_TO_MODEL`] returned, cut on a character boundary with a mark.
pub fn read(root: &Path, rel: &Path) -> Result<String, FsError> {
    let (dir, name) = open_parent(root, rel)?;
    let mut file = open_regular(&dir, &name)?;
    let mut buf = Vec::new();
    (&mut file).take(READ_MAX).read_to_end(&mut buf)?;
    let total = file.metadata()?.len();
    let text = as_text(buf)?;
    let mut out = cut(&text, READ_TO_MODEL);
    if total > out.len() as u64 && out.len() == text.len() && text.len() as u64 == READ_MAX {
        out.push_str(&format!(
            "\n[... file has {total} bytes, read the first {READ_MAX}]"
        ));
    }
    Ok(out)
}

fn as_text(buf: Vec<u8>) -> Result<String, FsError> {
    if buf.iter().take(1024).any(|b| *b == 0) {
        return Err(FsError::NotText);
    }
    // A cut in the middle of a character at READ_MAX is not "not text".
    match String::from_utf8(buf) {
        Ok(s) => Ok(s),
        Err(e) if e.utf8_error().error_len().is_none() => {
            let valid = e.utf8_error().valid_up_to();
            let mut bytes = e.into_bytes();
            bytes.truncate(valid);
            Ok(String::from_utf8(bytes).unwrap_or_default())
        }
        Err(_) => Err(FsError::NotText),
    }
}

/// At most `max` bytes on a character boundary, with a mark when cut.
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

/// `fs_search`: lines containing `needle` (literal, case-sensitive) in the
/// text files under `rel`, without following links; bounded by the A-05 limits.
pub fn search(root: &Path, rel: &Path, needle: &str) -> Result<String, FsError> {
    if needle.is_empty() {
        return Err(FsError::InvalidPath);
    }
    let start = open_folder(open_root(root)?, rel)?;
    let began = Instant::now();
    let mut found = Vec::new();
    let mut files = 0usize;
    let mut stopped = None;
    let mut stack = vec![(start, PathBuf::new(), 0usize)];
    'walk: while let Some((dir, prefix, depth)) = stack.pop() {
        for entry in dir.entries()? {
            if began.elapsed() > SEARCH_TIME_MAX {
                stopped = Some("time limit");
                break 'walk;
            }
            let Ok(entry) = entry else { continue };
            let Ok(ty) = entry.file_type() else { continue };
            let name = PathBuf::from(entry.file_name());
            let path = prefix.join(&name);
            if ty.is_dir() {
                if depth + 1 < SEARCH_DEPTH_MAX
                    && let Ok(d) = dir.try_clone().map_err(FsError::from)
                    && let Ok(d) = open_folder(d, &name)
                {
                    stack.push((d, path, depth + 1));
                }
                continue;
            }
            if !ty.is_file() {
                continue;
            }
            files += 1;
            if files > SEARCH_FILES_MAX {
                stopped = Some("file limit");
                break 'walk;
            }
            let Ok(file) = open_regular(&dir, &name) else {
                continue;
            };
            if file.metadata().map(|m| m.len()).unwrap_or(u64::MAX) > SEARCH_FILE_MAX {
                continue;
            }
            let mut buf = Vec::new();
            if (&file).take(SEARCH_FILE_MAX).read_to_end(&mut buf).is_err() {
                continue;
            }
            let Ok(text) = as_text(buf) else { continue };
            for (n, line) in text.lines().enumerate() {
                if line.contains(needle) {
                    let line: String = line.chars().take(SEARCH_LINE_CHARS).collect();
                    found.push(format!("{}:{}: {line}", path.display(), n + 1));
                    if found.len() == SEARCH_MATCHES_MAX {
                        stopped = Some("match limit");
                        break 'walk;
                    }
                }
            }
        }
    }
    if found.is_empty() {
        found.push("(no match)".into());
    }
    if let Some(why) = stopped {
        found.push(format!("[... search stopped: {why}]"));
    }
    Ok(found.join("\n"))
}

/// `fs_write`: replaces or creates the file with `content`, through a temporary
/// file in the same folder and a `rename` (A-05 item 3). The parent folder must
/// exist. An existing symlink, folder or special file is refused.
pub fn write(root: &Path, rel: &Path, content: &str) -> Result<String, FsError> {
    if content.len() > WRITE_MAX {
        return Err(FsError::TooLarge);
    }
    let (dir, name) = open_parent(root, rel)?;
    let created = write_in(&dir, &name, content.as_bytes())?;
    Ok(if created {
        format!("created ({} bytes)", content.len())
    } else {
        format!("written ({} bytes)", content.len())
    })
}

/// `fs_edit`: replaces `old` by `new`, which must appear exactly once.
pub fn edit(root: &Path, rel: &Path, old: &str, new: &str) -> Result<String, FsError> {
    if old.is_empty() {
        return Err(FsError::EditNoMatch);
    }
    let (dir, name) = open_parent(root, rel)?;
    let mut file = open_regular(&dir, &name)?;
    if file.metadata()?.len() > WRITE_MAX as u64 {
        return Err(FsError::TooLarge);
    }
    let mut buf = Vec::new();
    (&mut file)
        .take(WRITE_MAX as u64 + 1)
        .read_to_end(&mut buf)?;
    let text = String::from_utf8(buf).map_err(|_| FsError::NotText)?;
    match text.matches(old).count() {
        0 => return Err(FsError::EditNoMatch),
        1 => {}
        n => return Err(FsError::EditAmbiguous(n)),
    }
    let replaced = text.replacen(old, new, 1);
    if replaced.len() > WRITE_MAX {
        return Err(FsError::TooLarge);
    }
    write_in(&dir, &name, replaced.as_bytes())?;
    Ok("edited".into())
}

/// `fs_delete`: removes a file or a symlink (the link, never what it points
/// to); folders are refused.
pub fn delete(root: &Path, rel: &Path) -> Result<String, FsError> {
    let (dir, name) = open_parent(root, rel)?;
    let meta = dir.symlink_metadata(&name)?;
    if meta.is_dir() {
        return Err(FsError::NotRegularFile);
    }
    dir.remove_file(&name)?;
    Ok("deleted".into())
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `bytes` to `name` in `folder` through a temporary sibling and a `rename`;
/// `true` if the file did not exist.
fn write_in(folder: &Dir, name: &Path, bytes: &[u8]) -> Result<bool, FsError> {
    let existing = match folder.symlink_metadata(name) {
        Ok(m) if m.is_file() => Some(m),
        Ok(_) => return Err(FsError::NotRegularFile),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let (tmp_name, mut tmp) = loop {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = format!(".oly-tmp-{}-{n}-{nanos}", std::process::id());
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        match folder.open_with(&candidate, &opts) {
            Ok(f) => break (candidate, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let result = (|| -> Result<(), FsError> {
        tmp.write_all(bytes)?;
        if let Some(m) = &existing {
            tmp.set_permissions(m.permissions())?;
        }
        tmp.sync_all()?;
        folder.rename(&tmp_name, folder, name)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = folder.remove_file(&tmp_name);
    }
    result.map(|()| existing.is_none())
}

#[cfg(test)]
mod tests;

/// Arguments of the `fs_*` tools as the model sends them; unknown fields are
/// refused. `path` is resolved with [`resolve`]; `reason` is the untrusted
/// "Por quê" of an approval card.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathArgs {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchArgs {
    pub query: String,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteArgs {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditArgs {
    pub path: String,
    pub old: String,
    pub new: String,
    #[serde(default)]
    pub reason: Option<String>,
}
