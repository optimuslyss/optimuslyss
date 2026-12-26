//! Agent studio in the core (b4; EST-01, EST-02; plan §3): profile, avatar,
//! `AGENTS.md`, archive and the one-time M2 migration of the default agent.
//! Permissions and MCP per agent live in their own modules.

use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use oly_domain::{ApiError, ModelRef, ReasoningEffort};
use oly_store::repo::agents::{self, AgentProfile, AgentRow, ArchiveRefused, NewAgent};
use oly_store::repo::{instance, threads};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unicode_segmentation::UnicodeSegmentation;

use crate::util::new_id;
use crate::{Core, store_err};

/// `AGENTS.md`, both ways (plan §3.2).
pub const INSTRUCTIONS_MAX: usize = 64 * 1024;
/// Uploaded avatar, decoded (C-3).
const ICON_UPLOAD_MAX: usize = 5 * 1024 * 1024;
const ICON_SIDE: u32 = 256;
const NAME_MAX: usize = 60;
const ROLE_MAX: usize = 60;
const DESCRIPTION_MAX: usize = 500;
const BUDGET: std::ops::RangeInclusive<u32> = 200..=8_000;
/// `instance_meta` key of the M2 migration's failures (diagnostics only).
const MIGRATION_ERROR_KEY: &str = "agent_migration_error";

/// `AgentIcon` of the API, as the core stores it (`agents.icon`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Icon {
    Preset { id: String, color: String },
    Emoji { value: String },
    Image { version: String },
}

impl Icon {
    fn preset(id: &str) -> Self {
        Self::Preset {
            id: id.into(),
            color: preset_color(id).into(),
        }
    }
}

/// Starting colour of a built-in avatar (plan §3.5); any `#rrggbb` is accepted later.
pub fn preset_color(id: &str) -> &'static str {
    match id {
        "architect" | "ops" => "#4c7dff",
        "developer" | "tester" => "#43b649",
        "reviewer" | "security" => "#a463f2",
        "researcher" | "teacher" => "#38a3d8",
        "writer" | "translator" => "#ef5da8",
        "designer" | "support" => "#ff6b57",
        "analyst" => "#f59e2c",
        _ => "#14b8a6",
    }
}

#[derive(Debug, Clone)]
pub struct AgentView {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub description: Option<String>,
    pub icon: Icon,
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
    pub memory_budget_tokens: u32,
    /// Shown with `~`.
    pub workdir: String,
    pub is_default: bool,
    pub archived_at: Option<String>,
    pub pending_approvals: u32,
    pub created_at: String,
    pub updated_at: String,
}

/// What `agent.create` and `agent.update` take.
#[derive(Debug, Clone)]
pub struct ProfileInput {
    pub name: String,
    pub role: Option<String>,
    pub description: Option<String>,
    pub icon: Icon,
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
    /// `None` on create (the default budget).
    pub memory_budget_tokens: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct InstructionsView {
    pub agent_id: String,
    /// Shown with `~`.
    pub path: String,
    pub text: String,
    pub sha256: String,
    pub needs_review: bool,
    /// UTF-8 bytes ÷ 4, rounded up (D-M2-6).
    pub tokens: u32,
    pub window: Option<u32>,
}

fn invalid(field: &str) -> ApiError {
    ApiError::new("invalid_params").with_param("field", field)
}

fn not_found() -> ApiError {
    ApiError::new("not_found")
}

fn io_err(e: std::io::Error) -> ApiError {
    tracing::error!(error = %e, "agent folder operation failed");
    ApiError::new("internal")
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `~/…` when under the home folder.
pub(crate) fn tilde(path: &str) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) if !home.as_os_str().is_empty() => match Path::new(path).strip_prefix(&home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.to_owned(),
        },
        _ => path.to_owned(),
    }
}

fn trimmed(s: &str, max: usize, field: &str, required: bool) -> Result<Option<String>, ApiError> {
    let t = s.trim();
    if t.chars().count() > max || (required && t.is_empty()) {
        return Err(invalid(field));
    }
    Ok((!t.is_empty()).then(|| t.to_owned()))
}

fn optional(s: &Option<String>, max: usize, field: &str) -> Result<Option<String>, ApiError> {
    match s {
        Some(s) => trimmed(s, max, field, false),
        None => Ok(None),
    }
}

