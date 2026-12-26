//! Finding the agent CLIs and asking them about their login, never installing
//! anything and never opening their credentials (HUB-03, m3-plano §4).
//!
//! Every CLI process here starts through `oly_sandbox::spawn` with a clean
//! environment: the probe sees the CLI's own folders (its [`Profile`]) and
//! nothing of the app. What the CLI prints about the account (e-mail,
//! organisation, plan) is read for one boolean and dropped here (A-31).

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use oly_domain::Vendor;
use oly_sandbox::{ExtraTcp, Gap, Level, SpawnError, SpawnPolicy};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::tools::shell::{self, Ended, ShellResult};

/// Read and execute for every CLI process (the same list as `shell_run`).
pub const SYSTEM_DIRS: &[&str] = &["/usr", "/bin", "/lib", "/lib64", "/etc"];

/// Where installers put the CLIs besides the `PATH` (relative to the home).
const HOME_BIN_DIRS: &[&str] = &[".local/bin", ".bun/bin", ".npm-global/bin", ".opencode/bin"];

/// Read only for every CLI: the runtimes read random bytes from the device
/// (Bun aborts without it).
const RUNTIME_DEVICES: &[&str] = &["/dev/urandom"];

/// `--version` never runs longer than this.
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(10);
/// A login check may reach the vendor (`agy usage` takes about 12 s).
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(30);

/// What a CLI needs of the home, measured in spike S-03 (paths relative to the home).
#[derive(Debug, Clone, Copy)]
pub struct Profile {
    /// Read only: its configuration and its login, opened by the CLI itself.
    pub config: &'static [&'static str],
    /// Read and write: sessions, caches and logs of the CLI.
    pub state: &'static [&'static str],
    /// Read only, absolute: what the runtime needs outside the home.
    pub system: &'static [&'static str],
    pub gaps: &'static [Gap],
}

/// Where OpenCode keeps its state: a private folder, never the owner's.
pub const STATE_ENV: &str = "XDG_STATE_HOME";
/// Its login check. `--standalone`: never through the owner's background service.
pub const OPENCODE_LOGIN: &[&str] = &["auth", "list", "--standalone"];

/// The profile of each CLI vendor; `None` for the API and local families.
pub fn profile(vendor: Vendor) -> Option<Profile> {
    Some(match vendor {
        Vendor::ClaudeCode => Profile {
            config: &[".claude", ".claude.json"],
            // Only the transcripts, for `--resume`. The rest it writes when it can
            // (`shell-snapshots`, `~/.claude.json`) is run or obeyed by the owner's
            // own sessions, outside the sandbox; it works without them.
            state: &[".claude/projects"],
            system: &[],
            gaps: super::CLAUDE_GAPS,
        },
        // The app's own CODEX_HOME replaces `~/.codex` (Q10); it is added by the caller.
        Vendor::Codex => Profile {
            config: &[],
            state: &[],
            system: &[],
            gaps: &[],
        },
        Vendor::Opencode => Profile {
            // Not the folder: `service.json` in it, and `~/.local/state/opencode`,
            // lead to the owner's background service, which runs commands outside
            // the sandbox. The caller gives it a state folder of its own.
            config: &[
                ".config/opencode/opencode.json",
                ".config/opencode/opencode.jsonc",
                ".config/opencode/config.json",
                ".cache/opencode",
            ],
            // Its login lives in the database there, next to everything else.
            state: &[".local/share/opencode"],
            system: &["/proc"],
            gaps: super::OPENCODE_GAPS,
        },
        // No `/dev/pts` (Q9): the agy shell tool stays off, and so does the gap.
        Vendor::Antigravity => Profile {
            config: &[".gemini"],
            state: &[".gemini/antigravity-cli"],
            system: &[],
            gaps: &[],
        },
        _ => return None,
    })
}

/// The canonical path of `exe` (a bare name): first in the `PATH`, then in
/// the installers' folders under `home`. Links are resolved, so the hash and
/// the sandbox see the real file.
pub fn find(exe: &str, path: Option<&OsStr>, home: &Path) -> Option<PathBuf> {
    let from_path = path
        .map(|p| std::env::split_paths(p).collect::<Vec<_>>())
        .unwrap_or_default();
    from_path
        .into_iter()
        .filter(|d| d.is_absolute())
        .chain(HOME_BIN_DIRS.iter().map(|d| home.join(d)))
        .map(|d| d.join(exe))
        .find(|c| is_executable(c))
        .and_then(|c| canonical(&c))
}

