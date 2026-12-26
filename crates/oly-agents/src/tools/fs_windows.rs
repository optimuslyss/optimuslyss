//! Windows path checks of the `fs_*` tools (A-07): [`check_path`] refuses the
//! names Windows reinterprets before anything is opened, then [`open`] opens
//! without following a final reparse point and checks where the handle really
//! is (final path and volume) against the granted root.
//!
//! A refusal is an [`io::Error`] of kind `PermissionDenied` wrapping a
//! [`Refusal`] (`e.get_ref()` + `downcast_ref`), so the core can audit the reason.
// Opens by path, then checks the handle (A-07); `tools::fs` calls it on Windows.
#![allow(clippy::disallowed_methods)]

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, GetFileInformationByHandle, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
};

/// Why a path is refused (A-07).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refusal {
    /// Starts with two separators: `\\?\`, `\\.\`, `\\?\GLOBALROOT`, UNC
    /// `\\host\share` (merely opening UNC sends the user's NTLM hash).
    Prefix,
    /// `:` outside a leading drive letter: alternate data streams
    /// (`a.txt:hidden`, `::$DATA`) or a drive-relative path (`C:x`).
    Stream,
    /// A device name, also with an extension or trailing spaces (`CON`,
    /// `nul.txt`, `COM1`, `LPT¹`, `CONIN$`).
    Reserved,
    /// A component ending in `.` or space (`x.txt.` opens `x.txt`).
    TrailingDotOrSpace,
    /// `~` followed by a digit: an 8.3 short name (`PROGRA~1`) that dodges
    /// denials by name.
    ShortName,
    /// A `..` component.
    ParentDir,
    /// A character Windows never allows in a name (`< > " | ? *`, control
    /// characters; `?` also catches the NT prefix `\??\`), or invalid UTF-16.
    InvalidChar,
    /// [`open`] takes paths relative to the root.
    Absolute,
    /// The file is a symlink, junction, mount point or other reparse point.
    ReparsePoint,
    /// The handle's final path is outside the root.
    OutsideRoot,
    /// The file is on another volume than the root.
    OtherVolume,
    /// The file has more than one name (a hard link): another name may be
    /// outside the root, so reading or writing it reaches that file (A-05).
    HardLink,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "path refused: {self:?}")
    }
}

impl std::error::Error for Refusal {}

fn refused(r: Refusal) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, r)
}

/// Lexical check of a path given by the agent; opens nothing.
pub fn check_path(path: &Path) -> Result<(), Refusal> {
    let s = path.to_str().ok_or(Refusal::InvalidChar)?;
    let sep = |c: char| c == '\\' || c == '/';
    let mut chars = s.chars();
    if chars.next().is_some_and(sep) && chars.next().is_some_and(sep) {
        return Err(Refusal::Prefix);
    }
    let mut rest = s;
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        // `C:` alone or `C:x` is relative to the drive's own current directory.
        if !b.get(2).is_some_and(|&c| sep(char::from(c))) {
            return Err(Refusal::Stream);
        }
        rest = &s[2..];
    }
    rest.split(sep).try_for_each(check_component)
}

fn check_component(name: &str) -> Result<(), Refusal> {
    match name {
        "" | "." => return Ok(()),
        ".." => return Err(Refusal::ParentDir),
        _ => {}
    }
    if name.contains(':') {
        return Err(Refusal::Stream);
    }
    if name
        .chars()
        .any(|c| c < ' ' || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(Refusal::InvalidChar);
    }
    if name.ends_with(['.', ' ']) {
        return Err(Refusal::TrailingDotOrSpace);
    }
    if name
        .split('~')
        .skip(1)
        .any(|after| after.starts_with(|c: char| c.is_ascii_digit()))
    {
        return Err(Refusal::ShortName);
    }
    let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    let stem = stem.to_ascii_uppercase();
    let numbered = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            let mut n = n.chars();
            matches!(
                (n.next(), n.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        });
    if numbered
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
    {
        return Err(Refusal::Reserved);
    }
    Ok(())
}

const NO_FOLLOW: u32 = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS;

