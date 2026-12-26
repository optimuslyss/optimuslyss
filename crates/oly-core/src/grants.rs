//! Permissions tab of an agent (EST-04, plan §4, C-11): folders, commands,
//! confirmations and "Sempre" rules. Narrowing applies at once; widening
//! opens the native dialog with a text the core builds (C-15), escaped so a
//! path cannot hide what it is (A-11). Every change is audited in the same
//! transaction (A-21).

use std::path::{Path, PathBuf};

use oly_domain::ApiError;
use oly_domain::policy::{ApprovalPolicy, IsolationLevel, IsolationStatus};
use oly_policy::FolderRule;
use oly_store::repo::grants::{self, FolderRow, GrantsRow, RuleRow};
use serde_json::json;

use crate::agents::tilde;
use crate::{Core, store_err};

#[derive(Debug, Clone)]
pub struct FolderView {
    /// Canonical, shown with `~`.
    pub path: String,
    pub read: bool,
    pub write: bool,
    /// `default`, `project` or `user`.
    pub origin: String,
    pub exists: bool,
}

#[derive(Debug, Clone)]
pub struct GrantsView {
    pub agent_id: String,
    pub folders: Vec<FolderView>,
    pub exec_enabled: bool,
    pub exec_allow: Vec<String>,
    pub confirm: ApprovalPolicy,
    pub rules: Vec<RuleRow>,
    pub isolation: IsolationStatus,
    pub exec_always_asks: bool,
}

#[derive(Debug, Clone)]
pub struct FolderInput {
    pub path: String,
    pub read: bool,
    pub write: bool,
}

#[derive(Debug, Clone)]
pub struct GrantsInput {
    pub folders: Vec<FolderInput>,
    pub exec_enabled: bool,
    pub exec_allow: Vec<String>,
    pub confirm: ApprovalPolicy,
    pub keep_rules: Vec<String>,
}

/// Every command asks whatever the tab says: Windows (D-7) or a Linux kernel
/// without Landlock (A-08.6).
pub(crate) fn exec_always_asks(isolation: &IsolationStatus) -> bool {
    cfg!(windows) || isolation.level == IsolationLevel::Unavailable
}

