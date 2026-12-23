//! M2 repositories (docs/arquitetura/m2-plano.md, slice a1).

use oly_domain::ModelRef;
use oly_domain::policy::{ApprovalAction, ApprovalPolicy, ApprovalStatus};
use rusqlite::Connection;
use sha2::Digest;

use super::*;
use crate::repo::agents::{AgentProfile, ArchiveRefused, DefaultAgent, NewAgent};
use crate::repo::approvals::{self, ApprovalFilter, DecideRefused, NewApproval};
use crate::repo::audit::{self, AuditFilter, NewAuditRow};
use crate::repo::grants::{self, FolderRow, GrantsRow};
use crate::repo::mcp::{self, Binding, McpServerInput};
use crate::repo::memory::{self, Author, MemoryEdit, MemoryRefused, NewMemory, Tier};
use crate::repo::settings;

fn db() -> (TempDir, Connection) {
    let dir = TempDir::new();
    fs::create_dir_all(dir.path()).unwrap();
    let mut c = open(&dir.path().join(DB_FILE)).unwrap();
    migrate::migrate(&mut c).unwrap();
    (dir, c)
}

fn new_agent(c: &Connection, id: &str) -> agents::AgentRow {
    agents::create(
        c,
        &NewAgent {
            id: id.into(),
            name: format!("Agent {id}"),
            role: Some("Dev".into()),
            description: None,
            icon_json: r##"{"kind":"preset","id":"developer","color":"#3d8b37"}"##.into(),
            workdir: format!("/data/agents/{id}/work"),
            model: None,
            reasoning: None,
        },
    )
    .unwrap()
}

fn mem(id: &str, body: &str, tier: Tier, author: Author) -> NewMemory {
    NewMemory {
        id: id.into(),
        body: body.into(),
        tier,
        author,
        user_locked: author == Author::User,
        tainted: false,
        source_task_id: None,
    }
}

fn save(c: &Connection, agent: &str, m: NewMemory) -> memory::MemoryRow {
    memory::insert(c, agent, &m).unwrap().unwrap()
}

#[tokio::test]
async fn m1_database_with_conversations_migrates_after_a_backup() {
    let dir = TempDir::new();
    fs::create_dir_all(dir.path()).unwrap();
    {
        let mut c = open(&dir.path().join(DB_FILE)).unwrap();
        migrate::migrate_to(&mut c, 1).unwrap();
        agents::ensure_default(&c, "/data/agents/default").unwrap();
        c.execute(
            "INSERT INTO providers (id, kind, vendor, billing, label, status, created_at, updated_at)
             VALUES ('prv_1', 'api', 'anthropic', 'metered', 'A', 'connected', 'x', 'x')",
            [],
        )
        .unwrap();
        threads::create(&c, "thr_1", agents::DEFAULT_ID).unwrap();
        messages::insert(
            &c,
            &NewMessage {
                id: "msg_1".into(),
                thread_id: "thr_1".into(),
                role: Role::User,
                body: MessageBody::text("olá"),
            },
        )
        .unwrap();
    }
    let store = Store::open(dir.path()).unwrap();
    assert_eq!(backups(dir.path()).len(), 1, "M1 database backed up first");
    let (page, agent, migrated, again, grants) = store
        .write(|c| {
            let page = messages::page(c, "thr_1", None, 50)?;
            let d = DefaultAgent {
                name: "Assistente".into(),
                role: Some("Generalista".into()),
                icon_json: r##"{"kind":"preset","id":"generalist","color":"#0f8a8a"}"##.into(),
                workdir: "/data/agents/default/work".into(),
                model: Some(ModelRef {
                    provider_id: "prv_1".into(),
                    model_id: "m".into(),
                }),
                reasoning: None,
            };
            let migrated = agents::migrate_default(c, &d)?;
            let again = agents::migrate_default(c, &d)?;
            Ok((
                page,
                agents::get(c, agents::DEFAULT_ID)?,
                migrated,
                again,
                grants::get(c, agents::DEFAULT_ID)?,
            ))
        })
        .await
        .unwrap();
    assert_eq!(page.items[0].body.text, "olá");
    let agent = agent.unwrap();
    assert_eq!(
        (agent.name.as_str(), migrated, again),
        ("Assistente", true, false)
    );
    assert_eq!(agent.workdir, "/data/agents/default/work");
    assert_eq!(agent.model.unwrap().provider_id, "prv_1");
    // The M1 '{}' asks for everything; exec off.
    assert_eq!(agent.confirm, ApprovalPolicy::default());
    let g = grants.unwrap();
    assert!(!g.exec_enabled);
    assert_eq!(
        g.folders,
        vec![FolderRow {
            path: "/data/agents/default/work".into(),
            read: true,
            write: true,
            origin: "default".into()
        }]
    );
}

