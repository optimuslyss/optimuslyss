use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use oly_domain::events::TaskStatus;
use oly_domain::{Billing, ModelRef, ProviderKind, ProviderStatus, TokenUsage, Vendor};
use rusqlite::params;

use super::*;
use crate::repo::{
    agents, instance, messages,
    messages::{MessageBody, NewMessage, Role},
    providers, secrets, tasks, threads, usage,
};

/// Fresh directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "oly-store-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&p);
        Self(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn backups(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir.join("backups"))
        .map(|rd| {
            rd.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// A non-empty database at schema v0, as an older build would leave it.
fn legacy_db(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let c = open(&dir.join(DB_FILE)).unwrap();
    c.execute_batch("CREATE TABLE legacy (x); INSERT INTO legacy VALUES (42);")
        .unwrap();
}

fn user_version(path: &Path) -> usize {
    migrate::version(&rusqlite::Connection::open(path).unwrap()).unwrap()
}

#[test]
fn fts5_and_vec0_work_in_wal() {
    fn vec_blob(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    let dir = TempDir::new();
    fs::create_dir_all(dir.path()).unwrap();
    let conn = open(&dir.path().join("t.db")).unwrap();

    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    let busy_ms: i64 = conn
        .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
        .unwrap();
    assert_eq!(busy_ms, 5000);

    conn.execute_batch(
        "CREATE VIRTUAL TABLE docs_fts USING fts5(text, tokenize='unicode61 remove_diacritics 2');
         INSERT INTO docs_fts(rowid, text) VALUES (1, 'A animação do botão usa transição suave');
         INSERT INTO docs_fts(rowid, text) VALUES (2, 'Paleta de cores e tipografia do projeto');
         CREATE VIRTUAL TABLE docs_vec USING vec0(id INTEGER PRIMARY KEY, embedding float[3]);",
    )
    .unwrap();

    // remove_diacritics: "animacao" finds "animação".
    let hit: i64 = conn
        .query_row(
            "SELECT rowid FROM docs_fts WHERE docs_fts MATCH 'animacao' ORDER BY rank",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(hit, 1);

    for (id, v) in [(1i64, [1.0f32, 0.0, 0.0]), (2, [0.0, 1.0, 0.0])] {
        conn.execute(
            "INSERT INTO docs_vec(id, embedding) VALUES (?1, ?2)",
            params![id, vec_blob(&v)],
        )
        .unwrap();
    }
    let (nearest, dist): (i64, f64) = conn
        .query_row(
            "SELECT id, distance FROM docs_vec WHERE embedding MATCH ?1 AND k = 1",
            [vec_blob(&[0.1, 0.9, 0.0])],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(nearest, 2);
    assert!(dist < 0.2);
}

#[tokio::test]
async fn migrates_from_scratch_and_reopens_without_migrating() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    let id = store.read(instance::id).await.unwrap();
    assert!(id.starts_with("ins_") && id.len() == 36, "{id}");
    let fk: bool = store
        .read(|c| c.query_row("PRAGMA foreign_keys", [], |r| r.get(0)))
        .await
        .unwrap();
    assert!(fk);
    drop(store);
    assert_eq!(user_version(&dir.path().join(DB_FILE)), migrate::LATEST);
    // A new database has nothing to back up.
    assert!(backups(dir.path()).is_empty());

    let store = Store::open(dir.path()).unwrap();
    assert_eq!(store.read(instance::id).await.unwrap(), id);
    assert!(
        backups(dir.path()).is_empty(),
        "no pending migration, no backup"
    );
}

#[test]
fn migration_goes_up_down_up() {
    let dir = TempDir::new();
    fs::create_dir_all(dir.path()).unwrap();
    let mut c = open(&dir.path().join(DB_FILE)).unwrap();
    let tables = |c: &rusqlite::Connection| -> i64 {
        c.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type = 'table'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    migrate::migrate(&mut c).unwrap();
    let n = tables(&c);
    // 11 of M1; M2 adds 7 tables plus the FTS5 index and its 4 shadow tables, and `work_taint`;
    // M3 adds 6, `workspaces` and `workspace_taint`.
    assert_eq!(n, 32);
    migrate::migrate_to(&mut c, 0).unwrap();
    assert_eq!((migrate::version(&c).unwrap(), tables(&c)), (0, 0));
    migrate::migrate(&mut c).unwrap();
    assert_eq!(tables(&c), n);
}

/// A-20: the memories index scrubs deleted entries too (secure_delete does not reach FTS5).
#[test]
fn memories_fts_has_secure_delete_on() {
    let dir = TempDir::new();
    fs::create_dir_all(dir.path()).unwrap();
    let mut c = open(&dir.path().join(DB_FILE)).unwrap();
    migrate::migrate(&mut c).unwrap();
    let v: i64 = c
        .query_row(
            "SELECT v FROM memories_fts_config WHERE k = 'secure-delete'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(v, 1);
}

#[test]
fn newer_schema_is_refused() {
    let dir = TempDir::new();
    fs::create_dir_all(dir.path()).unwrap();
    let c = open(&dir.path().join(DB_FILE)).unwrap();
    c.pragma_update(None, "user_version", 99).unwrap();
    drop(c);
    assert!(matches!(
        Store::open(dir.path()),
        Err(StoreError::SchemaTooNew { found: 99, .. })
    ));
}

#[test]
fn existing_db_with_pending_migration_is_backed_up() {
    let dir = TempDir::new();
    legacy_db(dir.path());
    drop(Store::open(dir.path()).unwrap());
    let names = backups(dir.path());
    assert_eq!(names.len(), 1);
    assert!(names[0].starts_with("oly-") && names[0].ends_with("-v0.db"));
    // The backup is the database before the migration.
    let b = rusqlite::Connection::open(dir.path().join("backups").join(&names[0])).unwrap();
    let x: i64 = b
        .query_row("SELECT x FROM legacy", [], |r| r.get(0))
        .unwrap();
    assert_eq!(x, 42);
    assert_eq!(migrate::version(&b).unwrap(), 0);
}

#[test]
fn backups_keep_the_three_newest() {
    let dir = TempDir::new();
    legacy_db(dir.path());
    let c = open(&dir.path().join(DB_FILE)).unwrap();
    // Not a name the store makes: never pruned.
    fs::create_dir_all(dir.path().join("backups")).unwrap();
    fs::write(dir.path().join("backups").join("oly-mine.db"), b"x").unwrap();
    let mut made = Vec::new();
    for _ in 0..5 {
        made.push(migrate::backup(&c, dir.path(), 0).unwrap());
        // The name has millisecond precision.
        std::thread::sleep(Duration::from_millis(3));
    }
    let left = backups(dir.path());
    let mut newest: Vec<String> = made[2..]
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
        .collect();
    newest.push("oly-mine.db".into());
    newest.sort();
    assert_eq!(left, newest);
}

#[test]
fn failed_backup_aborts_the_migration() {
    let dir = TempDir::new();
    legacy_db(dir.path());
    // `backups` taken by a file: the backup cannot be written.
    fs::write(dir.path().join("backups"), b"").unwrap();
    assert!(matches!(
        Store::open(dir.path()),
        Err(StoreError::Backup(_))
    ));
    assert_eq!(user_version(&dir.path().join(DB_FILE)), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writes_are_serialized() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    store
        .write(|t| {
            t.execute_batch(
                "CREATE TABLE counter (n INTEGER NOT NULL); INSERT INTO counter VALUES (0);",
            )
        })
        .await
        .unwrap();
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..100 {
        let s = store.clone();
        set.spawn(async move {
            s.write(|t| {
                // Read-modify-write: loses updates unless writes are serialized.
                let n: i64 = t.query_row("SELECT n FROM counter", [], |r| r.get(0))?;
                std::thread::yield_now();
                t.execute("UPDATE counter SET n = ?1", [n + 1])?;
                Ok(())
            })
            .await
        });
    }
    while let Some(r) = set.join_next().await {
        r.unwrap().unwrap();
    }
    let n: i64 = store
        .read(|c| c.query_row("SELECT n FROM counter", [], |r| r.get(0)))
        .await
        .unwrap();
    assert_eq!(n, 100);
}

#[tokio::test]
async fn failed_or_panicking_write_rolls_back_and_store_keeps_working() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    let r = store
        .write(|t| {
            agents::ensure_default(t, "/w")?;
            t.execute("INSERT INTO nope VALUES (1)", [])
        })
        .await;
    assert!(matches!(r, Err(StoreError::Sqlite(_))));
    let r: Result<(), _> = store
        .write(|t| {
            agents::ensure_default(t, "/w")?;
            panic!("boom")
        })
        .await;
    assert!(matches!(r, Err(StoreError::Aborted)));
    let r: Result<(), _> = store.read(|_| panic!("boom")).await;
    assert!(matches!(r, Err(StoreError::Aborted)));
    let agents: i64 = store
        .read(|c| c.query_row("SELECT count(*) FROM agents", [], |r| r.get(0)))
        .await
        .unwrap();
    assert_eq!(agents, 0);
    // Writer and every reader still serve.
    store
        .write(|t| agents::ensure_default(t, "/w"))
        .await
        .unwrap();
    for _ in 0..8 {
        store.read(instance::id).await.unwrap();
    }
}

#[tokio::test]
async fn one_store_per_directory() {
    let dir = TempDir::new();
    let first = Store::open(dir.path()).unwrap();
    assert!(matches!(Store::open(dir.path()), Err(StoreError::Locked)));
    let clone = first.clone();
    drop(first);
    assert!(matches!(Store::open(dir.path()), Err(StoreError::Locked)));
    clone
        .write(|t| agents::ensure_default(t, "/w"))
        .await
        .unwrap();
    drop(clone);
    let again = Store::open(dir.path()).unwrap();
    let n: i64 = again
        .read(|c| c.query_row("SELECT count(*) FROM agents", [], |r| r.get(0)))
        .await
        .unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn reader_left_in_a_transaction_is_rolled_back() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    let r: Result<(), _> = store
        .read(|c| {
            c.execute_batch("BEGIN; SELECT count(*) FROM agents;")?;
            Err(rusqlite::Error::InvalidQuery)
        })
        .await;
    assert!(r.is_err());
    for _ in 0..8 {
        assert!(store.read(|c| Ok(c.is_autocommit())).await.unwrap());
    }
}

#[test]
fn prune_only_matches_store_backup_names() {
    for (name, ok) in [
        ("oly-20261216T153000.123Z-v0.db", true),
        ("oly-20261216T153000.123Z-v12.db", true),
        ("oly-mine.db", false),
        ("oly-20261216T153000.123Z-v.db", false),
        ("oly-20261216T153000Z-v0.db", false),
        ("oly-20261216T153000.123Z-v0.db-wal", false),
    ] {
        assert_eq!(migrate::is_backup_name(name), ok, "{name}");
    }
}

#[tokio::test]
async fn readers_cannot_write() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    let r = store.read(|c| agents::ensure_default(c, "/w")).await;
    assert!(matches!(r, Err(StoreError::Sqlite(_))));
}

/// S-21: directory 0700, database, `-wal`, `-shm` and backups 0600.
#[test]
#[cfg_attr(
    not(unix),
    ignore = "Windows protects the data directory with the profile ACL, not mode bits (S-21)"
)]
fn files_are_private() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = TempDir::new();
        legacy_db(dir.path());
        // Left wide open by an older build or another umask: open fixes it.
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(dir.path().join(DB_FILE), fs::Permissions::from_mode(0o644)).unwrap();

        let store = Store::open(dir.path()).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(store.write(|t| agents::ensure_default(t, "/w")))
            .unwrap();

        assert_eq!(mode(dir.path()), 0o700);
        assert_eq!(mode(&dir.path().join("backups")), 0o700);
        let db = dir.path().join(DB_FILE);
        for f in [
            dir.path().join(LOCK_FILE),
            db.clone(),
            PathBuf::from(format!("{}-wal", db.display())),
            PathBuf::from(format!("{}-shm", db.display())),
        ] {
            assert_eq!(mode(&f), 0o600, "{}", f.display());
        }
        let names = backups(dir.path());
        assert_eq!(names.len(), 1);
        assert_eq!(mode(&dir.path().join("backups").join(&names[0])), 0o600);
    }
}

fn usage_at(id: &str, at: &str, provider: &str, model: &str, cost: Option<u64>) -> usage::NewUsage {
    usage::NewUsage {
        id: id.into(),
        at: at.into(),
        provider_id: provider.into(),
        vendor: Vendor::Anthropic,
        model_id: model.into(),
        billing: Billing::Metered,
        agent_id: None,
        task_id: Some(format!("tsk_{id}")),
        usage: TokenUsage {
            input: 1,
            output: 10,
            cache_read: 100,
            cache_write: 1000,
            reasoning: 4,
        },
        duration_ms: 5,
        est_cost_musd: cost,
        price_version: cost.map(|_| "2026.12.16-1".into()),
    }
}

#[tokio::test]
async fn summary_cuts_days_at_local_midnight_and_sums_five_buckets() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    store
        .write(|t| {
            // UTC−3: 02:59Z is still the 15th locally, 03:00Z is the 16th.
            usage::insert(
                t,
                &usage_at("a", "2026-12-16T02:59:59Z", "prv_1", "m1", Some(7)),
            )?;
            usage::insert(
                t,
                &usage_at("b", "2026-12-16T03:00:00Z", "prv_1", "m1", Some(11)),
            )?;
            // Written with an offset; normalised to UTC (2026-12-17T02:00Z, local 16th 23:00).
            usage::insert(
                t,
                &usage_at("c", "2026-12-16T23:00:00-03:00", "prv_2", "m2", None),
            )?;
            // Local 17th: outside the range.
            usage::insert(
                t,
                &usage_at("d", "2026-12-17T03:00:00Z", "prv_1", "m1", Some(13)),
            )
        })
        .await
        .unwrap();

    let s = store
        .read(|c| usage::summary(c, &[usage::Group::Day], "2026-12-16", "2026-12-16", -180))
        .await
        .unwrap();
    assert_eq!(
        s.rows,
        vec![usage::UsageRow {
            day: Some("2026-12-16".into()),
            turns: 2,
            input_tokens: 2,
            output_tokens: 20,
            cache_read_tokens: 200,
            cache_write_tokens: 2000,
            reasoning_tokens: 8,
            est_cost_musd: 11,
            unpriced_turns: 1,
            ..Default::default()
        }]
    );
    assert_eq!(s.price_versions, vec!["2026.12.16-1".to_owned()]);

    let s = store
        .read(|c| {
            usage::summary(
                c,
                &[
                    usage::Group::Day,
                    usage::Group::Provider,
                    usage::Group::Model,
                ],
                "2026-12-15",
                "2026-12-17",
                -180,
            )
        })
        .await
        .unwrap();
    let keys: Vec<_> = s
        .rows
        .iter()
        .map(|r| {
            (
                r.day.as_deref().unwrap(),
                r.provider_id.as_deref().unwrap(),
                r.turns,
            )
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("2026-12-15", "prv_1", 1),
            ("2026-12-16", "prv_1", 1),
            ("2026-12-16", "prv_2", 1),
            ("2026-12-17", "prv_1", 1)
        ]
    );

    // No grouping: one total row.
    let s = store
        .read(|c| usage::summary(c, &[], "2026-12-15", "2026-12-17", -180))
        .await
        .unwrap();
    assert_eq!(
        (s.rows.len(), s.rows[0].turns, s.rows[0].est_cost_musd),
        (1, 4, 31)
    );

    for (from, off) in [
        ("2026-02-30", 0),
        ("16/12/2026", 0),
        ("2026-12-16", 15 * 60),
    ] {
        let r = store
            .read(move |c| usage::summary(c, &[], from, "2026-12-16", off))
            .await;
        assert!(r.is_err(), "{from} {off}");
    }
}

#[test]
fn unknown_group_by_is_refused() {
    for bad in ["\"agent\"", "\"day; DROP TABLE usage_events\"", "\"Day\""] {
        assert!(serde_json::from_str::<usage::Group>(bad).is_err(), "{bad}");
    }
    assert_eq!(
        serde_json::from_str::<usage::Group>("\"model\"").unwrap(),
        usage::Group::Model
    );
}

#[tokio::test]
async fn threads_messages_tasks_and_delete_keeps_usage() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    let turn = serde_json::json!({
        "task_id": "tsk_1",
        "model": {"provider_id": "prv_1", "model_id": "m1"},
        "status": "done",
    });
    store
        .write(|t| threads::create(t, "thr_2", &agents::ensure_default(t, "/w")?))
        .await
        .unwrap();
    // updated_at has millisecond precision.
    tokio::time::sleep(Duration::from_millis(5)).await;
    let turn_in = turn.clone();
    let page = store
        .write(move |t| {
            let turn = turn_in;
            let agent = agents::ensure_default(t, "/w")?;
            threads::create(t, "thr_1", &agent)?;
            let long = "é".repeat(90);
            messages::insert(
                t,
                &NewMessage {
                    id: "msg_1".into(),
                    thread_id: "thr_1".into(),
                    role: Role::User,
                    body: MessageBody::text(long),
                },
            )?;
            tasks::insert(
                t,
                &tasks::NewTask {
                    id: "tsk_1".into(),
                    agent_id: agent.clone(),
                    thread_id: Some("thr_1".into()),
                    title: "turn".into(),
                    input: serde_json::json!({"text": "oi"}),
                    status: TaskStatus::Running,
                },
            )?;
            let busy = threads::list_page(t, None, 50)?;
            assert!(busy.items.iter().find(|r| r.id == "thr_1").unwrap().busy);
            assert!(tasks::set_status(t, "tsk_1", TaskStatus::Done, None, None)?);
            for i in 2..=4 {
                messages::insert(
                    t,
                    &NewMessage {
                        id: format!("msg_{i}"),
                        thread_id: "thr_1".into(),
                        role: Role::Agent,
                        body: MessageBody {
                            reasoning_text: Some("hmm".into()),
                            turn: Some(turn.clone()),
                            ..MessageBody::text(format!("resposta {i}"))
                        },
                    },
                )?;
            }
            usage::insert(
                t,
                &usage_at("u1", "2026-12-16T12:00:00Z", "prv_1", "m1", Some(1)),
            )?;
            threads::list_page(t, None, 1)
        })
        .await
        .unwrap();

    // thr_1 got messages after thr_2 was created: it is on top.
    let top = &page.items[0];
    assert_eq!(top.id, "thr_1");
    assert_eq!(top.title, "é".repeat(80));
    assert!(!top.busy);
    assert_eq!(
        top.last_model,
        Some(ModelRef {
            provider_id: "prv_1".into(),
            model_id: "m1".into()
        })
    );
    let cursor = page.next_cursor.clone().unwrap();
    let rest = store
        .read(move |c| threads::list_page(c, Some(&cursor), 50))
        .await
        .unwrap();
    assert_eq!(
        (
            rest.items.len(),
            rest.items[0].id.as_str(),
            rest.next_cursor
        ),
        (1, "thr_2", None)
    );

    store
        .write(|t| threads::rename(t, "thr_1", "Plano do M1").map(|_| ()))
        .await
        .unwrap();
    assert!(
        store
            .write(|t| threads::rename(t, "thr_1", ""))
            .await
            .is_err()
    );

    // History: newest page first, oldest first inside it.
    let p1 = store
        .read(|c| messages::page(c, "thr_1", None, 3))
        .await
        .unwrap();
    let ids: Vec<_> = p1.items.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["msg_2", "msg_3", "msg_4"]);
    assert_eq!(p1.items[2].body.turn.as_ref(), Some(&turn));
    assert_eq!(p1.items[2].body.reasoning_text.as_deref(), Some("hmm"));
    let c = p1.next_cursor.unwrap();
    let p2 = store
        .read(move |conn| messages::page(conn, "thr_1", Some(&c), 3))
        .await
        .unwrap();
    assert_eq!(
        (p2.items.len(), p2.items[0].role, p2.next_cursor),
        (1, Role::User, None)
    );
    assert!(
        store
            .read(|c| messages::page(c, "thr_1", Some("x"), 3))
            .await
            .is_err()
    );

    let listed = store
        .read(|c| threads::list_page(c, None, 50))
        .await
        .unwrap();
    assert_eq!(listed.items[0].title, "Plano do M1");

    let deleted = store.write(|t| threads::delete(t, "thr_1")).await.unwrap();
    assert!(deleted);
    let counts: (i64, i64, i64) = store
        .read(|c| {
            c.query_row(
                "SELECT (SELECT count(*) FROM messages), (SELECT count(*) FROM tasks),
                        (SELECT count(*) FROM usage_events)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
        })
        .await
        .unwrap();
    assert_eq!(counts, (0, 0, 1));
}