/// Control, bidi and invisible characters become `⟨U+202E⟩`, so the text of a
/// native dialog shows what the path or command really is (A-11).
pub(crate) fn visible(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let hidden = c.is_control()
            || matches!(c,
                '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{00AD}' | '\u{034F}' | '\u{061C}'
                | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{180E}' | '\u{3164}'
                | '\u{FFA0}' | '\u{E0000}'..='\u{E007F}');
        if hidden {
            out.push_str(&format!("⟨U+{:04X}⟩", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .and_then(|h| std::fs::canonicalize(h).ok())
}

/// `path` is inside a denied path, or contains one.
pub(crate) fn touches(path: &Path, deny: &[PathBuf]) -> bool {
    deny.iter()
        .any(|d| path.starts_with(d) || d.starts_with(path))
}

/// What widened, one line per change, in the dialog's language.
fn widened(old: &GrantsRow, new: &GrantsRow, pt: bool, always_asks: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for f in new.folders.iter().filter(|f| f.origin != "default") {
        let before = old.folders.iter().find(|o| o.path == f.path);
        let shown = visible(&tilde(&f.path));
        if f.write && !before.is_some_and(|o| o.write) {
            lines.push(if pt {
                format!("Ler e alterar: {shown}")
            } else {
                format!("Read and change: {shown}")
            });
        } else if f.read && !before.is_some_and(|o| o.read || o.write) {
            lines.push(if pt {
                format!("Ler: {shown}")
            } else {
                format!("Read: {shown}")
            });
        }
    }
    if new.exec_enabled && !old.exec_enabled {
        lines.push(if pt {
            "Rodar comandos no terminal".into()
        } else {
            "Run commands in the terminal".into()
        });
        if always_asks {
            lines.push(if pt {
                "Atenção: nesta máquina os comandos não rodam isolados; cada um vai pedir confirmação.".into()
            } else {
                "Warning: on this machine commands do not run isolated; each one will ask.".into()
            });
        }
    }
    for p in new
        .exec_allow
        .iter()
        .filter(|p| !old.exec_allow.contains(p))
    {
        let p = visible(p);
        lines.push(if pt {
            format!("Rodar sem perguntar: {p}")
        } else {
            format!("Run without asking: {p}")
        });
    }
    let (o, n) = (&old.confirm, &new.confirm);
    for (was, now, pt_text, en_text) in [
        (
            o.delete,
            n.delete,
            "Apagar arquivos sem perguntar",
            "Delete files without asking",
        ),
        (
            o.write_outside,
            n.write_outside,
            "Alterar arquivos fora da pasta dele sem perguntar",
            "Change files outside its folder without asking",
        ),
        (
            o.exec_unlisted,
            n.exec_unlisted,
            "Rodar qualquer comando sem perguntar",
            "Run any command without asking",
        ),
        (
            o.exec_network,
            n.exec_network,
            "Comandos com rede sem perguntar",
            "Commands with network without asking",
        ),
    ] {
        if was && !now {
            lines.push(if pt { pt_text.into() } else { en_text.into() });
        }
    }
    lines
}

impl Core {
    /// The instance's deny list (A-05 item 4): app data and CLI credentials.
    pub(crate) fn deny_list(&self) -> Vec<PathBuf> {
        let home = home().unwrap_or_default();
        let data = std::fs::canonicalize(&self.data_dir).unwrap_or_else(|_| self.data_dir.clone());
        let mut deny = oly_policy::default_deny(&home, &data);
        // The catalog may add CLI credential paths; it never removes a built-in one.
        deny.extend(
            self.catalog
                .clis()
                .iter()
                .flat_map(|c| &c.deny_paths)
                .filter(|p| !p.is_empty() && !p.starts_with('/') && !p.contains(".."))
                .map(|p| home.join(p)),
        );
        // `~/.ssh` may be a link into a dotfiles folder: deny the target too.
        let real: Vec<PathBuf> = deny
            .iter()
            .filter_map(|d| std::fs::canonicalize(d).ok())
            .filter(|r| !deny.contains(r))
            .collect();
        deny.extend(real);
        deny
    }

    /// The granted folders as they are now, checked on every use: one swapped
    /// for a link, or that holds a denied path, gives nothing. The sandbox
    /// cannot carve a denied path out of a folder, so the whole folder goes.
    pub(crate) fn live_folders(&self, folders: &[FolderRow], work_dir: &Path) -> Vec<FolderRule> {
        let deny = self.deny_list();
        folders
            .iter()
            .map(|f| FolderRule {
                path: PathBuf::from(&f.path),
                read: f.read || f.write,
                write: f.write,
            })
            .filter(|f| {
                f.path == work_dir
                    || std::fs::canonicalize(&f.path).is_ok_and(|real| real == f.path)
                        && !touches(&f.path, &deny)
            })
            .collect()
    }

    async fn grants_row(&self, id: &str) -> Result<GrantsRow, ApiError> {
        let key = id.to_owned();
        self.store
            .read(move |c| grants::get(c, &key))
            .await
            .map_err(store_err)?
            .ok_or_else(|| ApiError::new("not_found"))
    }

    pub async fn agent_grants_get(&self, id: &str) -> Result<GrantsView, ApiError> {
        let g = self.grants_row(id).await?;
        let isolation = oly_sandbox::isolation_status();
        Ok(GrantsView {
            agent_id: id.to_owned(),
            folders: g
                .folders
                .into_iter()
                .map(|f| FolderView {
                    exists: Path::new(&f.path).is_dir(),
                    path: tilde(&f.path),
                    read: f.read || f.write,
                    write: f.write,
                    origin: f.origin,
                })
                .collect(),
            exec_enabled: g.exec_enabled,
            exec_allow: g.exec_allow,
            confirm: g.confirm,
            rules: g.rules,
            exec_always_asks: exec_always_asks(&isolation),
            isolation,
        })
    }

    /// Canonical folder, refused when it is in a denied path or contains one
    /// (so never the home folder or `/`).
    pub(crate) fn check_folder(
        &self,
        f: &FolderInput,
        deny: &[PathBuf],
    ) -> Result<PathBuf, ApiError> {
        let pt = self.locale().starts_with("pt");
        let forbidden = |reason: &str| {
            ApiError::new("path_forbidden")
                .with_param("path", visible(&f.path))
                .with_param("reason", reason)
        };
        let raw = Path::new(f.path.trim());
        if !raw.is_absolute() {
            return Err(ApiError::new("invalid_params").with_param("field", "path"));
        }
        let real = std::fs::canonicalize(raw)
            .map_err(|_| ApiError::new("path_not_found").with_param("path", visible(&f.path)))?;
        if !real.is_dir() {
            return Err(ApiError::new("path_not_found").with_param("path", visible(&f.path)));
        }
        if touches(&real, deny) {
            return Err(forbidden(if pt {
                "contém dados do app ou credenciais"
            } else {
                "holds app data or credentials"
            }));
        }
        Ok(real)
    }

    /// Replaces the tab; widening asks the native dialog first.
    pub async fn agent_grants_put(
        &self,
        id: &str,
        input: GrantsInput,
    ) -> Result<GrantsView, ApiError> {
        let old = self.grants_row(id).await?;
        let deny = self.deny_list();
        let mut folders: Vec<FolderRow> = old
            .folders
            .iter()
            .filter(|f| f.origin == "default")
            .cloned()
            .collect();
        for f in &input.folders {
            let real = self.check_folder(f, &deny)?;
            let path = real.to_string_lossy().into_owned();
            if folders
                .iter()
                .any(|d| d.origin == "default" && d.path == path)
            {
                continue; // the default grant cannot be narrowed
            }
            match folders.iter_mut().find(|x| x.path == path) {
                // Same folder twice: the wider wins.
                Some(x) => {
                    x.read |= f.read || f.write;
                    x.write |= f.write;
                }
                None => folders.push(FolderRow {
                    path,
                    read: f.read || f.write,
                    write: f.write,
                    origin: "user".into(),
                }),
            }
        }
        let mut exec_allow = Vec::new();
        for p in &input.exec_allow {
            let p = p.split_whitespace().collect::<Vec<_>>().join(" ");
            if oly_policy::check_pattern(&p).is_err() {
                return Err(ApiError::new("pattern_too_broad").with_param("pattern", visible(&p)));
            }
            if !exec_allow.contains(&p) {
                exec_allow.push(p);
            }
        }
        let new = GrantsRow {
            folders,
            exec_enabled: input.exec_enabled,
            exec_allow,
            confirm: input.confirm,
            rules: old
                .rules
                .iter()
                .filter(|r| input.keep_rules.contains(&r.id))
                .cloned()
                .collect(),
        };
        let pt = self.locale().starts_with("pt");
        let always_asks = exec_always_asks(&oly_sandbox::isolation_status());
        let wider = widened(&old, &new, pt, always_asks);
        let log = self.audit_log()?;
        if !wider.is_empty() {
            let agent = self.agent_get(id).await?;
            let (title, intro) = if pt {
                (
                    "Ampliar permissões",
                    format!("O agente \"{}\" vai poder:", visible(&agent.name)),
                )
            } else {
                (
                    "Widen permissions",
                    format!("The agent \"{}\" will be able to:", visible(&agent.name)),
                )
            };
            let message = format!("{intro}\n\n• {}", wider.join("\n• "));
            if !self.host.confirm(title.into(), message).await? {
                return Err(ApiError::new("confirmation_cancelled"));
            }
        }
        let narrowed = old.folders.iter().any(|o| {
            new.folders
                .iter()
                .find(|n| n.path == o.path)
                .is_none_or(|n| (o.write && !n.write) || (o.read && !n.read))
        }) || old.rules.len() > new.rules.len()
            || old.exec_allow.iter().any(|p| !new.exec_allow.contains(p))
            || (old.exec_enabled && !new.exec_enabled);
        let access = |g: &GrantsRow| -> Vec<_> {
            g.folders
                .iter()
                .map(|f| (f.path.clone(), f.read, f.write))
                .collect()
        };
        let folders_changed = access(&old) != access(&new);
        let key = id.to_owned();
        let detail = json!({
            "folders": new.folders.iter().map(|f| (&f.path, f.read, f.write)).collect::<Vec<_>>(),
            "exec": new.exec_enabled,
            "exec_allow": new.exec_allow,
            "confirm": new.confirm,
            "rules": new.rules.len(),
        });
        let action = if !wider.is_empty() {
            Some("grants.widen")
        } else if narrowed || old.confirm != new.confirm {
            Some("grants.narrow")
        } else {
            None
        };
        self.store
            .write(move |tx| {
                if !grants::put(tx, &key, &new)? {
                    return Err(rusqlite::Error::QueryReturnedNoRows);
                }
                if let Some(action) = action {
                    let row =
                        crate::audit::owner(Some(&key), action, "permissions", &key, Some(detail));
                    log.append(tx, &row)?;
                }
                Ok(())
            })
            .await
            .map_err(store_err)?;
        if folders_changed {
            self.mcp().stop_agent(id, |_| false).await;
        }
        self.agent_grants_get(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{Icon, ProfileInput};
    use crate::fake::TestCore;
    use std::sync::atomic::Ordering;

    #[test]
    fn hidden_characters_become_visible() {
        assert_eq!(visible("a\u{202E}txt.exe"), "a⟨U+202E⟩txt.exe");
        assert_eq!(visible("rm\u{200B} -rf\n"), "rm⟨U+200B⟩ -rf⟨U+000A⟩");
        assert_eq!(visible("~/projetos/ação"), "~/projetos/ação");
    }

    async fn agent(t: &TestCore) -> String {
        let p = ProfileInput {
            name: "A".into(),
            role: None,
            description: None,
            icon: Icon::Emoji {
                value: "🦊".into()
            },
            model: None,
            reasoning: None,
            memory_budget_tokens: None,
        };
        t.core.agent_create(p).await.unwrap().id
    }

    fn input(folders: Vec<FolderInput>) -> GrantsInput {
        GrantsInput {
            folders,
            exec_enabled: false,
            exec_allow: vec![],
            confirm: ApprovalPolicy::default(),
            keep_rules: vec![],
        }
    }

    #[tokio::test]
    async fn widening_asks_narrowing_does_not_and_both_are_audited() {
        let t = TestCore::start().await;
        let c = &t.core;
        let id = agent(&t).await;
        let proj = t.dir.parent().unwrap().join(crate::new_id("proj"));
        std::fs::create_dir_all(&proj).unwrap();
        let folder = |write| FolderInput {
            path: proj.to_string_lossy().into(),
            read: true,
            write,
        };

        // The user cancels the native dialog: nothing changes.
        t.host.answer.store(false, Ordering::SeqCst);
        let r = c.agent_grants_put(&id, input(vec![folder(true)])).await;
        assert_eq!(r.unwrap_err().code, "confirmation_cancelled");
        assert_eq!(c.agent_grants_get(&id).await.unwrap().folders.len(), 1);
        let asked = t
            .host
            .confirmations
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap();
        assert!(asked.contains("Ler e alterar"), "{asked}");

        t.host.answer.store(true, Ordering::SeqCst);
        let g = c
            .agent_grants_put(&id, input(vec![folder(true)]))
            .await
            .unwrap();
        assert_eq!(g.folders.len(), 2);
        assert_eq!(g.folders[0].origin, "default");
        let asks = t.host.confirmations.lock().unwrap().len();
        // Narrowing (write off) needs no dialog.
        let g = c
            .agent_grants_put(&id, input(vec![folder(false)]))
            .await
            .unwrap();
        assert!(!g.folders[1].write);
        assert_eq!(t.host.confirmations.lock().unwrap().len(), asks);

        let (log, _) = c.audit_query(Default::default(), None, None).await.unwrap();
        let actions: Vec<_> = log.items.iter().map(|r| r.action.as_str()).collect();
        assert_eq!(&actions[..2], ["grants.narrow", "grants.widen"]);
        let _ = std::fs::remove_dir_all(&proj);
    }

    #[tokio::test]
    async fn forbidden_paths_and_broad_patterns_are_refused() {
        let t = TestCore::start().await;
        let c = &t.core;
        let id = agent(&t).await;
        let data = FolderInput {
            path: t.dir.to_string_lossy().into(),
            read: true,
            write: false,
        };
        assert_eq!(
            c.agent_grants_put(&id, input(vec![data]))
                .await
                .unwrap_err()
                .code,
            "path_forbidden"
        );
        let root = FolderInput {
            path: "/".into(),
            read: true,
            write: true,
        };
        assert_eq!(
            c.agent_grants_put(&id, input(vec![root]))
                .await
                .unwrap_err()
                .code,
            "path_forbidden"
        );
        // Read-only too: a command or an MCP server would read the denied paths in it.
        let root_ro = FolderInput {
            path: "/".into(),
            read: true,
            write: false,
        };
        assert_eq!(
            c.agent_grants_put(&id, input(vec![root_ro]))
                .await
                .unwrap_err()
                .code,
            "path_forbidden"
        );
        let inside = FolderInput {
            path: t.dir.join("agents").to_string_lossy().into(),
            read: true,
            write: false,
        };
        assert_eq!(
            c.agent_grants_put(&id, input(vec![inside]))
                .await
                .unwrap_err()
                .code,
            "path_forbidden"
        );
        let rel = FolderInput {
            path: "proj".into(),
            read: true,
            write: false,
        };
        assert_eq!(
            c.agent_grants_put(&id, input(vec![rel]))
                .await
                .unwrap_err()
                .code,
            "invalid_params"
        );
        let gone = FolderInput {
            path: "/no/such/folder/oly".into(),
            read: true,
            write: false,
        };
        assert_eq!(
            c.agent_grants_put(&id, input(vec![gone]))
                .await
                .unwrap_err()
                .code,
            "path_not_found"
        );
        for p in ["*", "bash -c", "python3", "rm -rf"] {
            let mut i = input(vec![]);
            i.exec_allow = vec![p.into()];
            assert_eq!(
                c.agent_grants_put(&id, i).await.unwrap_err().code,
                "pattern_too_broad",
                "{p}"
            );
        }
    }

    #[tokio::test]
    async fn the_dialog_text_escapes_hidden_characters() {
        let t = TestCore::start().await;
        let c = &t.core;
        let id = agent(&t).await;
        let odd = t
            .dir
            .parent()
            .unwrap()
            .join(format!("{}-\u{202E}gpj.exe", crate::new_id("x")));
        std::fs::create_dir_all(&odd).unwrap();
        let f = FolderInput {
            path: odd.to_string_lossy().into(),
            read: true,
            write: false,
        };
        c.agent_grants_put(&id, input(vec![f])).await.unwrap();
        let text = t
            .host
            .confirmations
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap();
        assert!(
            text.contains("⟨U+202E⟩") && !text.contains('\u{202E}'),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&odd);
    }
}