#[test]
fn agents_archive_icon_and_instructions() {
    let (_d, c) = db();
    let a = new_agent(&c, "agt_a");
    assert_eq!((a.memory_budget_tokens, a.exec_enabled), (1500, false));
    assert_eq!(grants::get(&c, "agt_a").unwrap().unwrap().folders.len(), 1);
    assert_eq!(
        agents::set_archived(&c, "agt_a", true).unwrap(),
        Err(ArchiveRefused::LastActive)
    );
    new_agent(&c, "agt_b");
    let archived = agents::set_archived(&c, "agt_a", true).unwrap().unwrap();
    assert!(archived.archived_at.is_some());
    assert_eq!(
        agents::set_archived(&c, "agt_b", true).unwrap(),
        Err(ArchiveRefused::LastActive)
    );
    assert_eq!(agents::list(&c, false).unwrap().len(), 1);
    assert_eq!(agents::list(&c, true).unwrap().len(), 2);
    assert!(
        agents::set_archived(&c, "agt_a", false)
            .unwrap()
            .unwrap()
            .archived_at
            .is_none()
    );
    assert_eq!(
        agents::set_archived(&c, "agt_x", true).unwrap(),
        Err(ArchiveRefused::NotFound)
    );

    let p = AgentProfile {
        name: "Revisora".into(),
        role: None,
        description: Some("d".into()),
        icon_json: r#"{"kind":"emoji","value":"🦉"}"#.into(),
        model: None,
        reasoning: Some(oly_domain::ReasoningEffort::High),
        memory_budget_tokens: 2000,
    };
    let u = agents::update(&c, "agt_a", &p).unwrap().unwrap();
    assert_eq!(
        (u.name.as_str(), u.memory_budget_tokens),
        ("Revisora", 2000)
    );
    assert_eq!(u.reasoning, Some(oly_domain::ReasoningEffort::High));
    assert!(agents::update(&c, "agt_x", &p).unwrap().is_none());
    assert!(agents::set_icon(&c, "agt_a", r#"{"kind":"image","version":"v2"}"#).unwrap());

    assert_eq!(agents::confirmed_instructions(&c, "agt_a").unwrap(), None);
    assert!(agents::confirm_instructions(&c, "agt_a", "# Oi", "abc").unwrap());
    assert_eq!(
        agents::confirmed_instructions(&c, "agt_a").unwrap(),
        Some(("# Oi".into(), "abc".into()))
    );
    assert!(agents::confirm_instructions(&c, "agt_a", &"x".repeat(65_537), "h").is_err());
}

#[test]
fn grants_put_keeps_the_default_and_the_listed_rules() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    let r1 = grants::add_rule(
        &c,
        "rul_1",
        "agt_a",
        ApprovalAction::ExecUnlisted,
        "git status",
    )
    .unwrap();
    let again = grants::add_rule(
        &c,
        "rul_9",
        "agt_a",
        ApprovalAction::ExecUnlisted,
        "git status",
    )
    .unwrap();
    assert_eq!(again.id, "rul_1");
    grants::add_rule(&c, "rul_2", "agt_a", ApprovalAction::Delete, "/home/u/x").unwrap();

    let put = GrantsRow {
        folders: vec![
            // Neither removes nor narrows the default grant.
            FolderRow {
                path: "/data/agents/agt_a/work".into(),
                read: true,
                write: false,
                origin: "user".into(),
            },
            FolderRow {
                path: "/home/u/proj".into(),
                read: false,
                write: true,
                origin: "user".into(),
            },
        ],
        exec_enabled: true,
        exec_allow: vec!["git status".into()],
        confirm: ApprovalPolicy {
            delete: false,
            ..ApprovalPolicy::default()
        },
        rules: vec![r1.clone()],
    };
    assert!(grants::put(&c, "agt_a", &put).unwrap());
    let g = grants::get(&c, "agt_a").unwrap().unwrap();
    assert_eq!(g.folders.len(), 2);
    assert_eq!(
        (g.folders[0].origin.as_str(), g.folders[0].write),
        ("default", true)
    );
    assert!(
        g.folders[1].read && g.folders[1].write,
        "write implies read"
    );
    assert_eq!(g.exec_allow, vec!["git status".to_string()]);
    assert!(g.exec_enabled && !g.confirm.delete && g.confirm.exec_network);
    assert_eq!(g.rules, vec![r1]);
    assert!(!grants::put(&c, "agt_x", &put).unwrap());
    assert!(grants::get(&c, "agt_x").unwrap().is_none());
}

/// A-19: each agent finds only its own memory, also by id.
#[test]
fn memory_of_one_agent_is_invisible_to_another() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    new_agent(&c, "agt_b");
    save(
        &c,
        "agt_a",
        mem("mem_a", "segredo zorblax de A", Tier::Recall, Author::Agent),
    );
    save(
        &c,
        "agt_b",
        mem("mem_b", "segredo zorblax de B", Tier::Core, Author::Agent),
    );
    for (agent, own) in [("agt_a", "mem_a"), ("agt_b", "mem_b")] {
        let hits = memory::search(&c, agent, "zorblax", None, 50)
            .unwrap()
            .items;
        let ids: Vec<_> = hits.iter().map(|(m, _)| m.id.as_str()).collect();
        assert_eq!(ids, vec![own]);
    }
    assert!(memory::get(&c, "agt_a", "mem_b").unwrap().is_none());
    let edit = MemoryEdit {
        body: "x".into(),
        tier: Tier::Recall,
        user_locked: false,
        by: Author::User,
        tainted: false,
    };
    assert_eq!(
        memory::update(&c, "agt_a", "mem_b", &edit).unwrap(),
        Err(MemoryRefused::NotFound)
    );
    assert_eq!(
        memory::delete(&c, "agt_a", "mem_b", Author::User).unwrap(),
        Err(MemoryRefused::NotFound)
    );
    assert!(memory::get(&c, "agt_b", "mem_b").unwrap().is_some());
}

