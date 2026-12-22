//! Agent studio: identity, instructions, permissions, MCP per agent
//! (EST-01, EST-02, EST-04, EST-05; M2 plan §2). Bodies arrive with the M2 slices.

use oly_domain::policy::{ApprovalAction, ApprovalPolicy, IsolationStatus};
use oly_domain::{ModelRef, ReasoningEffort};
use serde::{Deserialize, Serialize};
use specta::Type;

use oly_core::agents::{AgentView, Icon, InstructionsView, ProfileInput};
use oly_core::grants::{FolderInput, GrantsInput, GrantsView};

use crate::{ApiError, CallContext};

/// Commands of this module still answering `not_implemented` (the slice that
/// builds one deletes its line; `tests.rs` checks every other command has a body).
#[cfg(test)]
pub(crate) const PENDING: &[&str] = &["agent.mcp_get", "agent.mcp_set"];

/// Agent icon (EST-01, design C-3). `image` is set only by `agent.icon_upload`;
/// passing it to `agent.update` keeps the current image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentIcon {
    /// One of the built-in avatars in `web/public/avatars/<id>.webp`
    /// (`^[a-z0-9-]{1,32}$`; the list lives in the interface): a white figure on
    /// a transparent background that the interface multiplies by `color`.
    /// `color` is any `#rrggbb` the user picks (full colour picker); the core
    /// checks only the format (`invalid_params`). New agents start with the
    /// colour suggested for the avatar (`docs/arquitetura/m2-plano.md` §3.5).
    Preset { id: String, color: String },
    /// Exactly one grapheme; no colour.
    Emoji { value: String },
    /// Uploaded image, re-encoded by the core; `version` changes with each upload
    /// (cache key for `agent.icon_image`). No colour.
    Image { version: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Agent {
    pub id: String,
    /// 1 to 60 characters after trimming; may repeat another agent's name.
    pub name: String,
    /// Free text, at most 60 characters.
    pub role: Option<String>,
    /// At most 500 characters.
    pub description: Option<String>,
    pub icon: AgentIcon,
    /// Default model of new conversations; `None` until the user picks one.
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
    /// Token budget of the core memories (200 to 8,000; default 1,500, SRS §10.1).
    pub memory_budget_tokens: u32,
    /// Work folder (`<data>/agents/<id>/work/`), shown with `~`. `AGENTS.md`
    /// sits one level up, outside the agent's writable area (D-9).
    pub workdir: String,
    /// The M1 default agent ("Assistente" after the M2 migration).
    pub is_default: bool,
    /// Archived agents receive no messages; nothing of theirs is deleted.
    pub archived_at: Option<String>,
    /// A turn of this agent waits for an approval (dot in the list).
    pub pending_approvals: u32,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentListParams {
    /// Also return archived agents (the "Arquivados" footer).
    pub include_archived: bool,
}

/// No pagination: one person has tens of agents, not thousands.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentList {
    pub agents: Vec<Agent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentRef {
    pub agent_id: String,
}

/// A new agent sees only its own work folder, runs no command and uses no MCP
/// server (SRS §11.3); it starts with an empty `AGENTS.md`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentCreateParams {
    pub name: String,
    pub role: Option<String>,
    pub description: Option<String>,
    /// `preset` or `emoji`; an image is uploaded after creation.
    pub icon: AgentIcon,
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
}

/// Whole profile, as the Profile tab saves it.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentUpdateParams {
    pub agent_id: String,
    pub name: String,
    pub role: Option<String>,
    pub description: Option<String>,
    pub icon: AgentIcon,
    pub model: Option<ModelRef>,
    pub reasoning: Option<ReasoningEffort>,
    pub memory_budget_tokens: u32,
}

/// `agent.duplicate` copies identity, model, instructions, approval rules and
/// MCP servers; never memories nor conversations (EST-03). Grants beyond the
/// default need the native confirmation; if the user cancels it, the copy keeps
/// only its own folder and `grants_skipped` is `true`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentDuplicated {
    pub agent: Agent,
    pub grants_skipped: bool,
}

/// PNG, JPEG or WebP, at most 5 MB decoded, type checked by content. The core
/// crops the centre square, resizes to 256×256 and stores lossless WebP without
/// metadata. The interface may downscale to 512 px first.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentIconUploadParams {
    pub agent_id: String,
    /// Standard base64, no `data:` prefix.
    pub image_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentIconImage {
    /// `data:image/webp;base64,…`
    pub data_url: String,
    pub version: String,
}