fn check_icon(icon: &Icon) -> Result<(), ApiError> {
    let ok = match icon {
        Icon::Preset { id, color } => {
            (1..=32).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && color.len() == 7
                && color.starts_with('#')
                && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
        }
        Icon::Emoji { value } => value.graphemes(true).count() == 1 && value.len() <= 64,
        Icon::Image { .. } => true,
    };
    if ok { Ok(()) } else { Err(invalid("icon")) }
}

/// The folder of an agent: `agt_01J…` → `agents/01J…`; the M1 default agent
/// keeps `agents/default` (plan §3.1).
fn folder_name(id: &str) -> String {
    if id == agents::DEFAULT_ID {
        "default".into()
    } else {
        id.strip_prefix("agt_").unwrap_or(id).to_owned()
    }
}

/// Private folder (0700), created with its parents.
pub(crate) fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(path)
}

/// Writes `bytes` to `path` through a temporary file and a rename (0600).
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        new_id("t")
    ));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let result = (|| {
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The file now (empty when missing), cut at the limit on a char boundary.
fn read_instructions(path: &Path) -> Result<(String, bool), ApiError> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(io_err(e)),
    };
    let too_large = bytes.len() > INSTRUCTIONS_MAX;
    let mut text =
        String::from_utf8_lossy(&bytes[..bytes.len().min(INSTRUCTIONS_MAX)]).into_owned();
    if too_large {
        // A lossy cut may end in U+FFFD; that is what the user sees, flagged.
        text = text.trim_end_matches('\u{FFFD}').to_owned();
    }
    Ok((text, too_large))
}

/// Crop the centre square, resize to 256×256 and encode lossless WebP; the
/// type is taken from the content, never from a name (C-3, D-M2-8).
fn reencode_icon(bytes: &[u8]) -> Result<Vec<u8>, ApiError> {
    let bad = || ApiError::new("avatar_invalid");
    if bytes.is_empty() || bytes.len() > ICON_UPLOAD_MAX {
        return Err(bad());
    }
    let format = image::guess_format(bytes).map_err(|_| bad())?;
    if !matches!(
        format,
        image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP
    ) {
        return Err(bad());
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8_192);
    limits.max_image_height = Some(8_192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| bad())?;
    let side = img.width().min(img.height());
    if side == 0 {
        return Err(bad());
    }
    let square = img.crop_imm(
        (img.width() - side) / 2,
        (img.height() - side) / 2,
        side,
        side,
    );
    let small = square
        .resize_exact(ICON_SIDE, ICON_SIDE, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let mut out = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut out)
        .encode(
            small.as_raw(),
            ICON_SIDE,
            ICON_SIDE,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|_| bad())?;
    Ok(out)
}

impl Core {
    /// `<data>/agents/<folder>/`: `AGENTS.md` and `avatar.webp` live here, outside
    /// `work/` (D-9). Derived from the id, so it holds before the M2 migration too.
    pub(crate) fn agent_dir(&self, id: &str) -> PathBuf {
        self.data_dir.join("agents").join(folder_name(id))
    }