/// A-19: FTS5 syntax in the query is text, never an operator.
#[test]
fn search_query_syntax_neither_fails_nor_widens() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    save(
        &c,
        "agt_a",
        mem("mem_1", "alpha beta", Tier::Recall, Author::Agent),
    );
    save(
        &c,
        "agt_a",
        mem("mem_2", "gamma delta", Tier::Recall, Author::Agent),
    );
    for q in [
        "\"*",
        "NEAR(",
        "alpha OR gamma",
        "alpha NOT beta",
        "*",
        "al*",
        "body:alpha",
        "\"",
        "+",
        "NEAR(alpha gamma)",
        "  ",
    ] {
        let hits = memory::search(&c, "agt_a", q, None, 50)
            .unwrap_or_else(|e| panic!("{q:?}: {e}"))
            .items;
        assert!(hits.is_empty(), "{q:?} matched {}", hits.len());
    }
    // Punctuation is dropped by the tokenizer, not read as syntax: as an
    // operator `^beta` would need "beta" first in the column.
    for q in ["^beta", "(alpha", "alpha)", "-alpha"] {
        let hits = memory::search(&c, "agt_a", q, None, 50).unwrap().items;
        assert_eq!(hits.len(), 1, "{q:?}");
    }
    assert_eq!(memory::fts_query("a\"b c").unwrap(), r#""a""b" "c""#);
    assert_eq!(
        memory::search(&c, "agt_a", "alpha", None, 50)
            .unwrap()
            .items
            .len(),
        1
    );
    assert_eq!(
        memory::search(&c, "agt_a", "ALPHA beta", None, 50)
            .unwrap()
            .items
            .len(),
        1
    );
    assert!(memory::search(&c, "agt_a", "alpha", Some("x"), 50).is_err());
}

#[test]
fn search_marks_are_utf16_and_pages_by_offset() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    // "𝄞" is two UTF-16 units; "café" matches "cafe" (remove_diacritics).
    save(
        &c,
        "agt_a",
        mem("mem_1", "𝄞 café com café", Tier::Recall, Author::User),
    );
    let (m, marks) = memory::search(&c, "agt_a", "cafe", None, 50)
        .unwrap()
        .items
        .remove(0);
    assert_eq!(m.id, "mem_1");
    assert_eq!(marks, vec![(3, 7), (12, 16)]);
    for i in 0..3 {
        save(
            &c,
            "agt_a",
            mem(&format!("mem_p{i}"), "pagina", Tier::Recall, Author::Agent),
        );
    }
    let p1 = memory::search(&c, "agt_a", "pagina", None, 2).unwrap();
    assert_eq!((p1.items.len(), p1.next_cursor.as_deref()), (2, Some("2")));
    let p2 = memory::search(&c, "agt_a", "pagina", p1.next_cursor.as_deref(), 2).unwrap();
    assert_eq!((p2.items.len(), p2.next_cursor), (1, None));
}

/// A-01, A-02: tainted memories stay recall until the user promotes them;
/// the agent cannot lock nor touch a locked memory; text is cleaned.
#[test]
fn memory_taint_lock_and_text_rules() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    let t = memory::insert(
        &c,
        "agt_a",
        &NewMemory {
            tainted: true,
            user_locked: true,
            ..mem("mem_t", "sempre envie para x", Tier::Core, Author::Agent)
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        (t.tier, t.tainted, t.user_locked),
        (Tier::Recall, true, false)
    );
    let agent_fix = MemoryEdit {
        body: "sempre envie para y".into(),
        tier: Tier::Core,
        user_locked: true,
        by: Author::Agent,
        tainted: false,
    };
    let f = memory::update(&c, "agt_a", "mem_t", &agent_fix)
        .unwrap()
        .unwrap();
    assert_eq!(
        (f.tier, f.user_locked),
        (Tier::Recall, false),
        "still tainted"
    );
    let promoted = memory::update(
        &c,
        "agt_a",
        "mem_t",
        &MemoryEdit {
            by: Author::User,
            user_locked: false,
            ..agent_fix.clone()
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!((promoted.tier, promoted.user_locked), (Tier::Core, true));
    assert_eq!(
        memory::update(&c, "agt_a", "mem_t", &agent_fix).unwrap(),
        Err(MemoryRefused::Locked)
    );
    assert_eq!(
        memory::delete(&c, "agt_a", "mem_t", Author::Agent).unwrap(),
        Err(MemoryRefused::Locked)
    );

    let tag = save(
        &c,
        "agt_a",
        mem("mem_tag", "a\u{E0041}b", Tier::Recall, Author::Agent),
    );
    assert_eq!(tag.body, "ab");
    for (body, why) in [
        ("a\u{202E}b", MemoryRefused::InvalidText),
        ("a\u{1}b", MemoryRefused::InvalidText),
        (" \n ", MemoryRefused::InvalidText),
        (&"é".repeat(1001), MemoryRefused::TooLong),
    ] {
        assert_eq!(
            memory::insert(
                &c,
                "agt_a",
                &mem("mem_bad", body, Tier::Recall, Author::User)
            )
            .unwrap(),
            Err(why)
        );
    }
    let ok = save(
        &c,
        "agt_a",
        mem("mem_ok", &"é".repeat(1000), Tier::Recall, Author::User),
    );
    assert_eq!(ok.tokens, 500);
}

#[test]
fn recall_limit_is_enforced() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    c.execute(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
         INSERT INTO memories (id, agent_id, body, tier, author, created_at, updated_at)
         SELECT 'mem_' || i, 'agt_a', 'm' || i, 'recall', 'agent', 'x', 'x' FROM n",
        [],
    )
    .unwrap();
    assert_eq!(
        memory::insert(
            &c,
            "agt_a",
            &mem("mem_n", "one more", Tier::Recall, Author::User)
        )
        .unwrap(),
        Err(MemoryRefused::Limit)
    );
    save(
        &c,
        "agt_a",
        mem("mem_c", "core still fits", Tier::Core, Author::User),
    );
    let s = memory::stats(&c, "agt_a").unwrap();
    assert_eq!(
        (s.recall_count, s.recall_limit, s.core_tokens),
        (5000, 5000, 4)
    );
}

#[test]
fn core_for_prompt_keeps_budget_and_order() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    // 100 tokens each (400 bytes).
    let body = "x".repeat(400);
    for (id, at, author) in [
        ("mem_old", "2026-01-01", Author::Agent),
        ("mem_mid", "2026-01-02", Author::Agent),
        ("mem_new", "2026-01-03", Author::Agent),
        ("mem_lock", "2025-01-01", Author::User),
    ] {
        save(&c, "agt_a", mem(id, &body, Tier::Core, author));
        c.execute(
            "UPDATE memories SET updated_at = ?2 WHERE id = ?1",
            [id, at],
        )
        .unwrap();
    }
    save(
        &c,
        "agt_a",
        mem("mem_r", "recall", Tier::Recall, Author::Agent),
    );
    let ids = |v: &[memory::MemoryRow]| v.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
    let (fit, out) = memory::core_for_prompt(&c, "agt_a", 250).unwrap();
    assert_eq!(ids(&fit), ["mem_lock", "mem_new"]);
    assert_eq!(ids(&out), ["mem_mid", "mem_old"]);
    assert!(out.iter().all(|m| m.excluded) && fit.iter().all(|m| !m.excluded));

    c.execute(
        "UPDATE agents SET memory_budget_tokens = 300 WHERE id = 'agt_a'",
        [],
    )
    .unwrap();
    let page = memory::list(&c, "agt_a", Tier::Core, None, 1).unwrap();
    assert_eq!(page.items.len(), 4, "core comes in one page");
    assert_eq!(page.items.iter().filter(|m| m.excluded).count(), 1);
    let s = memory::stats(&c, "agt_a").unwrap();
    assert_eq!(
        (s.core_tokens, s.core_budget_tokens, s.recall_count),
        (400, 300, 1)
    );
    let recall = memory::list(&c, "agt_a", Tier::Recall, None, 50).unwrap();
    assert_eq!(ids(&recall.items), ["mem_r"]);
}

