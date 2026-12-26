//! M3 repositories (docs/arquitetura/m3-plano.md).

use oly_domain::{Billing, CliAuthState, CliIntegrity, ProviderKind, ProviderStatus, Vendor};
use rusqlite::Connection;

use super::*;
use crate::repo::cli_runtimes::{self, CliRuntime};
use crate::repo::providers::{self, NewProvider};

fn db() -> (TempDir, Connection) {
    let dir = TempDir::new();
    fs::create_dir_all(dir.path()).unwrap();
    let mut c = open(&dir.path().join(DB_FILE)).unwrap();
    migrate::migrate(&mut c).unwrap();
    (dir, c)
}

fn cli_provider(id: &str, vendor: Vendor) -> NewProvider {
    NewProvider {
        id: id.into(),
        kind: ProviderKind::Cli,
        vendor,
        billing: Billing::Subscription,
        label: "Claude Code".into(),
        base_url: None,
        secret_id: None,
        status: ProviderStatus::Connected,
        status_detail: None,
        config: serde_json::json!({}),
    }
}

#[test]
fn a_cli_runtime_is_replaced_in_place_and_goes_with_its_provider() {
    let (_d, c) = db();
    providers::insert(&c, &cli_provider("p1", Vendor::ClaudeCode)).unwrap();
    let mut rt = CliRuntime {
        provider_id: "p1".into(),
        exe_path: "/h/.local/share/claude/versions/2.1.357".into(),
        version: Some("2.1.357".into()),
        sha256: Some("ab".into()),
        integrity: CliIntegrity::Unverifiable,
        auth_state: CliAuthState::Unknown,
        terms_read_at: Some("2026-12-03".into()),
        checked_at: String::new(),
    };
    cli_runtimes::put(&c, &rt).unwrap();
    rt.auth_state = CliAuthState::LoggedIn;
    cli_runtimes::put(&c, &rt).unwrap();
    let got = cli_runtimes::get(&c, "p1").unwrap().unwrap();
    assert_eq!(got.auth_state, CliAuthState::LoggedIn);
    assert!(!got.checked_at.is_empty());
    assert_eq!(cli_runtimes::list(&c).unwrap().len(), 1);
    providers::delete(&c, "p1").unwrap();
    assert!(cli_runtimes::get(&c, "p1").unwrap().is_none());
}

/// SRS §8.3 rule 4: one account per CLI per instance.
#[test]
fn a_second_subscription_of_the_same_cli_is_refused() {
    let (_d, c) = db();
    providers::insert(&c, &cli_provider("p1", Vendor::ClaudeCode)).unwrap();
    assert!(providers::insert(&c, &cli_provider("p2", Vendor::ClaudeCode)).is_err());
    providers::insert(&c, &cli_provider("p3", Vendor::Codex)).unwrap();
}

#[test]
fn authorising_a_bot_in_a_project_grants_no_folder() {
    use crate::repo::{agents, grants, projects};
    let (_d, c) = db();
    let a = agents::ensure_default(&c, "/w").unwrap();
    projects::create(&c, "prj1", "Site", None, "/home/u/site").unwrap();
    let before = grants::get(&c, &a).unwrap().unwrap().folders;
    let added = projects::set_agents(&c, "prj1", std::slice::from_ref(&a)).unwrap();
    assert_eq!(added, vec![a.clone()]);
    assert_eq!(projects::agents_of(&c, "prj1").unwrap(), vec![a.clone()]);
    assert_eq!(grants::get(&c, &a).unwrap().unwrap().folders, before);
    assert_eq!(projects::counts(&c, "prj1").unwrap().agents, 1);
    projects::set_agents(&c, "prj1", &[]).unwrap();
    assert!(projects::agents_of(&c, "prj1").unwrap().is_empty());
}

