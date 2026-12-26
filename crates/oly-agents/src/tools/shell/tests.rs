#![allow(clippy::disallowed_methods)]

use super::*;

fn argv(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| s.to_string()).collect()
}

#[test]
fn shell_syntax_is_detected_only_to_ask() {
    assert!(!shell_syntax(&argv(&["git", "status"])));
    assert!(!shell_syntax(&argv(&["pnpm", "test", "--", "-t", "a b"])));
    for yes in [
        &["bash", "-c", "ls"][..],
        &["/bin/sh", "x.sh"],
        &["cmd.exe", "/c", "dir"],
        &["git", "log", "|", "head"],
        &["echo", "a;rm x"],
        &["echo", "$(id)"],
        &["echo", "${HOME}"],
        &["cat", "a", ">", "b"],
        &["echo", "`id`"],
    ] {
        assert!(shell_syntax(&argv(yes)), "{yes:?}");
    }
}

#[test]
fn args_refuse_unknown_fields_and_clamp_the_timeout() {
    let a: ShellArgs = serde_json::from_str(r#"{"argv":["ls"]}"#).unwrap();
    assert_eq!(a.timeout(), DEFAULT_TIMEOUT);
    assert!(!a.network);
    let long: ShellArgs = serde_json::from_str(r#"{"argv":["ls"],"timeout_s":999999}"#).unwrap();
    assert_eq!(long.timeout(), MAX_TIMEOUT);
    // The agent never chooses another agent or the sandbox (A-19).
    assert!(serde_json::from_str::<ShellArgs>(r#"{"argv":["ls"],"agent_id":"x"}"#).is_err());
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oly-shell-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn policy(cwd: &Path) -> SpawnPolicy {
        SpawnPolicy {
            read_exec: ["/usr", "/bin", "/lib", "/lib64", "/etc"]
                .into_iter()
                .map(PathBuf::from)
                .filter(|p| p.exists())
                .collect(),
            read_write: vec![cwd.to_owned(), "/dev/null".into()],
            read_only: vec![],
            network: false,
            tcp: oly_sandbox::ExtraTcp::None,
            envs: vec![],
            limits: oly_sandbox::Limits::AGENT,
        }
    }

    /// A-05: a program swapped for a link between its resolution and the start
    /// does not open what the link points to; unswapped, it runs.
    #[tokio::test]
    async fn a_program_swapped_for_a_link_opens_nothing() {
        let dir = std::fs::canonicalize(scratch("swap")).unwrap();
        let (proj, secret) = (dir.join("proj"), dir.join("secret"));
        std::fs::create_dir_all(proj.join("bin")).unwrap();
        std::fs::create_dir_all(&secret).unwrap();
        std::fs::write(secret.join("key"), "PRIVATE").unwrap();
        let (file, bin) = (proj.join("run"), proj.join("bin/run"));
        // Not a copy of `cat`: on some systems it is one binary that goes by its name.
        for p in [&file, &bin] {
            std::fs::write(p, "#!/bin/sh\nexec /usr/bin/cat \"$1\"\n").unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let read = async |allowed: &Path, program: &Path, what: &Path| {
            let mut p = policy(&proj);
            allow_program(&mut p, allowed);
            let args = argv(&[&what.to_string_lossy()]);
            let (min, cancel) = (oly_sandbox::Level::Unavailable, CancellationToken::new());
            run(program, &args, &proj, &p, min, DEFAULT_TIMEOUT, &cancel)
                .await
                .is_ok_and(|r| r.to_model().contains("PRIVATE"))
        };
        std::fs::write(proj.join("own"), "PRIVATE").unwrap();
        assert!(read(&file, &file, &proj.join("own")).await, "it runs");
        assert!(
            read(&bin, &bin, &proj.join("own")).await,
            "and in a bin folder"
        );
        let key = secret.join("key");
        let cat = Path::new("/usr/bin/cat");
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&key, &file).unwrap();
        assert!(!read(&file, cat, &key).await, "the file behind the link");
        std::fs::remove_dir_all(proj.join("bin")).unwrap();
        std::os::unix::fs::symlink(&secret, proj.join("bin")).unwrap();
        assert!(!read(&bin, cat, &key).await, "the folder behind the link");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn programs_resolve_through_the_clean_path() {
        let dir = scratch("resolve");
        let echo = resolve_program("echo", &dir, &[]).expect("echo on PATH");
        assert!(echo.is_absolute());
        // A program in an agent folder is not found by name (the clean PATH
        // filter itself is tested in oly-sandbox: `safe_path`).
        let planted = dir.join("bin");
        std::fs::create_dir_all(&planted).unwrap();
        std::fs::write(planted.join("oly-planted"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(
            planted.join("oly-planted"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        assert_eq!(
            resolve_program("oly-planted", &dir, std::slice::from_ref(&dir)),
            None
        );
        // A relative path with a separator is taken from the cwd.
        let local = resolve_program("./bin/oly-planted", &dir, &[]).unwrap();
        assert_eq!(local, planted.join("oly-planted").canonicalize().unwrap());
        assert_eq!(resolve_program("no-such-program-oly", &dir, &[]), None);
    }

    #[tokio::test]
    async fn runs_without_a_shell_and_captures_both_streams() {
        let dir = scratch("run");
        let cancel = CancellationToken::new();
        let echo = resolve_program("echo", &dir, &[]).unwrap();
        // `;` and `$(id)` reach echo as plain text: no shell ran.
        let r = run(
            &echo,
            &argv(&["a;", "$(id)"]),
            &dir,
            &policy(&dir),
            Level::Unavailable,
            DEFAULT_TIMEOUT,
            &cancel,
        )
        .await
        .unwrap();
        assert_eq!(r.ended, Ended::Exited(0));
        assert_eq!(r.stdout, "a; $(id)\n");
        assert!(!r.is_error());

        let ls = resolve_program("ls", &dir, &[]).unwrap();
        let r = run(
            &ls,
            &argv(&["/no/such/oly"]),
            &dir,
            &policy(&dir),
            Level::Unavailable,
            DEFAULT_TIMEOUT,
            &cancel,
        )
        .await
        .unwrap();
        assert!(matches!(r.ended, Ended::Exited(c) if c != 0));
        assert!(!r.stderr.is_empty());
        assert!(r.to_model().starts_with("exit code"));
    }

    #[tokio::test]
    async fn timeout_and_cancel_kill_the_tree() {
        let dir = scratch("kill");
        let sleep = resolve_program("sleep", &dir, &[]).unwrap();
        let cancel = CancellationToken::new();
        let r = run(
            &sleep,
            &argv(&["30"]),
            &dir,
            &policy(&dir),
            Level::Unavailable,
            Duration::from_millis(300),
            &cancel,
        )
        .await
        .unwrap();
        assert_eq!(r.ended, Ended::TimedOut);
        // Output that arrived before the timeout is kept.
        let ping = resolve_program("sh", &dir, &[]).unwrap();
        let r = run(
            &ping,
            &argv(&["-c", "echo early; exec sleep 30"]),
            &dir,
            &policy(&dir),
            Level::Unavailable,
            Duration::from_millis(500),
            &cancel,
        )
        .await
        .unwrap();
        assert_eq!((r.ended, r.stdout.as_str()), (Ended::TimedOut, "early\n"));

        let c2 = CancellationToken::new();
        let c3 = c2.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            c3.cancel();
        });
        let started = std::time::Instant::now();
        let r = run(
            &sleep,
            &argv(&["30"]),
            &dir,
            &policy(&dir),
            Level::Unavailable,
            DEFAULT_TIMEOUT,
            &c2,
        )
        .await
        .unwrap();
        assert_eq!(r.ended, Ended::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn output_is_capped_and_cut_for_the_model() {
        let dir = scratch("cap");
        let head = resolve_program("head", &dir, &[]).unwrap();
        // 5 MiB of zero bytes: past OUTPUT_MAX, read to the end without blocking.
        let mut p = policy(&dir);
        p.read_only.push("/dev/zero".into());
        let r = run(
            &head,
            &argv(&["-c", "5242880", "/dev/zero"]),
            &dir,
            &p,
            Level::Unavailable,
            DEFAULT_TIMEOUT,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(r.ended, Ended::Exited(0));
        assert!(r.truncated);
        assert!(r.to_model().len() < TO_MODEL + 128);
    }
}

#[test]
fn only_a_bin_folder_is_opened_around_the_program() {
    let grant = |p: &str| program_grant(Path::new(p));
    assert_eq!(
        grant("/home/u/.local/bin/uvx"),
        Path::new("/home/u/.local/bin")
    );
    assert_eq!(grant("/home/u/run.sh"), Path::new("/home/u/run.sh"));
}