/// SHA-256 of the file, hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    #[allow(clippy::disallowed_methods)]
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The first `x.y.z` in a `--version` line (`2.1.357 (Claude Code)`,
/// `codex-cli 0.175.0`, `opencode v2.0.5`).
pub fn parse_version(out: &str) -> Option<String> {
    out.split(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .map(|w| w.trim_start_matches('v'))
        .find(|w| {
            let parts: Vec<_> = w.split('.').collect();
            parts.len() >= 2
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        })
        .map(str::to_owned)
}

/// Compares dotted numeric versions; missing parts count as 0.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let nums = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (nums(a), nums(b));
    let n = a.len().max(b.len());
    (0..n)
        .map(|i| a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0)))
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// What the sandbox must open so `exe` runs: its install tree and, for a
/// script, its interpreter's. A package tree (`…/node_modules/…`) opens the
/// folder that holds the outermost `node_modules`; a versioned install
/// (`…/claude/versions/2.1.357`) the folder above `versions`; anything else
/// its `bin` folder or the file alone (as `shell_run` does). A tree shared
/// with the rest of the home (`~/.local/bin/agy`) is never opened: only the file.
pub fn install_grants(exe: &Path, path: Option<&OsStr>, home: &Path) -> Vec<PathBuf> {
    // `exe` is canonical, and so must be the home it is compared with.
    #[allow(clippy::disallowed_methods)]
    let home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_owned());
    let mut grants = vec![install_root(exe, &home)];
    if let Some(interp) = interpreter(exe, path) {
        grants.push(install_root(&interp, &home));
    }
    grants
}

fn install_root(exe: &Path, home: &Path) -> PathBuf {
    // The home, `~/.local` and `~/.local/share` hold other programs' data and logins.
    let shared = home.join(".local/share");
    let own = |root: &&Path| !shared.starts_with(root);
    let comps: Vec<_> = exe.ancestors().collect();
    if let Some(nm) = comps
        .iter()
        .rev()
        .find(|a| a.file_name().is_some_and(|n| n == "node_modules"))
    {
        return nm.parent().filter(own).unwrap_or(nm).to_owned();
    }
    let Some(dir) = exe.parent() else {
        return exe.to_owned();
    };
    let root = match dir.file_name().and_then(OsStr::to_str) {
        Some("versions") => dir.parent(),
        // A `bin` inside an install prefix (`…/installation/bin/node`) needs the prefix.
        Some("bin") => dir.parent().map(|p| {
            if p == Path::new("/") || SYSTEM_DIRS.iter().any(|s| Path::new(s) == p) {
                dir
            } else {
                p
            }
        }),
        _ => None,
    };
    root.filter(own).unwrap_or(exe).to_owned()
}

/// The interpreter named on a `#!` line (`#!/usr/bin/env node` is looked up in `path`).
fn interpreter(exe: &Path, path: Option<&OsStr>) -> Option<PathBuf> {
    #[allow(clippy::disallowed_methods)]
    let mut f = std::fs::File::open(exe).ok()?;
    let mut head = [0u8; 256];
    let n = f.read(&mut head).ok()?;
    let line = std::str::from_utf8(head[..n].strip_prefix(b"#!")?)
        .ok()?
        .lines()
        .next()?;
    let mut words = line.split_whitespace();
    let first = words.next()?;
    let target = if Path::new(first).file_name().is_some_and(|n| n == "env") {
        let name = words.find(|w| !w.starts_with('-'))?;
        std::env::split_paths(path?)
            .filter(|d| d.is_absolute())
            .map(|d| d.join(name))
            .find(|c| is_executable(c))?
    } else {
        PathBuf::from(first)
    };
    canonical(&target)
}

/// The sandbox of a probe: the system, the install tree, the CLI's own folders.
pub fn probe_policy(
    exe: &Path,
    path: Option<&OsStr>,
    home: &Path,
    profile: &Profile,
    network: bool,
) -> SpawnPolicy {
    let existing = |rel: &&str| {
        let p = home.join(rel);
        p.exists().then_some(p)
    };
    SpawnPolicy {
        read_exec: SYSTEM_DIRS.iter().map(PathBuf::from).collect(),
        read_write: profile
            .state
            .iter()
            .filter_map(existing)
            // Bun opens it again for writing, besides the inherited descriptor.
            .chain(std::iter::once(PathBuf::from("/dev/null")))
            .collect(),
        read_only: install_grants(exe, path, home)
            .into_iter()
            .chain(profile.config.iter().filter_map(existing))
            .chain(
                RUNTIME_DEVICES
                    .iter()
                    .chain(profile.system)
                    .map(PathBuf::from),
            )
            .collect(),
        network,
        tcp: if profile.gaps.contains(&Gap::NoNetworkFilter) {
            ExtraTcp::Any
        } else {
            ExtraTcp::None
        },
        envs: vec![],
        limits: oly_sandbox::Limits::CLI,
    }
}