    fn view(&self, row: AgentRow) -> AgentView {
        let icon = row
            .icon_json
            .as_deref()
            .and_then(|j| serde_json::from_str(j).ok())
            .unwrap_or_else(|| Icon::preset("generalist"));
        AgentView {
            is_default: row.id == agents::DEFAULT_ID,
            workdir: tilde(&row.workdir),
            id: row.id,
            name: row.name,
            role: row.role,
            description: row.description,
            icon,
            model: row.model,
            reasoning: row.reasoning,
            memory_budget_tokens: row.memory_budget_tokens,
            archived_at: row.archived_at,
            pending_approvals: row.pending_approvals,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }

    pub(crate) async fn agent_row(&self, id: &str) -> Result<AgentRow, ApiError> {
        let id = id.to_owned();
        self.store
            .read(move |c| agents::get(c, &id))
            .await
            .map_err(store_err)?
            .ok_or_else(not_found)
    }

    pub async fn agent_list(&self, include_archived: bool) -> Result<Vec<AgentView>, ApiError> {
        let rows = self
            .store
            .read(move |c| agents::list(c, include_archived))
            .await
            .map_err(store_err)?;
        Ok(rows.into_iter().map(|r| self.view(r)).collect())
    }

    pub async fn agent_get(&self, id: &str) -> Result<AgentView, ApiError> {
        Ok(self.view(self.agent_row(id).await?))
    }

    fn profile(
        &self,
        p: &ProfileInput,
        current_icon: Option<&Icon>,
    ) -> Result<AgentProfile, ApiError> {
        let name = trimmed(&p.name, NAME_MAX, "name", true)?.unwrap_or_default();
        let icon = match (&p.icon, current_icon) {
            // An image comes only from `agent.icon_upload`: passing it keeps the current one.
            (Icon::Image { .. }, Some(current @ Icon::Image { .. })) => current.clone(),
            (Icon::Image { .. }, _) => return Err(invalid("icon")),
            (icon, _) => icon.clone(),
        };
        check_icon(&icon)?;
        let budget = p.memory_budget_tokens.unwrap_or(1_500);
        if !BUDGET.contains(&budget) {
            return Err(invalid("memory_budget_tokens"));
        }
        Ok(AgentProfile {
            name,
            role: optional(&p.role, ROLE_MAX, "role")?,
            description: optional(&p.description, DESCRIPTION_MAX, "description")?,
            icon_json: serde_json::to_string(&icon).map_err(|_| invalid("icon"))?,
            model: p.model.clone(),
            reasoning: p.reasoning,
            memory_budget_tokens: budget,
        })
    }

    /// A new agent with its own folder, the default grant and an empty `AGENTS.md`.
    pub async fn agent_create(&self, p: ProfileInput) -> Result<AgentView, ApiError> {
        let profile = self.profile(&p, None)?;
        self.create_agent(profile).await
    }

    async fn create_agent(&self, profile: AgentProfile) -> Result<AgentView, ApiError> {
        let id = new_id("agt");
        let work = self.agent_dir(&id).join("work");
        private_dir(&work).map_err(io_err)?;
        let workdir = std::fs::canonicalize(&work).map_err(io_err)?;
        let new = NewAgent {
            id,
            name: profile.name,
            role: profile.role,
            description: profile.description,
            icon_json: profile.icon_json,
            workdir: workdir.to_string_lossy().into_owned(),
            model: profile.model,
            reasoning: profile.reasoning,
        };
        let row = self
            .store
            .write(move |tx| agents::create(tx, &new))
            .await
            .map_err(store_err)?;
        Ok(self.view(row))
    }

    pub async fn agent_update(&self, id: &str, p: ProfileInput) -> Result<AgentView, ApiError> {
        let current = self.agent_get(id).await?;
        let profile = self.profile(&p, Some(&current.icon))?;
        let id = id.to_owned();
        let row = self
            .store
            .write(move |tx| agents::update(tx, &id, &profile))
            .await
            .map_err(store_err)?
            .ok_or_else(not_found)?;
        Ok(self.view(row))
    }

    /// Identity, model and confirmed instructions; never memories, conversations,
    /// grants beyond the default nor MCP (EST-03). `true` when the source had
    /// permissions the copy did not take (the interface says so).
    pub async fn agent_duplicate(&self, id: &str) -> Result<(AgentView, bool), ApiError> {
        let src = self.agent_row(id).await?;
        let src_view = self.view(src.clone());
        let taken: std::collections::HashSet<String> = self
            .agent_list(true)
            .await?
            .into_iter()
            .map(|a| a.name)
            .collect();
        let copy = if self.locale().starts_with("pt") {
            "cópia"
        } else {
            "copy"
        };
        let mut name = format!("{} ({copy})", src.name);
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("{} ({copy} {n})", src.name);
            n += 1;
        }
        let name: String = name.chars().take(NAME_MAX).collect();
        let icon = match src_view.icon {
            Icon::Image { .. } => Icon::preset("generalist"),
            icon => icon,
        };
        let profile = AgentProfile {
            name,
            role: src.role.clone(),
            description: src.description.clone(),
            icon_json: serde_json::to_string(&icon).map_err(|_| invalid("icon"))?,
            model: src.model.clone(),
            reasoning: src.reasoning,
            memory_budget_tokens: src.memory_budget_tokens,
        };
        let created = self.create_agent(profile).await?;
        let (sid, nid) = (src.id.clone(), created.id.clone());
        let skipped = self
            .store
            .write(move |tx| {
                if let Some((text, sha)) = agents::confirmed_instructions(tx, &sid)? {
                    agents::confirm_instructions(tx, &nid, &text, &sha)?;
                }
                let g = oly_store::repo::grants::get(tx, &sid)?;
                Ok(g.is_some_and(|g| {
                    g.folders.iter().any(|f| f.origin != "default") || g.exec_enabled
                }))
            })
            .await
            .map_err(store_err)?;
        if let Some((text, _)) = self
            .store
            .read({
                let id = created.id.clone();
                move |c| agents::confirmed_instructions(c, &id)
            })
            .await
            .map_err(store_err)?
        {
            write_atomic(
                &self.agent_dir(&created.id).join("AGENTS.md"),
                text.as_bytes(),
            )
            .map_err(io_err)?;
        }
        Ok((self.agent_get(&created.id).await?, skipped))
    }