/// `AGENTS.md` (EST-02, ADR-06, D-9). The file is the source of truth the user
/// edits; the agent uses the last version confirmed in the app, so an edit made
/// outside the app only reaches the agent after the user saves it here (A-04).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct Instructions {
    pub agent_id: String,
    /// `<data>/agents/<id>/AGENTS.md`, shown with `~`.
    pub path: String,
    /// The file as it is on disk now (empty if it does not exist).
    pub text: String,
    /// SHA-256 (hex) of `text`; pass it back as `base_sha256`.
    pub sha256: String,
    /// The text the agent uses differs from the file: it changed outside the app
    /// and waits for review (show the file text and ask the user to save it).
    pub needs_review: bool,
    /// Estimate (UTF-8 bytes ÷ 4): no tokenizer in the app (plan D-M2-6).
    pub tokens: u32,
    pub tokens_exact: bool,
    /// Context window of the agent's default model, when known.
    pub window: Option<u32>,
}

/// At most 64 KiB (`instructions_too_large`). Writes the file atomically and
/// confirms it for the agent. `instructions_conflict` when the file on disk is
/// no longer `base_sha256` (the error carries no text: call `get` again).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct InstructionsPutParams {
    pub agent_id: String,
    pub text: String,
    pub base_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum GrantOrigin {
    /// The agent's work folder: read and write, cannot be removed.
    Default,
    /// From a project (M3).
    Project,
    User,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct FolderGrant {
    /// Canonical absolute path, shown with `~`. The most specific folder wins.
    pub path: String,
    pub read: bool,
    /// Implies `read`.
    pub write: bool,
    pub origin: GrantOrigin,
    /// `false`: the folder is gone ("não encontrada").
    pub exists: bool,
}

/// "Pode rodar comandos no terminal" and "Rodar sem perguntar" (design 5.7.2).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ExecGrant {
    pub enabled: bool,
    /// `argv` prefixes matched word by word (`git status` matches `git status -s`,
    /// not `git push`). Empty, `*`, interpreters and trampolines are refused
    /// with `pattern_too_broad` (A-12).
    pub allow: Vec<String>,
}

/// A rule saved by "Sempre" on an approval card: no question for `action` within `scope`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ApprovalRule {
    pub id: String,
    pub action: ApprovalAction,
    /// Folder, command prefix or `mcp:<server>/<tool>`.
    pub scope: String,
    pub created_at: String,
}

/// Permissions tab (EST-04, design C-11). Checked by the core on every tool
/// call; no tool of the agent can change them (SRS §11.3).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentGrants {
    pub agent_id: String,
    /// The default grant first.
    pub folders: Vec<FolderGrant>,
    pub exec: ExecGrant,
    pub confirm: ApprovalPolicy,
    pub rules: Vec<ApprovalRule>,
    /// What `shell_run` and MCP stdio processes get on this machine.
    pub isolation: IsolationStatus,
    /// Every command asks, whatever `confirm` and `exec.allow` say: Windows
    /// (D-7) or Linux without Landlock (A-08.6). Turning exec on there takes the
    /// extra confirmation of ADR-07.
    pub exec_always_asks: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct FolderGrantInput {
    /// Absolute path; the core canonicalises it and refuses the deny list
    /// (`path_forbidden` with `params.reason`), any folder that contains
    /// a denied path (so the home folder and `/` too).
    pub path: String,
    pub read: bool,
    pub write: bool,
}