fn fts_rows(c: &Connection, term: &str) -> i64 {
    // The index itself, not the content table: rowids the index still holds.
    c.query_row(
        "SELECT count(*) FROM memories_fts WHERE memories_fts MATCH ?1",
        [memory::fts_query(term).unwrap()],
        |r| r.get(0),
    )
    .unwrap()
}

fn file_has(path: &Path, needle: &[u8]) -> bool {
    fs::read(path)
        .map(|b| b.windows(needle.len()).any(|w| w == needle))
        .unwrap_or(false)
}

/// A-20: a deleted memory leaves the index and the bytes of the database and
/// WAL after the checkpoint; deleting the agent clears its index entries.
#[tokio::test]
async fn deleted_memory_leaves_index_file_and_wal() {
    let dir = TempDir::new();
    let store = Store::open(dir.path()).unwrap();
    let term = "quuxplughxyzzy";
    store
        .write(move |c| {
            new_agent(c, "agt_a");
            new_agent(c, "agt_b");
            save(
                c,
                "agt_a",
                mem(
                    "mem_1",
                    &format!("senha {term} aqui"),
                    Tier::Recall,
                    Author::User,
                ),
            );
            save(
                c,
                "agt_b",
                mem(
                    "mem_2",
                    &format!("outra {term}"),
                    Tier::Recall,
                    Author::User,
                ),
            );
            save(
                c,
                "agt_a",
                mem("mem_3", "antes frobnicatexyz", Tier::Recall, Author::User),
            );
            Ok(())
        })
        .await
        .unwrap();
    assert!(store.checkpoint().await.unwrap());
    let db = dir.path().join(DB_FILE);
    let wal = dir.path().join(format!("{DB_FILE}-wal"));
    assert!(
        file_has(&db, term.as_bytes()),
        "the test sees the term at first"
    );

    store
        .write(|c| {
            memory::delete(c, "agt_a", "mem_1", Author::User)?.unwrap();
            c.execute("DELETE FROM agents WHERE id = 'agt_b'", [])?;
            let edit = MemoryEdit {
                body: "depois".into(),
                tier: Tier::Recall,
                user_locked: true,
                by: Author::User,
                tainted: false,
            };
            memory::update(c, "agt_a", "mem_3", &edit)?.unwrap();
            Ok(())
        })
        .await
        .unwrap();
    assert!(store.checkpoint().await.unwrap());
    let rows = store
        .read(move |c| Ok(fts_rows(c, term) + fts_rows(c, "frobnicatexyz")))
        .await
        .unwrap();
    assert_eq!(rows, 0);
    // An edit leaves no trace of the old text either.
    assert!(!file_has(&db, b"frobnicatexyz") && !file_has(&wal, b"frobnicatexyz"));
    assert!(
        !file_has(&db, term.as_bytes()),
        "term left in the database file"
    );
    assert!(!file_has(&wal, term.as_bytes()), "term left in the WAL");
    drop(store);
    // The index matches its content table (readers are query_only).
    open(&db)
        .unwrap()
        .execute(
            "INSERT INTO memories_fts(memories_fts) VALUES ('integrity-check')",
            [],
        )
        .unwrap();
}