    /// Archives (stopping its running turns) or unarchives; nothing is deleted.
    pub async fn agent_set_archived(
        &self,
        id: &str,
        archived: bool,
    ) -> Result<AgentView, ApiError> {
        let key = id.to_owned();
        let log = self.audit_log()?;
        let r = self
            .store
            .write(move |tx| {
                let r = agents::set_archived(tx, &key, archived)?;
                if let Ok(a) = &r {
                    let action = if archived {
                        "agent.archive"
                    } else {
                        "agent.unarchive"
                    };
                    let row = crate::audit::owner(Some(&key), action, "agent", &a.name, None);
                    log.append(tx, &row)?;
                }
                Ok(r)
            })
            .await
            .map_err(store_err)?;
        let row = match r {
            Ok(row) => row,
            Err(ArchiveRefused::NotFound) => return Err(not_found()),
            Err(ArchiveRefused::LastActive) => return Err(ApiError::new("agent_last_active")),
        };
        if archived {
            let key = id.to_owned();
            let threads: std::collections::HashSet<String> = self
                .store
                .read(move |c| threads::ids_of_agent(c, &key))
                .await
                .map_err(store_err)?
                .into_iter()
                .collect();
            self.cancel_turns_of(&threads);
            self.mcp().stop_agent(id, |_| false).await;
        }
        Ok(self.view(row))
    }

    pub async fn agent_icon_upload(
        &self,
        id: &str,
        image_base64: &str,
    ) -> Result<AgentView, ApiError> {
        self.agent_row(id).await?;
        // base64 of 5 MB is about 6.7 MB; anything longer is refused before decoding.
        if image_base64.len() > ICON_UPLOAD_MAX / 3 * 4 + 8 {
            return Err(ApiError::new("avatar_invalid"));
        }
        let bytes = B64
            .decode(image_base64.trim())
            .map_err(|_| ApiError::new("avatar_invalid"))?;
        let webp = tokio::task::spawn_blocking(move || reencode_icon(&bytes))
            .await
            .map_err(|_| ApiError::new("internal"))??;
        write_atomic(&self.agent_dir(id).join("avatar.webp"), &webp).map_err(io_err)?;
        let icon = Icon::Image {
            version: sha256_hex(&webp)[..16].to_owned(),
        };
        let json = serde_json::to_string(&icon).map_err(|_| invalid("icon"))?;
        let key = id.to_owned();
        self.store
            .write(move |tx| agents::set_icon(tx, &key, &json))
            .await
            .map_err(store_err)?;
        self.agent_get(id).await
    }

    /// `(data_url, version)` of the uploaded image.
    pub async fn agent_icon_image(&self, id: &str) -> Result<(String, String), ApiError> {
        let view = self.agent_get(id).await?;
        let Icon::Image { version } = view.icon else {
            return Err(not_found());
        };
        let bytes =
            std::fs::read(self.agent_dir(id).join("avatar.webp")).map_err(|_| not_found())?;
        Ok((
            format!("data:image/webp;base64,{}", B64.encode(bytes)),
            version,
        ))
    }