#[test]
fn one_team_per_project_and_a_paged_timeline() {
    use crate::repo::{agents, projects};
    let (_d, c) = db();
    let a = agents::ensure_default(&c, "/w").unwrap();
    projects::create(&c, "prj1", "Site", Some("x"), "/home/u/site").unwrap();
    projects::set_team(
        &c,
        "prj1",
        "Equipe",
        &a,
        &[(a.clone(), Some("revisor".into()))],
    )
    .unwrap();
    let t = projects::set_team(&c, "prj1", "Equipe 2", &a, &[]).unwrap();
    assert_eq!((t.name.as_str(), t.members.len()), ("Equipe 2", 0));
    for i in 0..3 {
        projects::timeline_add(
            &c,
            "prj1",
            "task.started",
            Some(&a),
            &format!("tsk{i}"),
            "pedido",
        )
        .unwrap();
    }
    let first = projects::timeline_page(&c, "prj1", None, None, 2).unwrap();
    assert_eq!(first.len(), 2);
    let last = first.last().unwrap();
    let rest =
        projects::timeline_page(&c, "prj1", Some(&a), Some((&last.at, &last.id)), 2).unwrap();
    assert_eq!(rest.len(), 1);
    assert!(
        projects::timeline_page(&c, "prj1", Some("nobody"), None, 5)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_session_keeps_its_folder_and_the_direct_agent_stays_out_of_lists() {
    use crate::repo::{agents, projects, threads, workspaces};
    let (_d, c) = db();
    let bot = agents::ensure_default(&c, "/w").unwrap();
    projects::create(&c, "prj1", "Site", None, "/home/u/site").unwrap();
    agents::create(
        &c,
        &agents::NewAgent {
            id: "agt_direct".into(),
            name: "Optimuslyss".into(),
            role: None,
            description: None,
            icon_json: "{}".into(),
            workdir: "/w2".into(),
            model: None,
            reasoning: None,
        },
    )
    .unwrap();
    workspaces::set_direct_agent(&c, "prj1", "agt_direct").unwrap();
    assert!(agents::get(&c, "agt_direct").unwrap().unwrap().direct);
    let listed: Vec<String> = agents::list(&c, true)
        .unwrap()
        .into_iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(listed, vec![bot.clone()]);
    // The last bot cannot be archived because a `direct` one is left.
    assert!(agents::set_archived(&c, &bot, true).unwrap().is_err());

    let b = workspaces::NewBranch {
        branch: "fix-login".into(),
        base_ref: "main".into(),
        base_sha: "abc".into(),
    };
    workspaces::insert(&c, "wsp1", "prj1", "/home/u/site", None).unwrap();
    workspaces::insert(&c, "wsp2", "prj1", "/wt/fix-login", Some(&b)).unwrap();
    assert!(workspaces::insert(&c, "wsp3", "prj1", "/wt/fix-login", Some(&b)).is_err());
    let kinds: Vec<bool> = workspaces::list(&c, "prj1")
        .unwrap()
        .iter()
        .map(|w| w.worktree)
        .collect();
    assert_eq!(kinds, vec![false, true]);

    threads::create_in(&c, "thr1", "agt_direct", Some("prj1"), "app").unwrap();
    threads::create(&c, "thr2", &bot).unwrap();
    assert!(workspaces::attach(&c, "thr1", "wsp2").unwrap());
    assert!(!workspaces::attach(&c, "thr1", "wsp1").unwrap(), "for good");
    assert_eq!(
        workspaces::of_thread(&c, "thr1").unwrap().unwrap().branch,
        Some("fix-login".into())
    );
    assert_eq!(workspaces::of_thread(&c, "thr2").unwrap(), None);
    let page = threads::list_page(&c, None, 10).unwrap().items;
    let t = page.iter().find(|t| t.id == "thr1").unwrap();
    assert_eq!(
        (t.branch.as_deref(), t.project_id.as_deref(), t.direct),
        (Some("fix-login"), Some("prj1"), true)
    );
    assert_eq!(t.agent_id.as_deref(), Some("agt_direct"));
    // A delegated task's thread is not one of the owner's conversations.
    threads::create_in(&c, "thr3", &bot, Some("prj1"), "team").unwrap();
    assert_eq!(threads::list_page(&c, None, 10).unwrap().items.len(), 2);

    // A removed folder leaves the list and frees its path; the thread still names it.
    assert!(workspaces::set_removed(&c, "wsp2").unwrap());
    assert_eq!(workspaces::list(&c, "prj1").unwrap().len(), 1);
    assert!(
        workspaces::of_thread(&c, "thr1")
            .unwrap()
            .unwrap()
            .removed_at
            .is_some()
    );
    workspaces::insert(&c, "wsp3", "prj1", "/wt/fix-login", Some(&b)).unwrap();
    workspaces::set_trusted(&c, "prj1", true).unwrap();
    assert!(workspaces::access(&c, "prj1").unwrap().unwrap().trusted);
}
