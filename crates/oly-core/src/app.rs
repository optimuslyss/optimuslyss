//! App-wide M2 commands of the core: `settings.*`, `app.pick_folder`,
//! `app.reveal_folder` (plan §2).

use std::path::PathBuf;

use oly_domain::{ApiError, ModelRef};
use oly_store::repo::{agents, grants, settings};

use crate::{Core, store_err};

const UTILITY_MODEL: &str = "utility_model";
const AUDIT_RETENTION: &str = "audit_retention_days";
pub const AUDIT_RETENTION_DEFAULT: u32 = 180;
const RETENTION: std::ops::RangeInclusive<u32> = 30..=365;
const CLI_SLOTS: &str = "cli_slots";
/// Agents running at once on one subscription (HUB-06, SRS §8.3).
pub const CLI_SLOTS_DEFAULT: u32 = 2;
const SLOTS: std::ops::RangeInclusive<u32> = 1..=8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSettings {
    pub utility_model: Option<ModelRef>,
    pub audit_retention_days: u32,
    /// Per subscription, 1 to 8 (M3).
    pub cli_slots: u32,
}

fn invalid(field: &str) -> ApiError {
    ApiError::new("invalid_params").with_param("field", field)
}

impl Core {
    pub async fn settings_get(&self) -> Result<AppSettings, ApiError> {
        self.store
            .read(|c| {
                Ok(AppSettings {
                    utility_model: settings::get::<Option<ModelRef>>(c, UTILITY_MODEL)?.flatten(),
                    audit_retention_days: settings::get(c, AUDIT_RETENTION)?
                        .unwrap_or(AUDIT_RETENTION_DEFAULT),
                    cli_slots: settings::get(c, CLI_SLOTS)?.unwrap_or(CLI_SLOTS_DEFAULT),
                })
            })
            .await
            .map_err(store_err)
    }

    /// The whole object; the utility model must be a provider that exists
    /// (API or local: no CLI, C-25).
    pub async fn settings_update(&self, s: AppSettings) -> Result<AppSettings, ApiError> {
        if !RETENTION.contains(&s.audit_retention_days) {
            return Err(invalid("audit_retention_days"));
        }
        if !SLOTS.contains(&s.cli_slots) {
            return Err(invalid("cli_slots"));
        }
        if let Some(m) = &s.utility_model {
            let p = self
                .provider(&m.provider_id)
                .await
                .map_err(|_| invalid("utility_model"))?;
            // Never a CLI: no path may use one as a completion function (§8.1, rule 5).
            if p.kind == oly_domain::ProviderKind::Cli {
                return Err(invalid("utility_model"));
            }
        }
        let saved = s.clone();
        self.store
            .write(move |tx| {
                settings::set(tx, UTILITY_MODEL, &saved.utility_model)?;
                settings::set(tx, AUDIT_RETENTION, &saved.audit_retention_days)?;
                settings::set(tx, CLI_SLOTS, &saved.cli_slots)
            })
            .await
            .map_err(store_err)?;
        Ok(s)
    }

    /// The host's folder picker; `None` when the user closed it.
    pub async fn pick_folder(&self) -> Result<Option<String>, ApiError> {
        Ok(self
            .host
            .pick_folder()
            .await?
            .map(|p| p.to_string_lossy().into_owned()))
    }

    /// Opens a folder in the file manager: only an agent's own folders or a
    /// folder granted to an agent, and never a file (opening one could run it).
    pub async fn reveal_folder(&self, path: &str) -> Result<(), ApiError> {
        let forbidden = || ApiError::new("path_forbidden");
        let real = std::fs::canonicalize(path).map_err(|_| forbidden())?;
        if !real.is_dir() {
            return Err(forbidden());
        }
        let ids: Vec<String> = self
            .store
            .read(|c| Ok(agents::list(c, true)?.into_iter().map(|a| a.id).collect()))
            .await
            .map_err(store_err)?;
        let mut allowed: Vec<PathBuf> = Vec::new();
        for id in ids {
            allowed.push(self.agent_dir(&id));
            let key = id.clone();
            if let Some(g) = self
                .store
                .read(move |c| grants::get(c, &key))
                .await
                .map_err(store_err)?
            {
                allowed.extend(g.folders.into_iter().map(|f| PathBuf::from(f.path)));
            }
        }
        let ok = allowed
            .iter()
            .filter_map(|p| std::fs::canonicalize(p).ok())
            .any(|p| p == real);
        if !ok {
            return Err(forbidden());
        }
        self.host.reveal_folder(&real)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::TestCore;

    #[tokio::test]
    async fn settings_round_trip_and_limits() {
        let t = TestCore::start().await;
        let c = &t.core;
        let s = c.settings_get().await.unwrap();
        assert_eq!(
            s,
            AppSettings {
                utility_model: None,
                audit_retention_days: 180,
                cli_slots: 2,
            }
        );
        let bad = AppSettings {
            utility_model: None,
            audit_retention_days: 10,
            cli_slots: 2,
        };
        assert!(c.settings_update(bad).await.is_err());
        let ghost = AppSettings {
            utility_model: Some(ModelRef {
                provider_id: "prv_none".into(),
                model_id: "m".into(),
            }),
            audit_retention_days: 90,
            cli_slots: 2,
        };
        assert!(c.settings_update(ghost).await.is_err());
        let too_many = AppSettings {
            utility_model: None,
            audit_retention_days: 90,
            cli_slots: 9,
        };
        assert!(c.settings_update(too_many).await.is_err());
        let ok = AppSettings {
            utility_model: None,
            audit_retention_days: 90,
            cli_slots: 3,
        };
        c.settings_update(ok.clone()).await.unwrap();
        assert_eq!(c.settings_get().await.unwrap(), ok);
    }

    #[tokio::test]
    async fn reveal_only_agent_folders() {
        let t = TestCore::start().await;
        let c = &t.core;
        c.hello(Some("pt-BR")).await;
        let work = t.dir.join("agents/default/work");
        // FakeHost has no file manager: reaching it means the path was accepted.
        assert_eq!(
            c.reveal_folder(&work.to_string_lossy())
                .await
                .unwrap_err()
                .code,
            "dialog_unavailable"
        );
        let other = t.dir.clone();
        assert_eq!(
            c.reveal_folder(&other.to_string_lossy())
                .await
                .unwrap_err()
                .code,
            "path_forbidden"
        );
        assert_eq!(
            c.reveal_folder("/etc").await.unwrap_err().code,
            "path_forbidden"
        );
    }
}