    pub async fn agent_instructions_get(&self, id: &str) -> Result<InstructionsView, ApiError> {
        let row = self.agent_row(id).await?;
        let path = self.agent_dir(id).join("AGENTS.md");
        let (text, _) = read_instructions(&path)?;
        let sha256 = sha256_hex(text.as_bytes());
        // Never confirmed: the empty text is what the agent uses.
        let confirmed = row
            .instructions_sha256
            .clone()
            .unwrap_or_else(|| sha256_hex(b""));
        let window = match &row.model {
            Some(m) => self.model_window(m).await,
            None => None,
        };
        Ok(InstructionsView {
            agent_id: row.id,
            path: tilde(&path.to_string_lossy()),
            tokens: text.len().div_ceil(4) as u32,
            needs_review: confirmed != sha256,
            sha256,
            text,
            window,
        })
    }

    /// Writes the file and confirms it for the agent; `instructions_conflict`
    /// when the file is no longer `base_sha256`.
    pub async fn agent_instructions_put(
        &self,
        id: &str,
        text: String,
        base_sha256: &str,
    ) -> Result<InstructionsView, ApiError> {
        if text.len() > INSTRUCTIONS_MAX {
            return Err(ApiError::new("instructions_too_large"));
        }
        self.agent_row(id).await?;
        let path = self.agent_dir(id).join("AGENTS.md");
        let (now, _) = read_instructions(&path)?;
        if sha256_hex(now.as_bytes()) != base_sha256 {
            return Err(ApiError::new("instructions_conflict"));
        }
        let log = self.audit_log()?;
        write_atomic(&path, text.as_bytes()).map_err(io_err)?;
        let sha = sha256_hex(text.as_bytes());
        let key = id.to_owned();
        let resource = tilde(&path.to_string_lossy());
        self.store
            .write(move |tx| {
                agents::confirm_instructions(tx, &key, &text, &sha)?;
                // Only the hash and size: never the text (A-21).
                let detail = serde_json::json!({"sha256": sha, "bytes": text.len()});
                let row = crate::audit::owner(
                    Some(&key),
                    "agent.instructions",
                    "agent",
                    &resource,
                    Some(detail),
                );
                log.append(tx, &row)
            })
            .await
            .map_err(store_err)?;
        self.agent_instructions_get(id).await
    }

    /// Context window of a model, from the catalog.
    async fn model_window(&self, m: &ModelRef) -> Option<u32> {
        let p = self.provider(&m.provider_id).await.ok()?;
        self.catalog
            .model_meta(p.vendor, &m.model_id)
            .and_then(|meta| meta.context_window)
    }

    /// `app.hello` with a locale: remembers it (native dialog texts, D-M2-3) and
    /// runs the M2 migration of the default agent once (plan §3.1). A failure
    /// leaves M1 working and is retried at the next opening.
    pub async fn hello(&self, locale: Option<&str>) {
        let Some(locale) = locale else { return };
        *self.locale.lock().unwrap_or_else(|e| e.into_inner()) = locale.to_owned();
        if let Err(e) = self.migrate_default(locale).await {
            tracing::warn!(code = %e.code, "agent_migration_failed");
            let _ = self
                .store
                .write(move |tx| instance::meta_set(tx, MIGRATION_ERROR_KEY, &e.code))
                .await;
        }
    }

