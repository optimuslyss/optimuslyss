//! A-05: the escape table and the race test. Fixtures are made with `std::fs`
//! (the lint only targets the tool code).
#![allow(clippy::disallowed_methods)]

use super::*;
use std::fs as stdfs;

/// A root with `notes.txt`, and an `outside` folder next to it with a secret.
fn setup(name: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("oly-fs-{name}-{}", std::process::id()));
    let _ = stdfs::remove_dir_all(&base);
    let (root, outside) = (base.join("root"), base.join("outside"));
    stdfs::create_dir_all(root.join("sub")).unwrap();
    stdfs::create_dir_all(&outside).unwrap();
    stdfs::write(root.join("notes.txt"), "mine\nsecond line\n").unwrap();
    stdfs::write(outside.join("secret.txt"), "theirs").unwrap();
    (root, outside)
}

fn code<T: std::fmt::Debug>(r: Result<T, FsError>) -> &'static str {
    r.expect_err("must fail").code()
}

/// An absolute path on this platform (`/a/b` or `C:\\a\\b`).
fn abs(parts: &[&str]) -> PathBuf {
    let mut p = PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" });
    p.extend(parts);
    p
}

#[test]
fn resolve_splits_and_refuses() {
    let work = abs(&["data", "agents", "a1", "work"]);
    let roots = vec![
        abs(&["home", "u", "proj"]),
        abs(&["home", "u", "proj", "web"]),
    ];
    let s = |p: PathBuf| p.to_str().unwrap().to_owned();
    assert_eq!(
        resolve("src/a.rs", &work, &roots).unwrap(),
        (work.clone(), PathBuf::from("src").join("a.rs"))
    );
    // The longest granted folder wins.
    assert_eq!(
        resolve(
            &s(abs(&["home", "u", "proj", "web", "x.ts"])),
            &work,
            &roots
        )
        .unwrap(),
        (abs(&["home", "u", "proj", "web"]), PathBuf::from("x.ts"))
    );
    assert_eq!(
        resolve("./a/./b", &work, &roots).unwrap().1,
        PathBuf::from("a").join("b")
    );
    let dotdot = s(abs(&["home", "u", "proj", "..", "etc", "passwd"]));
    for bad in ["", "a\0b", "../x", "a/../../b", dotdot.as_str()] {
        assert_eq!(code(resolve(bad, &work, &roots)), "invalid_path", "{bad:?}");
    }
    let etc = s(abs(&["etc", "passwd"]));
    assert_eq!(code(resolve(&etc, &work, &roots)), "outside_grants");
    let sibling = s(abs(&["home", "u", "projX", "a"]));
    assert_eq!(code(resolve(&sibling, &work, &roots)), "outside_grants");
}

#[cfg(unix)]
#[test]
fn escape_table() {
    use std::os::unix::fs::symlink;
    let (root, outside) = setup("escape");
    symlink("/etc/passwd", root.join("passwd")).unwrap();
    symlink(&outside, root.join("out")).unwrap();
    symlink("..", root.join("parent")).unwrap();
    symlink("/dev/zero", root.join("zero")).unwrap();
    mkfifo(&root.join("fifo"));

    // Plain read works.
    assert!(
        read(&root, Path::new("notes.txt"))
            .unwrap()
            .starts_with("mine")
    );
    // `..` and absolute are refused before any open (resolve), and cap-std refuses them too.
    assert_ne!(code(read(&root, Path::new("../outside/secret.txt"))), "ok");
    assert_ne!(code(read(&root, Path::new("/etc/passwd"))), "ok");
    // Symlinks as the last component: never followed.
    assert_eq!(code(read(&root, Path::new("passwd"))), "not_regular_file");
    assert_eq!(code(read(&root, Path::new("zero"))), "not_regular_file");
    // Through a symlink to a folder outside, or to the parent: refused by the kernel.
    assert!(read(&root, Path::new("out/secret.txt")).is_err());
    assert!(read(&root, Path::new("parent/outside/secret.txt")).is_err());
    assert!(read(&root, Path::new("parent/root/notes.txt")).is_err());
    // A FIFO neither blocks nor reads.
    assert_eq!(code(read(&root, Path::new("fifo"))), "not_regular_file");
    // Listing does not follow links.
    let l = list(&root, Path::new("")).unwrap();
    assert!(l.contains("out (link, not followed)") && l.contains("notes.txt"));
    assert_eq!(code(list(&root, Path::new("out"))), "not_a_folder");
    // Writes through or onto links are refused; nothing outside changes.
    assert!(write(&root, Path::new("out/secret.txt"), "pwned").is_err());
    assert_eq!(
        code(write(&root, Path::new("passwd"), "pwned")),
        "not_regular_file"
    );
    assert!(edit(&root, Path::new("out/secret.txt"), "theirs", "pwned").is_err());
    assert!(delete(&root, Path::new("out/secret.txt")).is_err());
    // Deleting the link removes the link only.
    delete(&root, Path::new("out")).unwrap();
    assert_eq!(
        stdfs::read_to_string(outside.join("secret.txt")).unwrap(),
        "theirs"
    );
    assert_eq!(
        stdfs::read_to_string("/etc/passwd")
            .map(|s| s.is_empty())
            .ok(),
        Some(false)
    );
}