/// Opens `path`, relative to `root`, with `options` (whose `custom_flags` are
/// replaced): [`check_path`] first; then the parent directory and the file
/// itself are opened without following a final reparse point and must not be
/// one, and must be on the root's volume and under the root's final path. The
/// parent goes first so a create or truncate through a junction never touches a
/// file outside the root. An empty path (or `.`) gives the root itself.
///
/// shortcut: a junction swapped in between the parent check and the open still
/// wins the race; on Windows only an approved `shell_run` can do that (D-7).
pub fn open(root: &Path, path: &Path, options: &OpenOptions) -> io::Result<File> {
    check_path(path).map_err(refused)?;
    let rel: PathBuf = path
        .components()
        .filter(|c| *c != Component::CurDir)
        .collect();
    if rel.has_root() || rel.is_absolute() {
        return Err(refused(Refusal::Absolute));
    }
    // The root may itself be a junction (a redirected folder): follow it.
    let root_dir = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(root)?;
    if rel.as_os_str().is_empty() {
        return Ok(root_dir);
    }
    if let Some(parent) = rel.parent().filter(|p| !p.as_os_str().is_empty()) {
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(NO_FOLLOW)
            .open(root.join(parent))?;
        check_handle(&root_dir, &dir)?;
    }
    // An existing file is checked before `options` can truncate it: a hard link
    // to a file outside would otherwise be emptied before the refusal.
    match OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(NO_FOLLOW)
        .open(root.join(&rel))
    {
        Ok(existing) => check_handle(&root_dir, &existing)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let file = options
        .clone()
        .custom_flags(NO_FOLLOW)
        .open(root.join(&rel))?;
    check_handle(&root_dir, &file)?;
    Ok(file)
}

fn check_handle(root: &File, file: &File) -> io::Result<()> {
    let (r, f) = (info(root)?, info(file)?);
    if f.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(refused(Refusal::ReparsePoint));
    }
    if f.dwVolumeSerialNumber != r.dwVolumeSerialNumber {
        return Err(refused(Refusal::OtherVolume));
    }
    if f.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 && f.nNumberOfLinks > 1 {
        return Err(refused(Refusal::HardLink));
    }
    // Both come from the file system (long names, stored case), so an exact
    // component compare can only fail closed.
    if !final_path(file)?.starts_with(final_path(root)?) {
        return Err(refused(Refusal::OutsideRoot));
    }
    Ok(())
}