/// The whole tab. Narrowing applies at once; widening (a new folder, `write`,
/// exec on, a new pattern, a confirmation turned off) opens the native dialog
/// with the text built by the core, and cancelling it is `confirmation_cancelled`
/// with nothing changed. The default grant cannot be removed or narrowed.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GrantsPutParams {
    pub agent_id: String,
    pub folders: Vec<FolderGrantInput>,
    pub exec: ExecGrant,
    pub confirm: ApprovalPolicy,
    /// Ids of the "Sempre" rules to keep; rules are only created by `approval.decide`.
    pub keep_rules: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentMcpTool {
    pub name: String,
    pub allowed: bool,
    /// Marked read-only by the user: the only mark that spares a call from the
    /// approval in a tainted turn (A-16: server annotations are not trusted).
    pub read_only: bool,
    /// Its definition changed since it was allowed (A-16): off until the user
    /// sees the change and allows it again.
    pub changed: bool,
    /// When `changed` and still listed: the lines of the definition that differ
    /// from the one allowed (`- ` out, `+ ` in). Untrusted text; show as plain text.
    pub change: Option<String>,
    /// Pinned definition hash (`McpTool.sha256` of the allowed version).
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentMcpServer {
    pub server_id: String,
    /// `None`: the server was never listed; every tool is allowed and pinned on
    /// first listing.
    pub tools: Option<Vec<AgentMcpTool>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentMcp {
    pub agent_id: String,
    pub servers: Vec<AgentMcpServer>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentMcpToolInput {
    pub name: String,
    pub allowed: bool,
    pub read_only: bool,
    /// `McpTool.sha256` of the definition the user saw when allowing it. The
    /// core pins it; if the current definition differs, `mcp_tool_changed` and
    /// nothing changes; the pinned hash of a tool already allowed keeps that
    /// choice as it is. Later a different definition turns the tool off until
    /// it is allowed again (A-16).
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentMcpServerInput {
    pub server_id: String,
    pub tools: Option<Vec<AgentMcpToolInput>>,
}

/// Whole MCP tab of the agent. A new server, a newly allowed tool or a new
/// read-only mark is widening: native dialog (A-14), else `confirmation_cancelled`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AgentMcpSetParams {
    pub agent_id: String,
    pub servers: Vec<AgentMcpServerInput>,
}

/// `agent.list`.
pub async fn agent_list(ctx: &CallContext, p: AgentListParams) -> Result<AgentList, ApiError> {
    let agents = ctx.core.agent_list(p.include_archived).await?;
    Ok(AgentList {
        agents: agents.into_iter().map(agent).collect(),
    })
}

/// `agent.get`.
pub async fn agent_get(ctx: &CallContext, p: AgentRef) -> Result<Agent, ApiError> {
    ctx.core.agent_get(&p.agent_id).await.map(agent)
}

/// `agent.create`.
pub async fn agent_create(ctx: &CallContext, p: AgentCreateParams) -> Result<Agent, ApiError> {
    let input = ProfileInput {
        name: p.name,
        role: p.role,
        description: p.description,
        icon: icon_in(p.icon),
        model: p.model,
        reasoning: p.reasoning,
        memory_budget_tokens: None,
    };
    ctx.core.agent_create(input).await.map(agent)
}

/// `agent.update`.
pub async fn agent_update(ctx: &CallContext, p: AgentUpdateParams) -> Result<Agent, ApiError> {
    let input = ProfileInput {
        name: p.name,
        role: p.role,
        description: p.description,
        icon: icon_in(p.icon),
        model: p.model,
        reasoning: p.reasoning,
        memory_budget_tokens: Some(p.memory_budget_tokens),
    };
    ctx.core.agent_update(&p.agent_id, input).await.map(agent)
}

/// `agent.duplicate`.
pub async fn agent_duplicate(ctx: &CallContext, p: AgentRef) -> Result<AgentDuplicated, ApiError> {
    let (a, grants_skipped) = ctx.core.agent_duplicate(&p.agent_id).await?;
    Ok(AgentDuplicated {
        agent: agent(a),
        grants_skipped,
    })
}

/// `agent.archive`: stops its running turn; `agent_last_active` for the last
/// active agent. Nothing is deleted (deleting for good comes with `instance.wipe`, M8).
pub async fn agent_archive(ctx: &CallContext, p: AgentRef) -> Result<Agent, ApiError> {
    ctx.core
        .agent_set_archived(&p.agent_id, true)
        .await
        .map(agent)
}

/// `agent.unarchive`.
pub async fn agent_unarchive(ctx: &CallContext, p: AgentRef) -> Result<Agent, ApiError> {
    ctx.core
        .agent_set_archived(&p.agent_id, false)
        .await
        .map(agent)
}

/// `agent.icon_upload`: `avatar_invalid` for a bad type, size or image.
pub async fn agent_icon_upload(
    ctx: &CallContext,
    p: AgentIconUploadParams,
) -> Result<Agent, ApiError> {
    ctx.core
        .agent_icon_upload(&p.agent_id, &p.image_base64)
        .await
        .map(agent)
}

/// `agent.icon_image`: the uploaded image; `not_found` without one.
pub async fn agent_icon_image(ctx: &CallContext, p: AgentRef) -> Result<AgentIconImage, ApiError> {
    let (data_url, version) = ctx.core.agent_icon_image(&p.agent_id).await?;
    Ok(AgentIconImage { data_url, version })
}

/// `agent.instructions_get`.
pub async fn agent_instructions_get(
    ctx: &CallContext,
    p: AgentRef,
) -> Result<Instructions, ApiError> {
    ctx.core
        .agent_instructions_get(&p.agent_id)
        .await
        .map(instructions)
}

/// `agent.instructions_put`.
pub async fn agent_instructions_put(
    ctx: &CallContext,
    p: InstructionsPutParams,
) -> Result<Instructions, ApiError> {
    ctx.core
        .agent_instructions_put(&p.agent_id, p.text, &p.base_sha256)
        .await
        .map(instructions)
}

/// `agent.grants_get`.
pub async fn agent_grants_get(ctx: &CallContext, p: AgentRef) -> Result<AgentGrants, ApiError> {
    ctx.core.agent_grants_get(&p.agent_id).await.map(grants)
}

/// `agent.grants_put` ★ when it widens.
pub async fn agent_grants_put(
    ctx: &CallContext,
    p: GrantsPutParams,
) -> Result<AgentGrants, ApiError> {
    let input = GrantsInput {
        folders: p
            .folders
            .into_iter()
            .map(|f| FolderInput {
                path: f.path,
                read: f.read,
                write: f.write,
            })
            .collect(),
        exec_enabled: p.exec.enabled,
        exec_allow: p.exec.allow,
        confirm: p.confirm,
        keep_rules: p.keep_rules,
    };
    ctx.core
        .agent_grants_put(&p.agent_id, input)
        .await
        .map(grants)
}

/// `agent.mcp_get`.
pub async fn agent_mcp_get(ctx: &CallContext, p: AgentRef) -> Result<AgentMcp, ApiError> {
    let servers = ctx.core.agent_mcp_get(&p.agent_id).await?;
    Ok(AgentMcp {
        agent_id: p.agent_id,
        servers: servers
            .into_iter()
            .map(|(server_id, tools)| AgentMcpServer {
                server_id,
                tools: tools.map(|list| {
                    list.into_iter()
                        .map(|t| AgentMcpTool {
                            name: t.name,
                            allowed: t.allowed,
                            read_only: t.read_only,
                            changed: t.changed,
                            change: t.change,
                            sha256: t.sha256,
                        })
                        .collect()
                }),
            })
            .collect(),
    })
}

/// `agent.mcp_set` ★ when it widens.
pub async fn agent_mcp_set(ctx: &CallContext, p: AgentMcpSetParams) -> Result<AgentMcp, ApiError> {
    let servers = p
        .servers
        .into_iter()
        .map(|s| {
            let tools = s.tools.map(|list| {
                list.into_iter()
                    .map(|t| (t.name, t.allowed, t.read_only, t.sha256))
                    .collect()
            });
            (s.server_id, tools)
        })
        .collect();
    ctx.core.agent_mcp_set(&p.agent_id, servers).await?;
    agent_mcp_get(
        ctx,
        AgentRef {
            agent_id: p.agent_id,
        },
    )
    .await
}

fn icon_in(icon: AgentIcon) -> Icon {
    match icon {
        AgentIcon::Preset { id, color } => Icon::Preset { id, color },
        AgentIcon::Emoji { value } => Icon::Emoji { value },
        AgentIcon::Image { version } => Icon::Image { version },
    }
}

fn icon_out(icon: Icon) -> AgentIcon {
    match icon {
        Icon::Preset { id, color } => AgentIcon::Preset { id, color },
        Icon::Emoji { value } => AgentIcon::Emoji { value },
        Icon::Image { version } => AgentIcon::Image { version },
    }
}

fn agent(a: AgentView) -> Agent {
    Agent {
        id: a.id,
        name: a.name,
        role: a.role,
        description: a.description,
        icon: icon_out(a.icon),
        model: a.model,
        reasoning: a.reasoning,
        memory_budget_tokens: a.memory_budget_tokens,
        workdir: a.workdir,
        is_default: a.is_default,
        archived_at: a.archived_at,
        pending_approvals: a.pending_approvals,
        created_at: a.created_at,
        updated_at: a.updated_at,
    }
}

fn instructions(i: InstructionsView) -> Instructions {
    Instructions {
        agent_id: i.agent_id,
        path: i.path,
        text: i.text,
        sha256: i.sha256,
        needs_review: i.needs_review,
        tokens: i.tokens,
        tokens_exact: false,
        window: i.window,
    }
}

fn grants(g: GrantsView) -> AgentGrants {
    AgentGrants {
        agent_id: g.agent_id,
        folders: g
            .folders
            .into_iter()
            .map(|f| FolderGrant {
                path: f.path,
                read: f.read,
                write: f.write,
                origin: match f.origin.as_str() {
                    "default" => GrantOrigin::Default,
                    "project" => GrantOrigin::Project,
                    _ => GrantOrigin::User,
                },
                exists: f.exists,
            })
            .collect(),
        exec: ExecGrant {
            enabled: g.exec_enabled,
            allow: g.exec_allow,
        },
        confirm: g.confirm,
        rules: g
            .rules
            .into_iter()
            .map(|r| ApprovalRule {
                id: r.id,
                action: r.action,
                scope: r.scope,
                created_at: r.created_at,
            })
            .collect(),
        isolation: g.isolation,
        exec_always_asks: g.exec_always_asks,
    }
}