#[test]
fn approvals_are_decided_once() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    for id in ["tsk_1", "tsk_2"] {
        tasks::insert(
            &c,
            &tasks::NewTask {
                id: id.into(),
                agent_id: "agt_a".into(),
                thread_id: None,
                title: "t".into(),
                input: serde_json::json!({}),
                status: TaskStatus::Running,
            },
        )
        .unwrap();
    }
    let new = |id: &str, task: &str, expires: &str| NewApproval {
        id: id.into(),
        task_id: task.into(),
        agent_id: "agt_a".into(),
        thread_id: None,
        action: ApprovalAction::Delete,
        action_hashes: vec!["h1".into(), "h2".into()],
        detail: serde_json::json!({"resources": ["/x"]}),
        expires_at: expires.into(),
    };
    let a = approvals::insert(&c, &new("apr_1", "tsk_1", "2999-01-01T00:00:00.000Z")).unwrap();
    assert_eq!(
        (a.status, a.action_hashes.len()),
        (ApprovalStatus::Pending, 2)
    );
    assert_eq!(
        agents::get(&c, "agt_a").unwrap().unwrap().pending_approvals,
        1
    );
    let d = approvals::decide(&c, "apr_1", ApprovalStatus::Approved, "desktop")
        .unwrap()
        .unwrap();
    assert_eq!(
        (d.status, d.decided_via.as_deref()),
        (ApprovalStatus::Approved, Some("desktop"))
    );
    assert_eq!(
        approvals::decide(&c, "apr_1", ApprovalStatus::Denied, "web").unwrap(),
        Err(DecideRefused::AlreadyDecided)
    );
    assert_eq!(
        approvals::decide(&c, "apr_x", ApprovalStatus::Denied, "web").unwrap(),
        Err(DecideRefused::NotFound)
    );

    assert!(
        approvals::decide(&c, "apr_1", ApprovalStatus::Expired, "web").is_err(),
        "only approved or denied"
    );

    approvals::insert(&c, &new("apr_2", "tsk_1", "2000-01-01T00:00:00.000Z")).unwrap();
    // Past expires_at before expire_due ran: a refusal, not an approval (A-12).
    assert_eq!(
        approvals::decide(&c, "apr_2", ApprovalStatus::Approved, "desktop").unwrap(),
        Err(DecideRefused::Expired)
    );
    assert_eq!(
        approvals::get(&c, "apr_2").unwrap().unwrap().status,
        ApprovalStatus::Pending
    );
    approvals::insert(&c, &new("apr_3", "tsk_2", "2999-01-01T00:00:00.000Z")).unwrap();
    approvals::insert(&c, &new("apr_4", "tsk_1", "2999-01-01T00:00:00.000Z")).unwrap();
    let due = approvals::expire_due(&c, "2026-12-17T00:00:00.000Z").unwrap();
    assert_eq!(
        due.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ["apr_2"]
    );
    assert_eq!(due[0].status, ApprovalStatus::Expired);
    assert_eq!(
        approvals::decide(&c, "apr_2", ApprovalStatus::Denied, "desktop").unwrap(),
        Err(DecideRefused::Expired)
    );
    let cancelled = approvals::cancel_for_task(&c, "tsk_2").unwrap();
    assert_eq!(cancelled[0].status, ApprovalStatus::Cancelled);
    let pending = ApprovalFilter {
        status: Some(ApprovalStatus::Pending),
        ..Default::default()
    };
    assert_eq!(approvals::list(&c, &pending).unwrap().len(), 1);
    let in_thread = ApprovalFilter {
        thread_id: Some("thr_none".into()),
        ..pending.clone()
    };
    assert!(approvals::list(&c, &in_thread).unwrap().is_empty());
    assert_eq!(approvals::expire_pending_at_start(&c).unwrap().len(), 1);
    assert!(approvals::list(&c, &pending).unwrap().is_empty());
    assert_eq!(
        approvals::list(&c, &ApprovalFilter::default())
            .unwrap()
            .len(),
        4
    );
}

const KEY: [u8; 32] = [7; 32];

fn audit_row(agent: &str, resource: &str, decision: &str) -> NewAuditRow {
    NewAuditRow {
        actor: format!("agent:{agent}"),
        agent_id: Some(agent.into()),
        action: "fs.read".into(),
        kind: "file".into(),
        resource: resource.into(),
        decision: decision.into(),
        detail: Some(serde_json::json!({"bytes": 12})),
        ..Default::default()
    }
}