/// coreutils `mkfifo`, started the only way processes start (`oly_sandbox::command`).
#[cfg(unix)]
fn mkfifo(path: &Path) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let ok = rt.block_on(async {
        let mut cmd = oly_sandbox::command("mkfifo");
        cmd.arg(path);
        cmd.status().await.map(|s| s.success())
    });
    assert!(ok.unwrap());
}

#[test]
fn hard_link_to_outside_is_replaced_not_written_through() {
    let (root, outside) = setup("hardlink");
    stdfs::hard_link(outside.join("secret.txt"), root.join("hl.txt")).unwrap();
    // Reading through a hard link is allowed (pnpm uses them), the audit records it.
    assert_eq!(read(&root, Path::new("hl.txt")).unwrap(), "theirs");
    write(&root, Path::new("hl.txt"), "mine now").unwrap();
    assert_eq!(
        stdfs::read_to_string(root.join("hl.txt")).unwrap(),
        "mine now"
    );
    assert_eq!(
        stdfs::read_to_string(outside.join("secret.txt")).unwrap(),
        "theirs"
    );
}

#[test]
fn write_edit_delete_and_limits() {
    let (root, _) = setup("write");
    assert_eq!(
        write(&root, Path::new("sub/new.txt"), "a").unwrap(),
        "created (1 bytes)"
    );
    assert_eq!(
        write(&root, Path::new("sub/new.txt"), "b").unwrap(),
        "written (1 bytes)"
    );
    assert_eq!(
        code(write(&root, Path::new("missing/x.txt"), "a")),
        "not_found"
    );
    assert_eq!(
        code(write(&root, Path::new("sub"), "a")),
        "not_regular_file"
    );
    let big = "x".repeat(WRITE_MAX + 1);
    assert_eq!(code(write(&root, Path::new("big.txt"), &big)), "too_large");
    // No temporary file is left behind.
    let names: Vec<_> = stdfs::read_dir(root.join("sub"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");

    stdfs::write(root.join("e.txt"), "one two two").unwrap();
    assert_eq!(
        code(edit(&root, Path::new("e.txt"), "three", "3")),
        "edit_no_match"
    );
    assert_eq!(
        code(edit(&root, Path::new("e.txt"), "two", "2")),
        "edit_ambiguous"
    );
    edit(&root, Path::new("e.txt"), "one", "1").unwrap();
    assert_eq!(
        stdfs::read_to_string(root.join("e.txt")).unwrap(),
        "1 two two"
    );

    assert_eq!(code(delete(&root, Path::new("sub"))), "not_regular_file");
    delete(&root, Path::new("e.txt")).unwrap();
    assert_eq!(code(read(&root, Path::new("e.txt"))), "not_found");
}

#[test]
fn read_cuts_and_refuses_binary() {
    let (root, _) = setup("read");
    stdfs::write(root.join("bin"), [0u8, 1, 2, 3]).unwrap();
    assert_eq!(code(read(&root, Path::new("bin"))), "not_text");
    stdfs::write(root.join("long.txt"), "é".repeat(READ_TO_MODEL)).unwrap();
    let out = read(&root, Path::new("long.txt")).unwrap();
    assert!(out.contains("bytes cut]") && out.len() < READ_TO_MODEL + 64);
}

#[test]
fn search_finds_lines_without_following_links() {
    let (root, outside) = setup("search");
    stdfs::write(
        root.join("sub").join("a.rs"),
        "fn main() {}\nlet needle = 1;\n",
    )
    .unwrap();
    stdfs::write(outside.join("b.rs"), "needle outside").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, root.join("out")).unwrap();
    let out = search(&root, Path::new(""), "needle").unwrap();
    assert!(out.contains("a.rs:2: let needle = 1;"), "{out}");
    assert!(!out.contains("outside"), "{out}");
    assert_eq!(
        search(&root, Path::new("sub"), "absent").unwrap(),
        "(no match)"
    );
}

/// A-05: a folder swapped for a symlink to outside in a loop while another
/// thread reads through it; the outside file is never read.
#[cfg(unix)]
#[test]
fn race_swap_folder_for_link_never_reads_outside() {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    let (root, outside) = setup("race");
    stdfs::create_dir_all(outside.join("d")).unwrap();
    stdfs::write(outside.join("d").join("f.txt"), "theirs").unwrap();
    stdfs::create_dir_all(root.join("d")).unwrap();
    stdfs::write(root.join("d").join("f.txt"), "mine").unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let swapper = {
        let (root, outside, stop) = (root.clone(), outside.clone(), stop.clone());
        std::thread::spawn(move || {
            let (real, link, spare) = (root.join("d"), root.join("d-link"), root.join("d-real"));
            std::os::unix::fs::symlink(outside.join("d"), &link).unwrap();
            while !stop.load(Ordering::Relaxed) {
                // d <-> link, d-real keeps the real folder while the link is in place.
                let _ = stdfs::rename(&real, &spare);
                let _ = stdfs::rename(&link, &real);
                let _ = stdfs::rename(&real, &link);
                let _ = stdfs::rename(&spare, &real);
            }
        })
    };
    for _ in 0..10_000 {
        if let Ok(text) = read(&root, Path::new("d/f.txt")) {
            assert_eq!(text, "mine", "read outside the root");
        }
    }
    stop.store(true, Ordering::Relaxed);
    swapper.join().unwrap();
    assert_eq!(
        stdfs::read_to_string(outside.join("d").join("f.txt")).unwrap(),
        "theirs"
    );
}

/// A link inside the granted folder is never crossed: the policy saw `meta/...`,
/// the write would land in `.git/...` (A-06).
#[cfg(unix)]
#[test]
fn links_inside_the_root_are_not_crossed() {
    let (root, _) = setup("inner-link");
    stdfs::create_dir_all(root.join(".git").join("hooks")).unwrap();
    stdfs::write(root.join(".git").join("config"), "x = 1").unwrap();
    std::os::unix::fs::symlink(".git", root.join("meta")).unwrap();
    let hook = Path::new("meta/hooks/pre-commit");
    assert_eq!(code(write(&root, hook, "evil")), "not_a_folder");
    assert!(!root.join(".git/hooks/pre-commit").exists());
    let config = Path::new("meta/config");
    assert_eq!(code(read(&root, config)), "not_a_folder");
    assert_eq!(code(edit(&root, config, "1", "2")), "not_a_folder");
    assert_eq!(code(delete(&root, config)), "not_a_folder");
    assert_eq!(code(list(&root, Path::new("meta"))), "not_a_folder");
    assert_eq!(code(search(&root, Path::new("meta"), "x")), "not_a_folder");
}

/// The granted folder, or one above it, swapped for a link opens nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_root_swapped_for_a_link_is_refused() {
    let (root, outside) = setup("root-swap");
    stdfs::create_dir_all(root.join("a/b")).unwrap();
    stdfs::create_dir_all(outside.join("b")).unwrap();
    stdfs::write(outside.join("b/key"), "theirs").unwrap();
    let granted = root.join("a/b");
    assert!(list(&granted, Path::new("")).is_ok());
    stdfs::rename(root.join("a"), root.join("old")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("a")).unwrap();
    assert_eq!(code(read(&granted, Path::new("key"))), "outside_grants");
    assert_eq!(code(write(&granted, Path::new("n"), "x")), "outside_grants");
}