#[tokio::test]
async fn history_query_uses_the_thread_index() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    let plan: Vec<String> = store
        .read(|c| {
            c.prepare(
                "EXPLAIN QUERY PLAN SELECT rowid, id, role, body, created_at FROM messages
                 WHERE thread_id = ?1 AND rowid < ?2 ORDER BY rowid DESC LIMIT ?3",
            )?
            .query_map(params!["thr", i64::MAX, 51], |r| r.get(3))?
            .collect()
        })
        .await
        .unwrap();
    let plan = plan.join("\n");
    assert!(plan.contains("USING INDEX messages_by_thread"), "{plan}");
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
}

#[tokio::test]
async fn interrupted_tasks_fail_at_start() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    let n = store
        .write(|t| {
            let agent = agents::ensure_default(t, "/w")?;
            for (id, st) in [
                ("a", TaskStatus::Running),
                ("b", TaskStatus::Queued),
                ("c", TaskStatus::Done),
            ] {
                tasks::insert(
                    t,
                    &tasks::NewTask {
                        id: id.into(),
                        agent_id: agent.clone(),
                        thread_id: None,
                        title: "t".into(),
                        input: serde_json::json!({}),
                        status: st,
                    },
                )?;
            }
            tasks::fail_running_at_start(t)
        })
        .await
        .unwrap();
    assert_eq!(n, 2);
    let codes: Vec<(String, Option<String>)> = store
        .read(|c| {
            c.prepare("SELECT status, error_code FROM tasks ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        codes,
        [
            ("failed".into(), Some("interrupted".into())),
            ("failed".into(), Some("interrupted".into())),
            ("done".into(), None)
        ]
    );
}

fn envelope(id: &str, mac: &str) -> secrets::NewSecret {
    secrets::NewSecret {
        id: id.into(),
        kind: "api_key".into(),
        label: "Anthropic".into(),
        nonce: vec![1; 24],
        ciphertext: vec![2; 40],
        key_version: 1,
        fingerprint: "wxyz".into(),
        dedup_mac: Some(mac.into()),
    }
}

#[tokio::test]
async fn providers_and_secrets() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    store
        .write(|t| {
            secrets::insert(t, &envelope("sec_1", "mac1"))?;
            providers::insert(
                t,
                &providers::NewProvider {
                    id: "prv_1".into(),
                    kind: ProviderKind::Api,
                    vendor: Vendor::OpenaiCompat,
                    billing: Billing::Metered,
                    label: "Groq".into(),
                    base_url: Some("https://api.example.com/v1".into()),
                    secret_id: Some("sec_1".into()),
                    status: ProviderStatus::Connected,
                    status_detail: None,
                    config: serde_json::json!({}),
                },
            )?;
            usage::insert(
                t,
                &usage_at("u1", "2026-12-16T12:00:00Z", "prv_1", "m1", Some(1)),
            )
        })
        .await
        .unwrap();

    // D12: the same key on the same origin is refused by the database too.
    assert!(
        store
            .write(|t| secrets::insert(t, &envelope("sec_2", "mac1")))
            .await
            .is_err()
    );
    let found = store
        .read(|c| secrets::find_by_dedup_mac(c, "mac1"))
        .await
        .unwrap();
    assert_eq!(found.as_deref(), Some("sec_1"));

    // Re-pasted key: new envelope and MAC on the same id.
    let replaced = store
        .write(|t| {
            let mut s = envelope("sec_1", "mac2");
            s.key_version = 2;
            secrets::replace(t, &s)
        })
        .await
        .unwrap();
    assert!(replaced);
    let s = store
        .read(|c| secrets::get(c, "sec_1"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((s.key_version, s.dedup_mac.as_deref()), (2, Some("mac2")));
    assert!(s.rotated_at.is_some());
    // Debug never shows the envelope.
    let dbg = format!("{s:?}");
    assert!(
        !dbg.contains("ciphertext") && !dbg.contains("nonce"),
        "{dbg}"
    );

    let changed = store
        .write(|t| providers::set_status(t, "prv_1", ProviderStatus::KeyLost, Some("cofre")))
        .await
        .unwrap();
    assert!(changed);
    let p = store.read(providers::list).await.unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(
        (p[0].vendor, p[0].status),
        (Vendor::OpenaiCompat, ProviderStatus::KeyLost)
    );

    let gone = store
        .write(|t| providers::delete(t, "prv_1"))
        .await
        .unwrap();
    assert!(gone);
    let left: (Option<providers::Provider>, Option<secrets::Secret>, i64) = store
        .read(|c| {
            Ok((
                providers::get(c, "prv_1")?,
                secrets::get(c, "sec_1")?,
                c.query_row("SELECT count(*) FROM usage_events", [], |r| r.get(0))?,
            ))
        })
        .await
        .unwrap();
    assert!(left.0.is_none() && left.1.is_none());
    assert_eq!(left.2, 1, "usage stays");
    assert!(
        !store
            .write(|t| providers::delete(t, "prv_1"))
            .await
            .unwrap()
    );
}

mod m2;
mod m3;