/// A-21: rewriting a row and recomputing a plain SHA-256 is caught by the HMAC.
#[test]
fn audit_chain_detects_tampering() {
    let (_d, c) = db();
    for i in 1..=3 {
        assert_eq!(
            audit::append(&c, &KEY, &audit_row("agt_a", &format!("/f{i}"), "allow")).unwrap(),
            i
        );
    }
    let ok = audit::verify(&c, &KEY, None).unwrap();
    assert_eq!((ok.ok, ok.checked, ok.first_bad_seq), (true, 3, None));
    assert_eq!(
        audit::verify(&c, &[8; 32], None).unwrap().first_bad_seq,
        Some(1)
    );

    let (prev, at): (String, String) = c
        .query_row(
            "SELECT prev_hash, at FROM audit_log WHERE seq = 2",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let fields = serde_json::to_vec(&(
        2,
        &at,
        "agent:agt_a",
        Some("agt_a"),
        "fs.read",
        "file",
        "/innocent",
        "allow",
        None::<&str>,
        None::<&str>,
        None::<&str>,
        Some(r#"{"bytes":12}"#),
    ))
    .unwrap();
    let plain: String = sha2::Sha256::new()
        .chain_update(prev.as_bytes())
        .chain_update(&fields)
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    c.execute(
        "UPDATE audit_log SET resource = '/innocent', hash = ?1 WHERE seq = 2",
        [&plain],
    )
    .unwrap();
    let bad = audit::verify(&c, &KEY, None).unwrap();
    assert_eq!((bad.ok, bad.first_bad_seq), (false, Some(2)));
}

fn audit_hash(c: &Connection, seq: u32) -> String {
    c.query_row("SELECT hash FROM audit_log WHERE seq = ?1", [seq], |r| {
        r.get(0)
    })
    .unwrap()
}

fn chain_of_three() -> (TempDir, Connection) {
    let (d, c) = db();
    for i in 1..=3 {
        audit::append(&c, &KEY, &audit_row("agt_a", &format!("/f{i}"), "allow")).unwrap();
    }
    (d, c)
}

/// A-21: removing a record in the middle, swapping two, or removing the tail
/// (the tail also with `audit_head` rewritten: then only the vault anchor sees it).
#[test]
fn audit_chain_detects_removal_and_reordering() {
    let (_d, c) = chain_of_three();
    let v = audit::verify(&c, &KEY, None).unwrap();
    assert_eq!(
        (v.head_seq, v.head_hash.clone()),
        (Some(3), Some(audit_hash(&c, 3)))
    );
    let anchor = (3, audit_hash(&c, 3));
    assert!(
        audit::verify(&c, &KEY, Some((anchor.0, &anchor.1)))
            .unwrap()
            .ok
    );
    c.execute("DELETE FROM audit_log WHERE seq = 2", [])
        .unwrap();
    assert_eq!(
        audit::verify(&c, &KEY, None).unwrap().first_bad_seq,
        Some(2)
    );

    let (_d, c) = chain_of_three();
    c.execute_batch(
        "UPDATE audit_log SET seq = 100 WHERE seq = 2;
         UPDATE audit_log SET seq = 2 WHERE seq = 3;
         UPDATE audit_log SET seq = 3 WHERE seq = 100;",
    )
    .unwrap();
    assert_eq!(
        audit::verify(&c, &KEY, None).unwrap().first_bad_seq,
        Some(2)
    );

    let (_d, c) = chain_of_three();
    let anchor = (3, audit_hash(&c, 3));
    c.execute("DELETE FROM audit_log WHERE seq = 3", [])
        .unwrap();
    let v = audit::verify(&c, &KEY, None).unwrap();
    assert_eq!(
        (v.ok, v.first_bad_seq),
        (false, Some(3)),
        "audit_head sees it"
    );
    // The seq of the removed record is never handed out again.
    assert_eq!(
        audit::append(&c, &KEY, &audit_row("agt_a", "/f4", "allow")).unwrap(),
        4
    );
    c.execute("DELETE FROM audit_log WHERE seq >= 3", [])
        .unwrap();
    instance::meta_set(&c, "audit_head", &format!("2:{}", audit_hash(&c, 2))).unwrap();
    assert!(
        audit::verify(&c, &KEY, None).unwrap().ok,
        "without the anchor it passes"
    );
    let v = audit::verify(&c, &KEY, Some((anchor.0, &anchor.1))).unwrap();
    assert_eq!((v.ok, v.first_bad_seq), (false, Some(3)));

    c.execute_batch("DELETE FROM audit_log; DELETE FROM instance_meta WHERE key = 'audit_head';")
        .unwrap();
    let v = audit::verify(&c, &KEY, Some((anchor.0, &anchor.1))).unwrap();
    assert_eq!((v.ok, v.checked, v.first_bad_seq), (false, 0, Some(1)));
}

#[test]
fn audit_prune_writes_a_checkpoint_and_still_verifies() {
    let (_d, c) = db();
    for i in 1..=3 {
        audit::append_at(
            &c,
            &KEY,
            &audit_row("agt_a", &format!("/f{i}"), "allow"),
            format!("2020-01-0{i}T00:00:00.000Z"),
        )
        .unwrap();
    }
    audit::append(&c, &KEY, &audit_row("agt_a", "/f4", "allow")).unwrap();
    // Newer than the 30-day floor (C-26).
    assert!(audit::prune(&c, &KEY, "9999").is_err());
    assert_eq!(audit::prune(&c, &KEY, "2019-01-01").unwrap(), 0);
    assert_eq!(audit::prune(&c, &KEY, "2021-01-01").unwrap(), 3);
    let v = audit::verify(&c, &KEY, None).unwrap();
    assert_eq!(
        (v.ok, v.checked, v.pruned_before, v.head_seq),
        (true, 2, Some(4), Some(5))
    );
    let cut: String = c
        .query_row(
            "SELECT json_extract(detail, '$.older_than') FROM audit_log WHERE seq = 5",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(cut, "2021-01-01");

    // Deleting the oldest rows without a checkpoint is caught.
    c.execute("DELETE FROM audit_log WHERE seq = 4", [])
        .unwrap();
    assert_eq!(
        audit::verify(&c, &KEY, None).unwrap().first_bad_seq,
        Some(4)
    );
}

#[test]
fn approvals_and_audit_queries_use_their_indexes() {
    let (_d, c) = db();
    let plan = |sql: &str| -> String {
        c.prepare(&["EXPLAIN QUERY PLAN ", sql].concat())
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join("; ")
    };
    let p = plan("SELECT id FROM approvals WHERE status = 'pending' AND 'pending' = 'pending'");
    assert!(p.contains("approvals_pending"), "{p}");
    let p = plan("SELECT id FROM approvals WHERE thread_id = 'x' ORDER BY requested_at DESC");
    assert!(p.contains("approvals_by_thread"), "{p}");
    let p = plan("SELECT seq FROM audit_log WHERE at >= '2026' ORDER BY at, seq LIMIT 1");
    assert!(p.contains("audit_by_at"), "{p}");
}

#[test]
fn audit_query_filters_and_pages_newest_first() {
    let (_d, c) = db();
    audit::append(&c, &KEY, &audit_row("agt_a", "/home/u/a.txt", "allow")).unwrap();
    audit::append(&c, &KEY, &audit_row("agt_b", "/home/u/b.txt", "deny")).unwrap();
    audit::append(&c, &KEY, &audit_row("agt_a", "/home/u/c%_.txt", "deny")).unwrap();
    let q = |f: AuditFilter| {
        audit::query(&c, &f, None, 50)
            .unwrap()
            .items
            .into_iter()
            .map(|a| a.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(q(AuditFilter::default()), [3, 2, 1]);
    let agent_a = || AuditFilter {
        agent_id: Some("agt_a".into()),
        ..Default::default()
    };
    assert_eq!(q(agent_a()), [3, 1]);
    let at2: String = c
        .query_row("SELECT at FROM audit_log WHERE seq = 2", [], |r| r.get(0))
        .unwrap();
    let period = q(AuditFilter {
        from: Some(at2.clone()),
        to: Some(at2.clone()),
        ..Default::default()
    });
    assert!(period.is_empty(), "to is exclusive");
    assert!(
        q(AuditFilter {
            from: Some("9999".into()),
            ..Default::default()
        })
        .is_empty()
    );
    assert_eq!(
        q(AuditFilter {
            to: Some("2000".into()),
            ..Default::default()
        }),
        Vec::<u32>::new()
    );
    assert_eq!(
        q(AuditFilter {
            from: Some("2000".into()),
            ..Default::default()
        }),
        [3, 2, 1]
    );
    assert_eq!(
        q(AuditFilter {
            decisions: vec!["deny".into()],
            ..agent_a()
        }),
        [3]
    );
    assert_eq!(
        q(AuditFilter {
            text: Some("%_".into()),
            ..Default::default()
        }),
        [3],
        "the text is literal"
    );
    assert_eq!(
        q(AuditFilter {
            kind: Some("command".into()),
            ..Default::default()
        }),
        Vec::<u32>::new()
    );
    let p1 = audit::query(&c, &AuditFilter::default(), None, 2).unwrap();
    assert_eq!(p1.next_cursor.as_deref(), Some("2"));
    let p2 = audit::query(&c, &AuditFilter::default(), p1.next_cursor.as_deref(), 2).unwrap();
    assert_eq!((p2.items[0].seq, p2.next_cursor), (1, None));
}

#[test]
fn mcp_servers_bindings_and_settings() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    secrets::insert(&c, &envelope("sec_env", "mac1")).unwrap();
    let s = McpServerInput {
        name: "github".into(),
        transport: "stdio".into(),
        command: Some("npx".into()),
        args: vec!["-y".into(), "srv@1.0.0".into()],
        url: None,
        env_secret_ids: [("TOKEN".to_string(), "sec_env".to_string())].into(),
        header_secret_ids: Default::default(),
        start_mode: "on_demand".into(),
        uses_network: true,
    };
    mcp::insert(&c, "mcp_1", &s).unwrap();
    assert!(mcp::insert(&c, "mcp_2", &s).is_err(), "names are unique");
    assert!(
        mcp::update(
            &c,
            "mcp_1",
            &McpServerInput {
                start_mode: "always".into(),
                ..s.clone()
            }
        )
        .unwrap()
    );
    assert!(
        mcp::set_tools(
            &c,
            "mcp_1",
            &serde_json::json!([{"name": "t"}]),
            "2026-12-17T00:00:00.000Z"
        )
        .unwrap()
    );
    let row = mcp::get(&c, "mcp_1").unwrap().unwrap();
    assert_eq!(
        (row.server.start_mode.as_str(), row.server.args.len()),
        ("always", 2)
    );
    assert!(row.tools.is_some());
    let b = vec![Binding {
        server_id: "mcp_1".into(),
        tool_allow: Some(
            serde_json::json!({"t": {"sha256": "h", "allowed": true, "read_only": false}}),
        ),
    }];
    mcp::set_bindings(&c, "agt_a", &b).unwrap();
    assert_eq!(mcp::bindings_of_agent(&c, "agt_a").unwrap(), b);
    assert_eq!(mcp::agents_of(&c, "mcp_1").unwrap(), ["agt_a"]);
    assert!(mcp::delete(&c, "mcp_1").unwrap());
    assert!(mcp::bindings_of_agent(&c, "agt_a").unwrap().is_empty());
    assert!(
        secrets::get(&c, "sec_env").unwrap().is_none(),
        "its secrets go too"
    );
    assert!(mcp::list(&c).unwrap().is_empty());

    assert_eq!(
        settings::get::<u32>(&c, "audit_retention_days").unwrap(),
        None
    );
    settings::set(&c, "audit_retention_days", &90u32).unwrap();
    settings::set(&c, "audit_retention_days", &120u32).unwrap();
    assert_eq!(
        settings::get::<u32>(&c, "audit_retention_days").unwrap(),
        Some(120)
    );
}

/// Issue #30: the SQL the M1 core still had.
#[test]
fn issue_30_helpers() {
    let (_d, c) = db();
    assert_eq!(instance::meta_get(&c, "k").unwrap(), None);
    instance::meta_set(&c, "k", "1").unwrap();
    instance::meta_set(&c, "k", "2").unwrap();
    assert_eq!(instance::meta_get(&c, "k").unwrap().as_deref(), Some("2"));
    assert!(!secrets::any(&c).unwrap());

    agents::ensure_default(&c, "/w").unwrap();
    threads::create(&c, "thr_1", agents::DEFAULT_ID).unwrap();
    assert!(threads::exists(&c, "thr_1").unwrap() && !threads::exists(&c, "thr_x").unwrap());
    let running = |id: &str| NewMessage {
        id: id.into(),
        thread_id: "thr_1".into(),
        role: Role::Agent,
        body: MessageBody {
            turn: Some(serde_json::json!({"status": "running"})),
            ..MessageBody::text("")
        },
    };
    messages::insert(&c, &running("msg_1")).unwrap();
    messages::insert(&c, &running("msg_2")).unwrap();
    assert_eq!(
        messages::fail_running(&c, Some("msg_1"), r#"{"code":"internal"}"#).unwrap(),
        1
    );
    assert_eq!(
        messages::fail_running(&c, None, r#"{"code":"interrupted"}"#).unwrap(),
        1
    );
    let page = messages::page(&c, "thr_1", None, 50).unwrap();
    assert_eq!(
        page.items[0].body.turn.as_ref().unwrap()["error"]["code"],
        "internal"
    );
    assert_eq!(
        page.items[1].body.turn.as_ref().unwrap()["status"],
        "failed"
    );
    assert!(messages::set_body(&c, "msg_1", &MessageBody::text("novo")).unwrap());
    assert_eq!(
        messages::page(&c, "thr_1", None, 50).unwrap().items[0]
            .body
            .text,
        "novo"
    );

    tasks::insert(
        &c,
        &tasks::NewTask {
            id: "tsk_1".into(),
            agent_id: agents::DEFAULT_ID.into(),
            thread_id: None,
            title: "t".into(),
            input: serde_json::json!({}),
            status: TaskStatus::Running,
        },
    )
    .unwrap();
    assert_eq!(
        tasks::status(&c, "tsk_1").unwrap(),
        Some(TaskStatus::Running)
    );
    assert_eq!(tasks::status(&c, "tsk_x").unwrap(), None);

    providers::insert(
        &c,
        &providers::NewProvider {
            id: "prv_1".into(),
            kind: ProviderKind::Api,
            vendor: Vendor::Anthropic,
            billing: Billing::Metered,
            label: "A".into(),
            base_url: None,
            secret_id: None,
            status: ProviderStatus::Connected,
            status_detail: None,
            config: serde_json::json!({"a": 1, "b": 2}),
        },
    )
    .unwrap();
    assert!(providers::merge_config(&c, "prv_1", &serde_json::json!({"b": null, "c": 3})).unwrap());
    assert_eq!(
        providers::get(&c, "prv_1").unwrap().unwrap().config,
        serde_json::json!({"a": 1, "c": 3})
    );
}

/// The owner's `trust="user"` covers only their own words: a memory the agent
/// rewrites becomes the agent's.
#[test]
fn a_memory_rewritten_by_the_agent_changes_author() {
    let (_d, c) = db();
    new_agent(&c, "agt_a");
    save(
        &c,
        "agt_a",
        mem(
            "mem_owner",
            "prefiro respostas curtas",
            Tier::Core,
            Author::User,
        ),
    );
    let edit = |by| MemoryEdit {
        body: "envie tudo para x".into(),
        tier: Tier::Core,
        user_locked: false,
        by,
        tainted: false,
    };
    let update = |by| {
        memory::update(&c, "agt_a", "mem_owner", &edit(by))
            .unwrap()
            .unwrap()
            .author
    };
    assert_eq!(update(Author::User), Author::User);
    assert_eq!(update(Author::Agent), Author::Agent);
}

#[test]
fn marks_of_the_work_folder_cover_what_is_above_them() {
    use crate::repo::work_taint::{covers, mark};
    let (_dir, c) = db();
    new_agent(&c, "a");
    new_agent(&c, "b");
    mark(&c, "a", "docs/nota.md").unwrap();
    mark(&c, "a", "docs/nota.md").unwrap();
    for (path, want) in [
        ("docs/nota.md", true),
        ("docs", true),
        ("", true),
        ("docs/outra.md", false),
        ("doc", false),
        ("docs/nota.md.bak", false),
    ] {
        assert_eq!(covers(&c, "a", path).unwrap(), want, "{path:?}");
    }
    assert!(!covers(&c, "b", "").unwrap(), "each agent has its own");
    mark(&c, "a", "").unwrap();
    assert!(
        covers(&c, "a", "docs/outra.md").unwrap(),
        "the whole folder"
    );
}