/// Runs `exe args` under `policy` in `cwd` for at most `timeout`.
pub async fn probe(
    exe: &Path,
    args: &[&str],
    cwd: &Path,
    policy: &SpawnPolicy,
    timeout: Duration,
) -> Result<ShellResult, SpawnError> {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    shell::run(
        exe,
        &args,
        cwd,
        policy,
        Level::Unavailable,
        timeout,
        &CancellationToken::new(),
    )
    .await
}

/// `claude auth status --json`: only `loggedIn` is read.
pub fn claude_logged_in(r: &ShellResult) -> Option<bool> {
    super::claude::parse_auth_status(r.stdout.trim())
}

/// `opencode auth list`: one line per provider and method, `stored` on the
/// ones with a credential. Exit other than 0 says nothing.
pub fn opencode_logged_in(r: &ShellResult) -> Option<bool> {
    if r.ended != Ended::Exited(0) {
        return None;
    }
    Some(opencode_stored(r).next().is_some())
}

/// OpenCode holds a claude.ai login (its Anthropic OAuth plugin): a third-party
/// tool reusing the subscription, which the core refuses (SRS §8.3, rule 2).
pub fn opencode_has_anthropic_oauth(r: &ShellResult) -> bool {
    opencode_stored(r).any(|l| l.starts_with("Anthropic") && l.contains("OAuth"))
}

fn opencode_stored(r: &ShellResult) -> impl Iterator<Item = String> + '_ {
    r.stdout
        .lines()
        .map(|l| strip_ansi(l).trim().to_owned())
        .filter(|l| l.split_whitespace().any(|w| w == "stored"))
}