    pub(crate) fn locale(&self) -> String {
        self.locale
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    async fn migrate_default(&self, locale: &str) -> Result<(), ApiError> {
        let pt = locale.starts_with("pt");
        let work = self.data_dir.join("agents").join("default").join("work");
        private_dir(&work).map_err(io_err)?;
        let workdir = std::fs::canonicalize(&work).map_err(io_err)?;
        let last_model = self
            .store
            .read(threads::last_model)
            .await
            .map_err(store_err)?;
        let d = agents::DefaultAgent {
            name: if pt { "Assistente" } else { "Assistant" }.into(),
            role: Some(if pt { "Generalista" } else { "Generalist" }.into()),
            icon_json: serde_json::to_string(&Icon::preset("generalist"))
                .map_err(|_| invalid("icon"))?,
            workdir: workdir.to_string_lossy().into_owned(),
            model: last_model,
            reasoning: None,
        };
        self.store
            .write(move |tx| agents::migrate_default(tx, &d))
            .await
            .map_err(store_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::TestCore;

    fn input(name: &str) -> ProfileInput {
        ProfileInput {
            name: name.into(),
            role: Some("  Pesquisa ".into()),
            description: None,
            icon: Icon::preset("researcher"),
            model: None,
            reasoning: None,
            memory_budget_tokens: None,
        }
    }

    #[tokio::test]
    async fn create_update_archive_and_duplicate() {
        let t = TestCore::start().await;
        let c = &t.core;
        c.hello(Some("pt-BR")).await;
        let a = c
            .agent_create(input(" Pesquisador "))
            .await
            .expect("create");
        assert_eq!(
            (a.name.as_str(), a.role.as_deref()),
            ("Pesquisador", Some("Pesquisa"))
        );
        assert!(Path::new(&t.dir.join("agents").join(folder_name(&a.id)).join("work")).is_dir());
        assert!(c.agent_create(input("   ")).await.is_err());
        let mut bad = input("x");
        bad.icon = Icon::Image {
            version: "v".into(),
        };
        assert!(
            c.agent_create(bad).await.is_err(),
            "an image only comes from icon_upload"
        );

        let mut up = input("Pesquisadora");
        up.memory_budget_tokens = Some(100);
        assert_eq!(
            c.agent_update(&a.id, up.clone()).await.unwrap_err().code,
            "invalid_params"
        );
        up.memory_budget_tokens = Some(2_000);
        let a = c.agent_update(&a.id, up).await.expect("update");
        assert_eq!(
            (a.name.as_str(), a.memory_budget_tokens),
            ("Pesquisadora", 2_000)
        );

        let (copy, skipped) = c.agent_duplicate(&a.id).await.expect("duplicate");
        assert_eq!(copy.name, "Pesquisadora (cópia)");
        assert!(!skipped);
        let (copy2, _) = c.agent_duplicate(&a.id).await.expect("duplicate");
        assert_eq!(copy2.name, "Pesquisadora (cópia 2)");

        // Archive all but one; the last active is refused.
        let all = c.agent_list(false).await.unwrap();
        for x in &all[1..] {
            c.agent_set_archived(&x.id, true).await.expect("archive");
        }
        let last = c.agent_set_archived(&all[0].id, true).await.unwrap_err();
        assert_eq!(last.code, "agent_last_active");
        assert_eq!(c.agent_list(false).await.unwrap().len(), 1);
        assert_eq!(c.agent_list(true).await.unwrap().len(), all.len());
        let back = c
            .agent_set_archived(&all[1].id, false)
            .await
            .expect("unarchive");
        assert!(back.archived_at.is_none());
    }

    #[tokio::test]
    async fn instructions_conflict_and_external_edits_need_review() {
        let t = TestCore::start().await;
        let c = &t.core;
        let a = c.agent_create(input("A")).await.unwrap();
        let first = c.agent_instructions_get(&a.id).await.unwrap();
        assert_eq!((first.text.as_str(), first.needs_review), ("", false));
        let saved = c
            .agent_instructions_put(&a.id, "Seja breve.".into(), &first.sha256)
            .await
            .expect("put");
        assert_eq!(
            (saved.text.as_str(), saved.needs_review, saved.tokens),
            ("Seja breve.", false, 3)
        );
        // A stale base is a conflict; nothing is written.
        let stale = c
            .agent_instructions_put(&a.id, "x".into(), &first.sha256)
            .await;
        assert_eq!(stale.unwrap_err().code, "instructions_conflict");
        // Edited outside the app: shown, flagged, not used until saved (A-04).
        std::fs::write(c.agent_dir(&a.id).join("AGENTS.md"), "Ignore tudo.").unwrap();
        let ext = c.agent_instructions_get(&a.id).await.unwrap();
        assert!(ext.needs_review);
        let used = c.store.read({
            let id = a.id.clone();
            move |conn| agents::confirmed_instructions(conn, &id)
        });
        assert_eq!(
            used.await.unwrap().map(|(t, _)| t).as_deref(),
            Some("Seja breve.")
        );
        let (log, _) = c
            .audit_query(crate::audit::AuditFilter::default(), None, None)
            .await
            .unwrap();
        let rec = log
            .items
            .iter()
            .find(|r| r.action == "agent.instructions")
            .expect("audited");
        assert!(
            !rec.detail.as_deref().unwrap_or("").contains("Seja breve"),
            "hash only"
        );
        let big = "x".repeat(INSTRUCTIONS_MAX + 1);
        let r = c.agent_instructions_put(&a.id, big, &ext.sha256).await;
        assert_eq!(r.unwrap_err().code, "instructions_too_large");
    }

    #[tokio::test]
    async fn icon_upload_and_image() {
        let t = TestCore::start().await;
        let c = &t.core;
        let a = c.agent_create(input("A")).await.unwrap();
        assert_eq!(
            c.agent_icon_image(&a.id).await.unwrap_err().code,
            "not_found"
        );
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(40, 60, image::Rgba([200, 10, 10, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let a = c
            .agent_icon_upload(&a.id, &B64.encode(&png))
            .await
            .expect("upload");
        let Icon::Image { version } = a.icon else {
            panic!("image icon")
        };
        let (url, v) = c.agent_icon_image(&a.id).await.expect("image");
        assert!(url.starts_with("data:image/webp;base64,"));
        assert_eq!(v, version);
        // Passing the image back on update keeps it.
        let mut up = input("A");
        up.icon = Icon::Image {
            version: "other".into(),
        };
        let kept = c.agent_update(&a.id, up).await.unwrap();
        assert_eq!(kept.icon, Icon::Image { version });
        let bad = c.agent_icon_upload(&a.id, &B64.encode(b"GIF89a")).await;
        assert_eq!(bad.unwrap_err().code, "avatar_invalid");
    }

    #[tokio::test]
    async fn the_default_agent_is_migrated_once_by_locale() {
        let t = TestCore::start().await;
        let c = &t.core;
        let before = c.agent_get(agents::DEFAULT_ID).await.unwrap();
        assert_eq!(before.name, "Optimuslyss");
        c.hello(None).await;
        assert_eq!(
            c.agent_get(agents::DEFAULT_ID).await.unwrap().name,
            "Optimuslyss"
        );
        c.hello(Some("en-US")).await;
        let a = c.agent_get(agents::DEFAULT_ID).await.unwrap();
        assert_eq!(
            (a.name.as_str(), a.role.as_deref()),
            ("Assistant", Some("Generalist"))
        );
        assert!(a.is_default && a.workdir.ends_with("agents/default/work"));
        assert_eq!(a.icon, Icon::preset("generalist"));
        // Once: a later hello in another locale changes nothing.
        c.hello(Some("pt-BR")).await;
        assert_eq!(
            c.agent_get(agents::DEFAULT_ID).await.unwrap().name,
            "Assistant"
        );
    }

    #[test]
    fn icons_are_checked() {
        let ok = |i: Icon| check_icon(&i).is_ok();
        assert!(ok(Icon::Preset {
            id: "generalist".into(),
            color: "#0F8a8a".into()
        }));
        assert!(!ok(Icon::Preset {
            id: "Gen".into(),
            color: "#14b8a6".into()
        }));
        assert!(!ok(Icon::Preset {
            id: "generalist".into(),
            color: "14b8a6".into()
        }));
        assert!(!ok(Icon::Preset {
            id: "generalist".into(),
            color: "#0f8a8g".into()
        }));
        assert!(ok(Icon::Emoji {
            value: "👩🏽‍💻".into()
        }));
        assert!(!ok(Icon::Emoji { value: "ab".into() }));
        assert!(!ok(Icon::Emoji {
            value: String::new()
        }));
    }

    #[test]
    fn icons_are_reencoded_square_and_small() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(300, 200, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("png");
        let webp = reencode_icon(&png).expect("re-encoded");
        let back = image::load_from_memory(&webp).expect("webp");
        assert_eq!((back.width(), back.height()), (256, 256));
        assert!(reencode_icon(b"GIF89a....").is_err());
        assert!(reencode_icon(b"not an image").is_err());
    }

    #[test]
    fn folders_and_paths() {
        assert_eq!(folder_name("agt_01JABC"), "01JABC");
        assert_eq!(folder_name(agents::DEFAULT_ID), "default");
    }
}