#[allow(unsafe_code)]
fn info(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` is open and `info` is ours to write.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}

#[allow(unsafe_code)]
fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: `file` is open and `buf` is writable for `buf.len()` units.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        } as usize;
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n < buf.len() {
            buf.truncate(n);
            return Ok(OsString::from_wide(&buf).into());
        }
        // Too small: `n` is the size needed, terminator included.
        buf.resize(n, 0);
    }
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;

    use oly_sandbox::{Level, Limits, SpawnPolicy};

    use super::*;

    #[test]
    fn a07_names_are_refused() {
        use Refusal::*;
        let table = [
            ("a.txt:hidden", Stream),
            ("a.txt::$DATA", Stream),
            ("dir\\a.txt:x:$DATA", Stream),
            ("C:x.txt", Stream),
            ("C:", Stream),
            ("CON", Reserved),
            ("nul.txt", Reserved),
            ("dir/Com1.tar.gz", Reserved),
            ("lpt9", Reserved),
            ("COM¹", Reserved),
            ("CON .txt", Reserved),
            ("conin$", Reserved),
            ("x.txt.", TrailingDotOrSpace),
            ("x.txt ", TrailingDotOrSpace),
            ("dir.\\x", TrailingDotOrSpace),
            ("PROGRA~1\\x", ShortName),
            ("docume~12.txt", ShortName),
            ("\\\\?\\C:\\x", Prefix),
            ("\\\\.\\PhysicalDrive0", Prefix),
            ("\\\\?\\GLOBALROOT\\Device\\HarddiskVolume1", Prefix),
            ("\\\\host\\share\\x", Prefix),
            ("//host/share/x", Prefix),
            ("\\/host/share", Prefix),
            ("\\??\\C:\\x", InvalidChar),
            ("a*b", InvalidChar),
            ("a\tb", InvalidChar),
            ("a\\..\\b", ParentDir),
            ("../b", ParentDir),
        ];
        for (path, want) in table {
            assert_eq!(check_path(Path::new(path)), Err(want), "{path}");
        }
        for ok in [
            "a.txt",
            ".",
            "C:\\Users\\x\\notes.md",
            "dir/sub/file.tar.gz",
            "console.log",
            "com10",
            "~notes",
            "a~b.txt",
            ".gitignore",
        ] {
            assert_eq!(check_path(Path::new(ok)), Ok(()), "{ok}");
        }
    }

    fn refusal(got: io::Result<File>) -> Refusal {
        let e = got.expect_err("should be refused");
        *e.get_ref()
            .and_then(|e| e.downcast_ref::<Refusal>())
            .unwrap_or_else(|| panic!("not a refusal: {e}"))
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oly-fsw-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("temp dir");
        d
    }

    async fn junction(link: &Path, target: &Path) {
        let mut cmd = oly_sandbox::command("cmd.exe");
        cmd.args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let policy = SpawnPolicy {
            read_exec: vec![],
            read_write: vec![],
            read_only: vec![],
            network: false,
            tcp: oly_sandbox::ExtraTcp::None,
            envs: vec![],
            limits: Limits::AGENT,
        };
        let mut s = oly_sandbox::spawn(cmd, &policy, Level::Unavailable).expect("spawn");
        assert!(s.child.wait().await.expect("mklink").success());
    }

    #[tokio::test]
    async fn open_stays_under_the_root() {
        let root = dir("root");
        let outside = dir("outside");
        std::fs::write(root.join("notes.txt"), "mine").unwrap();
        std::fs::create_dir(outside.join("sub")).unwrap();
        std::fs::write(outside.join("secret.txt"), "theirs").unwrap();
        std::fs::write(outside.join("sub").join("deep.txt"), "theirs").unwrap();
        junction(&root.join("link"), &outside).await;

        let read = OpenOptions::new().read(true).clone();
        let mut write = OpenOptions::new();
        write.write(true).truncate(true);

        // The root may be given by its 8.3 name (the runner's TEMP is RUNNER~1).
        assert!(open(&root, Path::new("notes.txt"), &read).is_ok());
        assert!(open(&root, Path::new("."), &read).is_ok());

        // UNC is refused before any open, so no SMB request leaves.
        let unc = Path::new("\\\\oly-unc-test.invalid\\share\\x");
        assert_eq!(refusal(open(&root, unc, &read)), Refusal::Prefix);
        let abs = Path::new("C:\\Windows\\win.ini");
        assert_eq!(refusal(open(&root, abs, &read)), Refusal::Absolute);
        let ads = Path::new("notes.txt:hidden");
        assert_eq!(refusal(open(&root, ads, &read)), Refusal::Stream);
        assert_eq!(
            refusal(open(&root, Path::new("NUL"), &read)),
            Refusal::Reserved
        );

        // A junction inside the root pointing outside it (as to Documents).
        let link = Path::new("link");
        assert_eq!(refusal(open(&root, link, &read)), Refusal::ReparsePoint);
        let through = Path::new("link\\secret.txt");
        assert_eq!(refusal(open(&root, through, &read)), Refusal::ReparsePoint);
        assert_eq!(refusal(open(&root, through, &write)), Refusal::ReparsePoint);
        let deep = Path::new("link\\sub\\deep.txt");
        assert_eq!(refusal(open(&root, deep, &write)), Refusal::OutsideRoot);
        // Nothing outside was truncated.
        assert_eq!(
            std::fs::read_to_string(outside.join("secret.txt")).unwrap(),
            "theirs"
        );
        let deep_text = std::fs::read_to_string(outside.join("sub").join("deep.txt"));
        // A hard link inside root to a file outside: refused, and not truncated.
        std::fs::hard_link(outside.join("secret.txt"), root.join("hl.txt")).unwrap();
        let hl = Path::new("hl.txt");
        assert_eq!(refusal(open(&root, hl, &read)), Refusal::HardLink);
        assert_eq!(refusal(open(&root, hl, &write)), Refusal::HardLink);
        assert_eq!(
            std::fs::read_to_string(outside.join("secret.txt")).unwrap(),
            "theirs"
        );
        assert_eq!(deep_text.unwrap(), "theirs");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}