/// `agy usage --json`: `status == "SUCCESS"` is logged in.
pub fn agy_logged_in(r: &ShellResult) -> Option<bool> {
    let v: Value = serde_json::from_str(r.stdout.trim()).ok()?;
    Some(v["status"].as_str() == Some("SUCCESS"))
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // CSI: ESC [ ... final byte in @..~
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn canonical(p: &Path) -> Option<PathBuf> {
    #[allow(clippy::disallowed_methods)]
    std::fs::canonicalize(p).ok().filter(|c| is_executable(c))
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

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures in the temp dir
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_each_cli_line() {
        assert_eq!(
            parse_version("2.1.357 (Claude Code)").as_deref(),
            Some("2.1.357")
        );
        assert_eq!(
            parse_version("codex-cli 0.175.0").as_deref(),
            Some("0.175.0")
        );
        assert_eq!(parse_version("opencode v2.0.5").as_deref(), Some("2.0.5"));
        assert_eq!(parse_version("1.5.28\n").as_deref(), Some("1.5.28"));
        assert_eq!(parse_version("no version here"), None);
    }

    #[test]
    fn versions_compare_by_number() {
        use std::cmp::Ordering::*;
        assert_eq!(version_cmp("2.1.357", "2.1.347"), Greater);
        assert_eq!(version_cmp("0.9", "0.10"), Less);
        assert_eq!(version_cmp("1.5", "1.5.0"), Equal);
    }

    #[test]
    fn install_roots_open_the_package_tree_not_the_home() {
        for (exe, root) in [
            (
                "/h/.bun/install/global/node_modules/@openai/codex/bin/codex.js",
                "/h/.bun/install/global",
            ),
            (
                "/h/.local/share/claude/versions/2.1.357",
                "/h/.local/share/claude",
            ),
            (
                "/h/.local/share/fnm/node-versions/v24/installation/bin/node",
                "/h/.local/share/fnm/node-versions/v24/installation",
            ),
            ("/h/.opencode/bin/opencode", "/h/.opencode"),
            // A system bin stays the bin, never `/usr`; a loose file stays the file.
            ("/usr/bin/node", "/usr/bin"),
            ("/h/.local/agy", "/h/.local/agy"),
            // Folders shared with the rest of the home are never opened whole.
            ("/h/.local/bin/agy", "/h/.local/bin/agy"),
            ("/h/bin/agy", "/h/bin/agy"),
            (
                "/h/.local/share/versions/1.0",
                "/h/.local/share/versions/1.0",
            ),
            ("/h/node_modules/x/cli.js", "/h/node_modules"),
        ] {
            assert_eq!(
                install_root(Path::new(exe), Path::new("/h")),
                Path::new(root),
                "{exe}"
            );
        }
    }

    /// What the owner's own sessions run or connect to stays out of reach.
    #[test]
    fn no_profile_opens_a_way_out_of_the_sandbox() {
        let open = |v| {
            let p = profile(v).unwrap();
            (p.config, p.state)
        };
        let (_, claude) = open(Vendor::ClaudeCode);
        assert_eq!(claude, [".claude/projects"]);
        let (config, state) = open(Vendor::Opencode);
        for secret in [
            ".config/opencode/service.json",
            ".local/state/opencode/service.json",
        ] {
            assert!(
                !config
                    .iter()
                    .chain(state)
                    .any(|p| Path::new(secret).starts_with(p)),
                "{secret}"
            );
        }
        assert!(!state.contains(&".cache/opencode"), "it holds code");
    }

    #[cfg(unix)]
    #[test]
    fn a_home_behind_a_link_is_still_the_home() {
        let dir = tempfile_dir();
        let bin = dir.join("real/.local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("agy");
        write_exec(&exe, b"\x7fELF");
        let home = dir.join("home");
        std::os::unix::fs::symlink(dir.join("real"), &home).unwrap();
        assert_eq!(install_grants(&exe, None, &home), [exe]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_script_brings_its_interpreter() {
        let dir = tempfile_dir();
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let node = bin.join("node");
        write_exec(&node, b"\x7fELF");
        let script = dir.join("node_modules/tool/cli.js");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        write_exec(&script, b"#!/usr/bin/env node\nconsole.log(1)\n");
        let path = std::env::join_paths([&bin]).unwrap();
        let grants = install_grants(&script, Some(&path), Path::new("/h"));
        assert_eq!(grants[0], dir);
        assert_eq!(grants[1], dir, "node's prefix is the same temp dir here");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn login_answers_keep_only_the_boolean() {
        let r = |out: &str, code: i32| ShellResult {
            ended: Ended::Exited(code),
            stdout: out.to_owned(),
            stderr: String::new(),
            truncated: false,
        };
        assert_eq!(
            claude_logged_in(&r(r#"{"loggedIn":true,"email":"x@y"}"#, 0)),
            Some(true)
        );
        assert_eq!(
            claude_logged_in(&r(r#"{"loggedIn":false}"#, 1)),
            Some(false)
        );
        assert_eq!(claude_logged_in(&r("not json", 0)), None);
        let none = "\u{1b}[90mDeepSeek\u{1b}[0m   API key\nOpenAI   API key\n";
        assert_eq!(opencode_logged_in(&r(none, 0)), Some(false));
        let some = "Anthropic   OAuth   stored\nOpenCode   Default   stored\nOpenAI   API key\n";
        assert_eq!(opencode_logged_in(&r(some, 0)), Some(true));
        assert!(opencode_has_anthropic_oauth(&r(some, 0)));
        assert!(!opencode_has_anthropic_oauth(&r(
            "OpenCode   Default   stored\n",
            0
        )));
        assert_eq!(opencode_logged_in(&r("", 1)), None);
        assert_eq!(agy_logged_in(&r(r#"{"status":"SUCCESS"}"#, 0)), Some(true));
        assert_eq!(
            agy_logged_in(&r(r#"{"status":"UNAUTHENTICATED"}"#, 0)),
            Some(false)
        );
    }

    /// Manual: `cargo test -p oly-agents --lib real_clis -- --ignored --nocapture`.
    /// Prints only the version and the login boolean of each installed CLI.
    #[tokio::test]
    #[ignore = "runs the CLIs installed on this machine"]
    async fn real_clis_answer_inside_the_sandbox() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let path = std::env::var_os("PATH");
        let cwd = std::env::temp_dir();
        for (vendor, exe, login) in [
            (
                Vendor::ClaudeCode,
                "claude",
                &["auth", "status", "--json"][..],
            ),
            (Vendor::Opencode, "opencode", OPENCODE_LOGIN),
            (Vendor::Antigravity, "agy", &["usage", "--json"][..]),
            (Vendor::Codex, "codex", &[][..]),
        ] {
            let Some(found) = find(exe, path.as_deref(), &home) else {
                println!("{exe}: not found");
                continue;
            };
            let prof = profile(vendor).unwrap();
            let pol = probe_policy(&found, path.as_deref(), &home, &prof, false);
            let v = probe(&found, &["--version"], &cwd, &pol, VERSION_TIMEOUT)
                .await
                .unwrap();
            let version = parse_version(&v.stdout);
            let logged = if login.is_empty() {
                None
            } else {
                let mut pol = probe_policy(&found, path.as_deref(), &home, &prof, true);
                let state = tempfile_dir();
                pol.read_write.push(state.clone());
                pol.envs
                    .push((STATE_ENV.into(), state.to_string_lossy().into()));
                let r = probe(&found, login, &cwd, &pol, LOGIN_TIMEOUT)
                    .await
                    .unwrap();
                match vendor {
                    Vendor::ClaudeCode => claude_logged_in(&r),
                    Vendor::Opencode => opencode_logged_in(&r),
                    _ => agy_logged_in(&r),
                }
            };
            println!(
                "{exe}: version {version:?}, ended {:?}, logged in {logged:?}",
                v.ended
            );
        }
    }

    fn tempfile_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "oly-detect-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        // canonical, so the comparison with resolved paths holds
        std::fs::canonicalize(d).unwrap()
    }

    fn write_exec(p: &Path, body: &[u8]) {
        std::fs::write(p, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}
