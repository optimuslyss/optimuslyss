//! MCP servers in the core (EST-05, plan §6): `mcp.*`, the MCP tab of an
//! agent, the probe of the MCP screen and the bound tools the agent's turns
//! offer to the model. Processes and sessions live in `oly_agents::mcp`.
//! Secret values are sealed in the vault bound to the command line or the
//! URL (A-14): changing either needs every value again.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Weak};

use oly_agents::mcp::{
    AgentScope, McpDeps, McpHost, McpLimits, McpManager, McpToolDef, ServerConfig, Transport,
};
use oly_domain::ApiError;
use oly_domain::events::{EventData, McpLogLine, McpStatusChange};
use oly_domain::policy::IsolationLevel;
use oly_secrets::{SecretAad, SecretValue};
use oly_store::repo::mcp::{self as repo, Binding, McpServerInput, McpServerRow};
use oly_store::repo::{audit, secrets};
use serde_json::{Value, json};

use crate::grants::visible;
use crate::{Core, new_id, now_iso, store_err};

const KIND_ENV: &str = "mcp_env";
const KIND_HEADER: &str = "mcp_header";
/// Model tool names: `^[a-zA-Z0-9_-]{1,64}$` for every vendor.
const TOOL_NAME_MAX: usize = 64;

fn invalid(field: &str) -> ApiError {
    ApiError::new("invalid_params").with_param("field", field)
}

/// A server as the screens show it.
#[derive(Debug, Clone)]
pub struct ServerView {
    pub row: McpServerRow,
    /// Name and last 4 characters of each secret.
    pub env: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub status: McpStatusChange,
    pub processes: u32,
    pub tools_count: Option<u32>,
    pub memory_mb: Option<u32>,
    pub agent_ids: Vec<String>,
    /// Local servers: what the sandbox gives on this machine.
    pub isolation: Option<oly_domain::policy::IsolationStatus>,
}

#[derive(Debug, Clone)]
pub struct ServerInput {
    pub name: String,
    /// `stdio` or `http`.
    pub transport: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    /// `None` value: keep the stored one (update only).
    pub env: Vec<(String, Option<String>)>,
    pub headers: Vec<(String, Option<String>)>,
    pub start_mode: String,
    pub uses_network: bool,
}

/// `(tool, allowed, read_only, sha256)` as the MCP tab saves it.
pub type ToolPin = (String, bool, bool, String);
/// One tool as the MCP tab shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolState {
    pub name: String,
    pub allowed: bool,
    pub read_only: bool,
    pub sha256: String,
    pub changed: bool,
    /// When `changed`: what is different from the definition allowed (A-16).
    pub change: Option<String>,
}

/// One tool the user allowed for an agent, as the model sees it. No `Debug`:
/// the server config carries decrypted secrets.
#[derive(Clone)]
pub(crate) struct BoundTool {
    /// `mcp__<server>__<tool>`.
    pub model_name: String,
    pub server: ServerConfig,
    pub server_name: String,
    pub def: McpToolDef,
    pub read_only: bool,
}

/// What `bound_origin` of a secret is: the command line or the URL.
fn origin(s: &McpServerInput) -> String {
    match s.transport.as_str() {
        "http" => s.url.clone().unwrap_or_default(),
        _ => {
            let mut parts = vec![s.command.clone().unwrap_or_default()];
            parts.extend(s.args.iter().cloned());
            parts.join("\u{0}")
        }
    }
}

/// The line the native dialog shows.
fn shown(s: &McpServerInput) -> String {
    match s.transport.as_str() {
        "http" => visible(s.url.as_deref().unwrap_or("")),
        _ => {
            let mut line = vec![visible(s.command.as_deref().unwrap_or(""))];
            line.extend(s.args.iter().map(|a| visible(a)));
            line.join(" ")
        }
    }
}

/// `unpinned_package`: the command downloads a package without a fixed version,
/// so each start may run another one (A-13).
pub fn warnings(s: &McpServerInput) -> Vec<String> {
    let mut words = s
        .command
        .iter()
        .chain(&s.args)
        .map(String::as_str)
        .peekable();
    let name = |w: &str| {
        let base = w
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(w)
            .to_ascii_lowercase();
        base.trim_end_matches(".exe")
            .trim_end_matches(".cmd")
            .to_owned()
    };
    let mut program = words.next().map(name).unwrap_or_default();
    // `cmd /c npx ...`, the usual form on Windows.
    if program == "cmd" && words.next_if(|w| w.eq_ignore_ascii_case("/c")).is_some() {
        program = words.next().map(name).unwrap_or_default();
    }
    let runs = match program.as_str() {
        "npx" | "bunx" | "pnpx" | "uvx" => true,
        "npm" => words.next_if(|w| matches!(*w, "exec" | "x")).is_some(),
        "pnpm" | "yarn" => words.next_if_eq(&"dlx").is_some(),
        "bun" => words.next_if_eq(&"x").is_some(),
        "pipx" => words.next_if_eq(&"run").is_some(),
        "uv" => words.next_if_eq(&"tool").is_some() && words.next_if_eq(&"run").is_some(),
        _ => false,
    };
    if s.transport == "http" || !runs {
        return vec![];
    }
    let python = matches!(program.as_str(), "uvx" | "uv" | "pipx");
    let mut package = None;
    while let Some(w) = words.next() {
        let (flag, value) = w.split_once('=').unwrap_or((w, ""));
        let names_it =
            matches!(flag, "--package" | "--from" | "--spec") || (flag == "-p" && !python);
        let takes_value = names_it
            || matches!(
                flag,
                "--python" | "-p" | "--with" | "--registry" | "--index-url"
            );
        if !w.starts_with('-') {
            package.get_or_insert(w);
            break;
        }
        if takes_value {
            let value = if w.contains('=') {
                Some(value)
            } else {
                words.next()
            };
            if names_it {
                package = value;
                break;
            }
        }
    }
    let fixed = package.is_some_and(|p| {
        // A folder of this computer downloads nothing.
        if p.starts_with(['.', '/', '~']) {
            return true;
        }
        let version = match p.split_once("==") {
            Some((_, v)) if python => v,
            // Not the `@` of `@scope/name`.
            _ => p
                .get(1..)
                .and_then(|r| r.rsplit_once('@'))
                .map_or("", |(_, v)| v),
        };
        // `1` and `1.2` are ranges for npm.
        version.starts_with(|c: char| c.is_ascii_digit())
            && (python || version.matches('.').count() >= 2)
            && version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
            && !version.ends_with(".x")
    });
    if fixed {
        vec![]
    } else {
        vec!["unpinned_package".into()]
    }
}

/// A tool's description as the owner reads it: the model sees characters the
/// screen would not show (A-16).
pub fn description_shown(d: &McpToolDef) -> String {
    crate::approvals::lines(&d.description)
}

/// A definition as text: what the owner compares when it changes (A-16).
fn definition(d: &McpToolDef) -> String {
    format!(
        "{}\n{}\nwrites: {}, destructive: {}",
        d.description,
        serde_json::to_string_pretty(&d.input_schema).unwrap_or_default(),
        d.writes,
        d.destructive
    )
}

fn tools_of(row: &McpServerRow) -> Vec<McpToolDef> {
    row.tools
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    Some(McpToolDef {
                        name: t.get("name")?.as_str()?.to_owned(),
                        description: t.get("description")?.as_str()?.to_owned(),
                        input_schema: t.get("input_schema").cloned().unwrap_or(Value::Null),
                        writes: t.get("writes")?.as_bool()?,
                        destructive: t.get("destructive")?.as_bool()?,
                        sha256: t.get("sha256")?.as_str()?.to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn tools_json(tools: &[McpToolDef]) -> Value {
    Value::Array(
        tools
            .iter()
            .map(|t| {
                json!({"name": t.name, "description": t.description, "input_schema": t.input_schema,
                       "writes": t.writes, "destructive": t.destructive, "sha256": t.sha256})
            })
            .collect(),
    )
}

/// The manager with the host's dependencies; events go through `core`.
pub(crate) fn manager(core: Weak<Core>) -> McpManager {
    let (ev, red) = (core.clone(), core);
    McpManager::new(McpDeps {
        host: Arc::new(|| McpHost {
            system_dirs: crate::tool_host::SYSTEM_DIRS
                .iter()
                .map(PathBuf::from)
                .collect(),
            min_level: oly_sandbox::Level::Unavailable,
        }),
        events: Arc::new(move |e| {
            let Some(core) = ev.upgrade() else { return };
            let topic = match &e {
                EventData::McpLog(b) => format!("mcp.log:{}", b.server_id),
                _ => "mcp.status".to_owned(),
            };
            core.hub.publish(&topic, now_iso(), e);
        }),
        redact: Arc::new(move |s: &str| match red.upgrade() {
            Some(core) => core.redactor.redact(s),
            None => s.to_owned(),
        }),
        now: now_iso,
        limits: McpLimits::DEFAULT,
    })
}

impl Core {
    pub(crate) fn mcp(&self) -> &McpManager {
        self.mcp.get().expect("set in Core::start")
    }

    async fn server_row(&self, id: &str) -> Result<McpServerRow, ApiError> {
        let key = id.to_owned();
        self.store
            .read(move |c| repo::get(c, &key))
            .await
            .map_err(store_err)?
            .ok_or_else(|| ApiError::new("not_found"))
    }

    async fn fingerprints(&self, ids: &BTreeMap<String, String>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (name, sid) in ids {
            let sid = sid.clone();
            let fp = self
                .store
                .read(move |c| secrets::get(c, &sid))
                .await
                .ok()
                .flatten()
                .map(|s| s.fingerprint)
                .unwrap_or_default();
            out.push((name.clone(), fp));
        }
        out
    }

    async fn view_server(&self, row: McpServerRow) -> ServerView {
        let id = row.id.clone();
        let agent_ids = self
            .store
            .read(move |c| repo::agents_of(c, &id))
            .await
            .unwrap_or_default();
        ServerView {
            env: self.fingerprints(&row.server.env_secret_ids).await,
            headers: self.fingerprints(&row.server.header_secret_ids).await,
            status: self.mcp().status(&row.id),
            processes: self.mcp().pids(&row.id).await.len() as u32,
            memory_mb: self.mcp().memory_mb(&row.id).await,
            tools_count: row.tools.as_ref().map(|_| tools_of(&row).len() as u32),
            agent_ids,
            isolation: (row.server.transport != "http").then(oly_sandbox::isolation_status),
            row,
        }
    }

    pub async fn mcp_list(&self) -> Result<Vec<ServerView>, ApiError> {
        let rows = self.store.read(repo::list).await.map_err(store_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(self.view_server(r).await);
        }
        Ok(out)
    }

    pub async fn mcp_get(&self, id: &str) -> Result<ServerView, ApiError> {
        let row = self.server_row(id).await?;
        Ok(self.view_server(row).await)
    }

    /// Opens the secrets of a stored server, bound to its command line or URL.
    async fn open_server(&self, row: &McpServerRow) -> Result<ServerConfig, ApiError> {
        let bound = origin(&row.server);
        let open = |ids: &BTreeMap<String, String>| {
            let ids = ids.clone();
            let bound = bound.clone();
            async move {
                let mut out = Vec::new();
                for (name, sid) in ids {
                    let v = self
                        .open_secret(&sid, &bound)
                        .await
                        .map_err(|_| ApiError::new("mcp_secret_unavailable"))?;
                    out.push((name, v.expose().to_owned()));
                }
                Ok::<_, ApiError>(out)
            }
        };
        let env = open(&row.server.env_secret_ids).await?;
        let headers = open(&row.server.header_secret_ids).await?;
        let s = &row.server;
        Ok(ServerConfig {
            id: row.id.clone(),
            name: s.name.clone(),
            transport: match s.transport.as_str() {
                "http" => Transport::Http {
                    url: s.url.clone().unwrap_or_default(),
                    headers,
                },
                _ => Transport::Stdio {
                    command: s.command.clone().unwrap_or_default(),
                    args: s.args.clone(),
                    env,
                    network: s.uses_network,
                },
            },
        })
    }

    /// Seals one value bound to `bound`; returns the new secret's id.
    async fn seal(
        &self,
        kind: &str,
        label: &str,
        value: &str,
        bound: &str,
    ) -> Result<String, ApiError> {
        let value = SecretValue::new(value.to_owned());
        let _ = self.redactor.add(&value);
        let (keys, new_key) = self.vault.keys_for_write().await?;
        if new_key {
            self.vault_changed().await;
        }
        let id = new_id("sec");
        let sealed = keys
            .envelope
            .seal(
                &SecretAad {
                    instance_id: self.vault.instance_id(),
                    secret_id: &id,
                    kind,
                    key_version: keys.version,
                    bound_origin: bound,
                },
                &value,
            )
            .map_err(|_| ApiError::new("internal"))?;
        let chars: Vec<char> = value.expose().chars().collect();
        let secret = secrets::NewSecret {
            id: id.clone(),
            kind: kind.into(),
            label: label.into(),
            nonce: sealed.nonce.to_vec(),
            ciphertext: sealed.ciphertext,
            key_version: keys.version,
            fingerprint: chars[chars.len().saturating_sub(4)..].iter().collect(),
            dedup_mac: None,
        };
        self.store
            .write(move |tx| secrets::insert(tx, &secret))
            .await
            .map_err(store_err)?;
        Ok(id)
    }

    /// Checks a server input; `old` is the stored server on update.
    async fn check_server(&self, s: &ServerInput, own_id: Option<&str>) -> Result<(), ApiError> {
        let name_ok = (1..=40).contains(&s.name.len())
            && s.name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if !name_ok {
            return Err(invalid("name"));
        }
        let taken = self
            .store
            .read(repo::list)
            .await
            .map_err(store_err)?
            .into_iter()
            .any(|r| r.server.name.eq_ignore_ascii_case(&s.name) && Some(r.id.as_str()) != own_id);
        if taken {
            return Err(ApiError::new("mcp_name_taken"));
        }
        if !matches!(s.start_mode.as_str(), "on_demand" | "always") {
            return Err(invalid("start"));
        }
        match s.transport.as_str() {
            "stdio" if s.command.as_deref().is_some_and(|c| !c.trim().is_empty()) => {}
            "stdio" => return Err(invalid("command")),
            "http" => {
                oly_providers::BaseUrl::parse(s.url.as_deref().unwrap_or(""))
                    .map_err(|_| ApiError::new("mcp_insecure_url"))?;
                if s.headers.iter().any(|(n, _)| reserved_header(n)) {
                    return Err(invalid("headers"));
                }
            }
            _ => return Err(invalid("transport")),
        }
        for (n, _) in s.env.iter().chain(s.headers.iter()) {
            if n.is_empty() || n.len() > 128 || n.contains(['=', '\0', '\n', '\r', ':']) {
                return Err(invalid("env"));
            }
        }
        Ok(())
    }

    /// The native dialog says everything that changes what the server can do:
    /// the command line or URL, the network and which secrets it gets (A-14).
    async fn confirm_server(
        &self,
        (title_pt, title_en): (&str, &str),
        s: &McpServerInput,
        input: &ServerInput,
        old: Option<&McpServerInput>,
    ) -> Result<(), ApiError> {
        let pt = self.locale().starts_with("pt");
        let say = |p: &'static str, e: &'static str| if pt { p } else { e };
        let local = s.transport != "http";
        let mut text = format!(
            "{} \"{}\" {}:\n\n{}\n",
            say("Servidor MCP", "MCP server"),
            visible(&s.name),
            match local {
                true => say("vai rodar", "will run"),
                false => say("vai ser acessado em", "will be reached at"),
            },
            shown(s)
        );
        if local {
            let was = old.map(|o| o.uses_network);
            text.push_str(&format!(
                "\nInternet: {}{}",
                match s.uses_network {
                    true => say("LIGADA", "ON"),
                    false => say("desligada", "off"),
                },
                match was {
                    Some(w) if w != s.uses_network => say(" (mudou agora)", " (changed now)"),
                    _ => "",
                }
            ));
        }
        for (label, list, before) in [
            (
                say("Variáveis de ambiente", "Environment variables"),
                &input.env,
                old.map(|o| &o.env_secret_ids),
            ),
            (
                say("Cabeçalhos", "Headers"),
                &input.headers,
                old.map(|o| &o.header_secret_ids),
            ),
        ] {
            let mut names: Vec<String> = list
                .iter()
                .map(|(n, value)| {
                    let had = before.is_some_and(|b| b.contains_key(n));
                    let mark = match (before.is_some(), had, value.is_some()) {
                        (true, false, _) => say(" (novo)", " (new)"),
                        (true, true, true) => say(" (valor trocado)", " (new value)"),
                        _ => "",
                    };
                    format!("{}{mark}", visible(n))
                })
                .collect();
            for gone in before.into_iter().flat_map(|b| b.keys()) {
                if !list.iter().any(|(n, _)| n == gone) {
                    names.push(format!(
                        "{}{}",
                        visible(gone),
                        say(" (removido)", " (removed)")
                    ));
                }
            }
            if !names.is_empty() {
                text.push_str(&format!("\n{label}: {}", names.join(", ")));
            }
        }
        if !warnings(s).is_empty() {
            text.push_str(say(
                "\n\nATENÇÃO: o pacote não tem versão fixa. Cada início pode baixar e rodar uma versão diferente.",
                "\n\nWARNING: the package has no fixed version. Each start may download and run a different one.",
            ));
        }
        if local && oly_sandbox::isolation_status().level == IsolationLevel::Unavailable {
            text.push_str(say(
                "\n\nATENÇÃO: sem isolamento neste computador. O programa pode ler e alterar seus arquivos e as chaves do app.",
                "\n\nWARNING: no isolation on this computer. The program can read and change your files and the app's keys.",
            ));
        }
        let title = if pt { title_pt } else { title_en };
        if self.host.confirm(title.into(), text).await? {
            Ok(())
        } else {
            Err(ApiError::new("confirmation_cancelled"))
        }
    }

    /// `mcp.add` ★: the native dialog shows the whole command line or URL.
    pub async fn mcp_add(&self, input: ServerInput) -> Result<ServerView, ApiError> {
        self.check_server(&input, None).await?;
        let mut server = McpServerInput {
            name: input.name.clone(),
            transport: input.transport.clone(),
            command: input.command.clone().map(|c| c.trim().to_owned()),
            args: input.args.clone(),
            url: input.url.clone(),
            env_secret_ids: BTreeMap::new(),
            header_secret_ids: BTreeMap::new(),
            start_mode: input.start_mode.clone(),
            uses_network: input.uses_network,
        };
        let log = self.audit_log()?;
        self.confirm_server(
            ("Adicionar servidor MCP", "Add MCP server"),
            &server,
            &input,
            None,
        )
        .await?;
        let bound = origin(&server);
        for (name, value) in &input.env {
            let v = value.as_deref().ok_or_else(|| invalid("env"))?;
            server
                .env_secret_ids
                .insert(name.clone(), self.seal(KIND_ENV, name, v, &bound).await?);
        }
        for (name, value) in &input.headers {
            let v = value.as_deref().ok_or_else(|| invalid("headers"))?;
            server
                .header_secret_ids
                .insert(name.clone(), self.seal(KIND_HEADER, name, v, &bound).await?);
        }
        let id = new_id("mcp");
        let (key, s) = (id.clone(), server.clone());
        let row = audit::NewAuditRow {
            actor: "owner".into(),
            action: "mcp.add".into(),
            kind: "mcp".into(),
            resource: format!("mcp:{}", server.name),
            decision: "allow".into(),
            detail: Some(
                json!({"transport": server.transport, "line": shown(&server), "network": server.uses_network}),
            ),
            ..audit::NewAuditRow::default()
        };
        self.store
            .write(move |tx| {
                repo::insert(tx, &key, &s)?;
                log.append(tx, &row)
            })
            .await
            .map_err(store_err)?;
        // HTTP answers now; a local program is listed by its probe (its log shows why if not).
        let probe = self.mcp_probe(&id).await;
        if input.transport == "http"
            && let Err(e) = probe
        {
            self.mcp_remove(&id).await.ok();
            return Err(e);
        }
        self.mcp_get(&id).await
    }

    /// `mcp.update` ★ when the command line, URL or a secret changes; running
    /// processes are stopped so none keeps the old configuration.
    pub async fn mcp_update(&self, id: &str, input: ServerInput) -> Result<ServerView, ApiError> {
        let old = self.server_row(id).await?;
        self.check_server(&input, Some(id)).await?;
        let mut server = McpServerInput {
            name: input.name.clone(),
            transport: old.server.transport.clone(),
            command: input.command.clone().map(|c| c.trim().to_owned()),
            args: input.args.clone(),
            url: input.url.clone(),
            env_secret_ids: BTreeMap::new(),
            header_secret_ids: BTreeMap::new(),
            start_mode: input.start_mode.clone(),
            uses_network: input.uses_network,
        };
        let same_origin = origin(&server) == origin(&old.server);
        let secrets_changed = input
            .env
            .iter()
            .chain(input.headers.iter())
            .any(|(_, v)| v.is_some())
            || input
                .env
                .iter()
                .map(|e| &e.0)
                .ne(old.server.env_secret_ids.keys())
            || input
                .headers
                .iter()
                .map(|e| &e.0)
                .ne(old.server.header_secret_ids.keys());
        let log = self.audit_log()?;
        if !same_origin || secrets_changed || server.uses_network != old.server.uses_network {
            self.confirm_server(
                ("Alterar servidor MCP", "Change MCP server"),
                &server,
                &input,
                Some(&old.server),
            )
            .await?;
        }
        // Every kept value must still be usable before anything is sealed, so a
        // refused update leaves no orphan secret behind.
        for (list, olds) in [
            (&input.env, &old.server.env_secret_ids),
            (&input.headers, &old.server.header_secret_ids),
        ] {
            if let Some((name, _)) = list
                .iter()
                .find(|(n, v)| v.is_none() && !(same_origin && olds.contains_key(n)))
            {
                return Err(ApiError::new("mcp_secret_unavailable").with_param("name", name));
            }
        }
        let bound = origin(&server);
        let mut dropped: Vec<String> = Vec::new();
        for (list, olds, kind, target) in [
            (&input.env, &old.server.env_secret_ids, KIND_ENV, 0),
            (
                &input.headers,
                &old.server.header_secret_ids,
                KIND_HEADER,
                1,
            ),
        ] {
            for (name, value) in list {
                let sid = match (value, olds.get(name)) {
                    (Some(v), _) => {
                        if let Some(o) = olds.get(name) {
                            dropped.push(o.clone());
                        }
                        self.seal(kind, name, v, &bound).await?
                    }
                    // Bound to the old line or URL: a new one needs the value again.
                    (None, Some(o)) if same_origin => o.clone(),
                    _ => {
                        return Err(
                            ApiError::new("mcp_secret_unavailable").with_param("name", name)
                        );
                    }
                };
                let ids = if target == 0 {
                    &mut server.env_secret_ids
                } else {
                    &mut server.header_secret_ids
                };
                ids.insert(name.clone(), sid);
            }
            dropped.extend(
                olds.iter()
                    .filter(|(n, _)| !list.iter().any(|(m, _)| m == *n))
                    .map(|(_, s)| s.clone()),
            );
        }
        let (key, s) = (id.to_owned(), server.clone());
        let row = audit::NewAuditRow {
            actor: "owner".into(),
            action: "mcp.update".into(),
            kind: "mcp".into(),
            resource: format!("mcp:{}", server.name),
            decision: "allow".into(),
            detail: Some(
                json!({"line": shown(&server), "network": server.uses_network, "secrets_changed": secrets_changed}),
            ),
            ..audit::NewAuditRow::default()
        };
        self.store
            .write(move |tx| {
                repo::update(tx, &key, &s)?;
                for sid in &dropped {
                    secrets::delete(tx, sid)?;
                }
                log.append(tx, &row)
            })
            .await
            .map_err(store_err)?;
        self.mcp().stop(id).await;
        self.mcp().set_pinned(id, input.start_mode == "always");
        self.mcp_get(id).await
    }

    pub async fn mcp_remove(&self, id: &str) -> Result<(), ApiError> {
        let row = self.server_row(id).await?;
        let log = self.audit_log()?;
        self.mcp().stop(id).await;
        self.mcp().set_pinned(id, false);
        let key = id.to_owned();
        let ids: Vec<String> = row
            .server
            .env_secret_ids
            .values()
            .chain(row.server.header_secret_ids.values())
            .cloned()
            .collect();
        let entry = crate::audit::owner(
            None,
            "mcp.remove",
            "mcp",
            &format!("mcp:{}", row.server.name),
            None,
        );
        self.store
            .write(move |tx| {
                repo::delete(tx, &key)?;
                for sid in &ids {
                    secrets::delete(tx, sid)?;
                }
                log.append(tx, &entry)
            })
            .await
            .map_err(store_err)?;
        Ok(())
    }

    /// Starts the probe and saves its tool list ("Iniciar de novo" resets a crash loop).
    pub async fn mcp_probe(&self, id: &str) -> Result<Vec<McpToolDef>, ApiError> {
        let row = self.server_row(id).await?;
        let config = self.open_server(&row).await?;
        let state_dir = self.data_dir.join("mcp").join(id).join("_probe");
        std::fs::create_dir_all(&state_dir).map_err(|_| ApiError::new("internal"))?;
        let scope = AgentScope {
            agent_id: None,
            folders: vec![],
            state_dir,
        };
        self.mcp().reset(id);
        let tools = self
            .mcp()
            .tools(&config, &scope)
            .await
            .map_err(|e| e.to_api())?;
        let (key, json) = (id.to_owned(), tools_json(&tools));
        self.store
            .write(move |tx| repo::set_tools(tx, &key, &json, &now_iso()).map(|_| ()))
            .await
            .map_err(store_err)?;
        Ok(tools)
    }

    pub async fn mcp_stop(&self, id: &str) -> Result<ServerView, ApiError> {
        self.server_row(id).await?;
        self.mcp().stop(id).await;
        self.mcp_get(id).await
    }

    pub fn mcp_logs(
        &self,
        id: &str,
        before_seq: Option<u32>,
        limit: u32,
    ) -> (Vec<McpLogLine>, bool) {
        self.mcp().logs(id, before_seq, limit.clamp(1, 1000))
    }

    /// The stored listing (`None` before the first one).
    pub async fn mcp_tools(&self, id: &str) -> Result<(Vec<McpToolDef>, Option<String>), ApiError> {
        let row = self.server_row(id).await?;
        Ok((tools_of(&row), row.tools_listed_at))
    }

    /// The agent's MCP tab: per server, `None` = never pinned (every tool
    /// allowed), else per tool `(name, allowed, read_only, sha256, changed)`.
    pub async fn agent_mcp_get(
        &self,
        agent_id: &str,
    ) -> Result<Vec<(String, Option<Vec<ToolState>>)>, ApiError> {
        self.agent_row(agent_id).await?;
        let id = agent_id.to_owned();
        let bindings = self
            .store
            .read(move |c| repo::bindings_of_agent(c, &id))
            .await
            .map_err(store_err)?;
        let mut out = Vec::new();
        for b in bindings {
            let current = tools_of(&self.server_row(&b.server_id).await?);
            let tools = b
                .tool_allow
                .as_ref()
                .and_then(|v| v.as_object())
                .map(|map| {
                    map.iter()
                        .map(|(name, t)| {
                            let sha = t
                                .get("sha256")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned();
                            let now = current.iter().find(|d| &d.name == name);
                            let changed = now.is_none_or(|d| d.sha256 != sha);
                            // A pin from before the text was kept shows the whole definition as new.
                            let change = now.filter(|_| changed).map(|d| {
                                let was = t.get("def").and_then(Value::as_str).unwrap_or("");
                                crate::approvals::diff(was, &definition(d)).0
                            });
                            let flag = |k| t.get(k).and_then(Value::as_bool).unwrap_or(false);
                            ToolState {
                                name: name.clone(),
                                allowed: flag("allowed"),
                                read_only: flag("read_only"),
                                sha256: sha,
                                changed,
                                change,
                            }
                        })
                        .collect()
                });
            out.push((b.server_id, tools));
        }
        Ok(out)
    }

    /// The whole MCP tab ★ when it widens: a new server, a newly allowed tool
    /// or a new read-only mark. A tool allowed with a hash that is not the
    /// current definition is `mcp_tool_changed` and nothing changes (A-16).
    pub async fn agent_mcp_set(
        &self,
        agent_id: &str,
        servers: Vec<(String, Option<Vec<ToolPin>>)>,
    ) -> Result<(), ApiError> {
        let agent = self.agent_get(agent_id).await?;
        let before: BTreeMap<String, Option<Value>> = {
            let id = agent_id.to_owned();
            self.store
                .read(move |c| repo::bindings_of_agent(c, &id))
                .await
                .map_err(store_err)?
                .into_iter()
                .map(|b| (b.server_id, b.tool_allow))
                .collect()
        };
        let pt = self.locale().starts_with("pt");
        let mut bindings = Vec::new();
        let mut wider: Vec<String> = Vec::new();
        for (server_id, tools) in &servers {
            let row = self.server_row(server_id).await?;
            let current = tools_of(&row);
            let old = before.get(server_id);
            if old.is_none() {
                wider.push(format!("mcp:{}", visible(&row.server.name)));
            }
            let tool_allow = match tools {
                // "All of them" over a saved choice allows tools that were off
                // and accepts changed definitions (A-16).
                None => {
                    if matches!(old, Some(Some(_))) {
                        wider.push(format!("mcp:{}/*", visible(&row.server.name)));
                    }
                    None
                }
                Some(list) => {
                    let mut map = serde_json::Map::new();
                    for (name, allowed, read_only, sha) in list {
                        let def = current.iter().find(|d| &d.name == name && &d.sha256 == sha);
                        let was = old.and_then(|o| o.as_ref()).and_then(|o| o.get(name));
                        let was_on = was.and_then(|w| w.get("allowed")).and_then(Value::as_bool);
                        let was_ro = was
                            .and_then(|w| w.get("read_only"))
                            .and_then(Value::as_bool);
                        let was_sha = was.and_then(|w| w.get("sha256")).and_then(Value::as_str);
                        // The same choice as saved stays as it is, off while the
                        // definition differs; allowing needs the current one (A-16).
                        let kept = was_on == Some(true) && was_sha == Some(sha.as_str());
                        if *allowed && def.is_none() && !kept {
                            return Err(
                                ApiError::new("mcp_tool_changed").with_param("tool", visible(name))
                            );
                        }
                        if *allowed && (was_on != Some(true) || was_sha != Some(sha.as_str()))
                            || (*read_only && was_ro != Some(true))
                        {
                            let mark = match (*allowed && was_sha.is_some_and(|w| w != sha), pt) {
                                (true, true) => " (a definição mudou desde a última liberação)",
                                (true, false) => " (its definition changed since you allowed it)",
                                _ => "",
                            };
                            wider.push(format!(
                                "mcp:{}/{}{mark}",
                                visible(&row.server.name),
                                visible(name)
                            ));
                        }
                        map.insert(
                            name.clone(),
                            json!({"sha256": sha, "allowed": allowed, "read_only": read_only,
                            "def": def.map(definition).or_else(|| {
                                was.filter(|_| was_sha == Some(sha.as_str()))?
                                    .get("def")?.as_str().map(str::to_owned)
                            })}),
                        );
                    }
                    Some(Value::Object(map))
                }
            };
            bindings.push(Binding {
                server_id: server_id.clone(),
                tool_allow,
            });
        }
        let log = self.audit_log()?;
        if !wider.is_empty() {
            let (title, intro) = if pt {
                (
                    "Ampliar permissões",
                    format!("O agente \"{}\" vai poder usar:", visible(&agent.name)),
                )
            } else {
                (
                    "Widen permissions",
                    format!(
                        "The agent \"{}\" will be able to use:",
                        visible(&agent.name)
                    ),
                )
            };
            if !self
                .host
                .confirm(title.into(), format!("{intro}\n\n• {}", wider.join("\n• ")))
                .await?
            {
                return Err(ApiError::new("confirmation_cancelled"));
            }
        }
        let id = agent_id.to_owned();
        let action = if wider.is_empty() {
            "grants.narrow"
        } else {
            "grants.widen"
        };
        let entry = crate::audit::owner(
            Some(agent_id),
            action,
            "permissions",
            "mcp",
            Some(json!({"mcp": wider})),
        );
        self.store
            .write(move |tx| {
                repo::set_bindings(tx, &id, &bindings)?;
                log.append(tx, &entry)
            })
            .await
            .map_err(store_err)?;
        self.mcp()
            .stop_agent(agent_id, |s| servers.iter().any(|(id, _)| id == s))
            .await;
        Ok(())
    }

    /// Start mode `always`: one process per bound agent, kept up while the app
    /// runs. Called when the vault opens (the secrets are needed); failures
    /// are the server's state and log.
    pub(crate) async fn start_always(&self) {
        let Ok(rows) = self.store.read(repo::list).await else {
            return;
        };
        for row in rows.into_iter().filter(|r| r.server.start_mode == "always") {
            self.mcp().set_pinned(&row.id, true);
            let Ok(config) = self.open_server(&row).await else {
                continue;
            };
            let id = row.id.clone();
            let agents = self
                .store
                .read(move |c| repo::agents_of(c, &id))
                .await
                .unwrap_or_default();
            for agent_id in agents {
                let Ok(scope) = self.agent_scope(&row.id, &agent_id).await else {
                    continue;
                };
                // It may write in the agent's work folder before any call.
                if !config.is_remote() && self.taint_work(&agent_id, String::new()).await.is_err() {
                    continue;
                }
                let _ = self.mcp().tools(&config, &scope).await;
            }
        }
    }

    /// The process scope of an agent for a server: its folders and its own state dir.
    pub(crate) async fn agent_scope(
        &self,
        server_id: &str,
        agent_id: &str,
    ) -> Result<AgentScope, ApiError> {
        let agent = self.agent_row(agent_id).await?;
        let key = agent_id.to_owned();
        let g = self
            .store
            .read(move |c| oly_store::repo::grants::get(c, &key))
            .await
            .map_err(store_err)?
            .ok_or_else(|| ApiError::new("not_found"))?;
        let state_dir = self.data_dir.join("mcp").join(server_id).join(agent_id);
        // Canonical: the sandbox gives no access through a link.
        let state_dir = std::fs::create_dir_all(&state_dir)
            .and_then(|()| std::fs::canonicalize(&state_dir))
            .map_err(|_| ApiError::new("internal"))?;
        let workdir = PathBuf::from(&agent.workdir);
        let live = self.live_folders(&g.folders, &workdir);
        let folders = std::iter::once((workdir, true))
            .chain(
                live.into_iter()
                    .filter(|f| f.read)
                    .map(|f| (f.path, f.write)),
            )
            .collect();
        Ok(AgentScope {
            agent_id: Some(agent_id.to_owned()),
            folders,
            state_dir,
        })
    }

    /// The MCP tools an agent may offer this turn: allowed, pinned to the
    /// current definition, with a model name that fits (plan §6.3).
    pub(crate) async fn bound_tools(&self, agent_id: &str) -> Vec<BoundTool> {
        let id = agent_id.to_owned();
        let Ok(mut bindings) = self
            .store
            .read(move |c| repo::bindings_of_agent(c, &id))
            .await
        else {
            return vec![];
        };
        // "Servidor nunca listado: tudo liberado, fixado na primeira listagem" (A-16):
        // pin now, so a later change of a definition turns that tool off.
        let mut pinned_now = false;
        for b in bindings.iter_mut().filter(|b| b.tool_allow.is_none()) {
            let Ok(row) = self.server_row(&b.server_id).await else {
                continue;
            };
            if row.tools.is_none() {
                continue;
            }
            let map: serde_json::Map<String, Value> = tools_of(&row)
                .iter()
                .map(|d| {
                    let pin = json!({"sha256": d.sha256, "allowed": true, "read_only": false,
                                     "def": definition(d)});
                    (d.name.clone(), pin)
                })
                .collect();
            b.tool_allow = Some(Value::Object(map));
            pinned_now = true;
        }
        if pinned_now {
            let (id, all) = (agent_id.to_owned(), bindings.clone());
            if self
                .store
                .write(move |tx| repo::set_bindings(tx, &id, &all))
                .await
                .is_err()
            {
                return vec![];
            }
        }
        let mut out: Vec<BoundTool> = Vec::new();
        for b in bindings {
            let Ok(row) = self.server_row(&b.server_id).await else {
                continue;
            };
            let Ok(config) = self.open_server(&row).await else {
                continue;
            };
            for def in tools_of(&row) {
                let pin = b.tool_allow.as_ref().map(|m| m.get(&def.name).cloned());
                let read_only = match &pin {
                    // Never pinned: every listed tool, as listed.
                    None => false,
                    Some(None) => continue,
                    Some(Some(t)) => {
                        let ok = t.get("allowed").and_then(Value::as_bool) == Some(true)
                            && t.get("sha256").and_then(Value::as_str) == Some(def.sha256.as_str());
                        if !ok {
                            continue;
                        }
                        t.get("read_only").and_then(Value::as_bool).unwrap_or(false)
                    }
                };
                let model_name = format!("mcp__{}__{}", row.server.name, def.name);
                if model_name.len() > TOOL_NAME_MAX
                    || out.iter().any(|t| t.model_name == model_name)
                {
                    continue;
                }
                out.push(BoundTool {
                    model_name,
                    server: config.clone(),
                    server_name: row.server.name.clone(),
                    def,
                    read_only,
                });
            }
        }
        out
    }
}

/// Header names the transport sets itself.
fn reserved_header(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("mcp-")
        || matches!(
            n.as_str(),
            "host" | "content-type" | "content-length" | "accept" | "last-event-id"
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::TestCore;
    use std::sync::atomic::Ordering;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const TOKEN: &str = "Bearer mcp-header-secret-91c2";

    /// A 2025-06-18 MCP server over HTTP with one tool, `echo`; 401 without the token.
    async fn server() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let end = loop {
                        let n = sock.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break i + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
                    let len: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    while buf.len() < end + len {
                        let n = sock.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let reply = |status: &str, extra: &str, body: &str| {
                        format!(
                            "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {}\r\n{extra}\r\n{body}",
                            body.len()
                        )
                    };
                    let out = if !head
                        .contains(&format!("authorization: {}", TOKEN.to_ascii_lowercase()))
                    {
                        reply("401 Unauthorized", "", "")
                    } else if head.starts_with("get ") {
                        reply("405 Method Not Allowed", "", "")
                    } else {
                        let body: Value =
                            serde_json::from_slice(&buf[end..]).unwrap_or(Value::Null);
                        match body.get("id").cloned() {
                            None => reply("202 Accepted", "", ""),
                            Some(id) => {
                                let result = match body["method"].as_str().unwrap_or("") {
                                    "initialize" => {
                                        json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                                                           "serverInfo": {"name": "t", "version": "1"}})
                                    }
                                    "tools/list" => {
                                        json!({"tools": [{"name": "echo", "description": "Echo",
                                        "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}]})
                                    }
                                    "tools/call" => json!({"content": [{"type": "text",
                                        "text": body["params"]["arguments"]["text"]}]}),
                                    _ => json!({}),
                                };
                                let msg = json!({"jsonrpc": "2.0", "id": id, "result": result})
                                    .to_string();
                                reply(
                                    "200 OK",
                                    "mcp-session-id: s1\r\ncontent-type: application/json\r\n",
                                    &msg,
                                )
                            }
                        }
                    };
                    let _ = sock.write_all(out.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        format!("http://{addr}/mcp")
    }

    fn http(name: &str, url: &str, token: &str) -> ServerInput {
        ServerInput {
            name: name.into(),
            transport: "http".into(),
            command: None,
            args: vec![],
            url: Some(url.into()),
            env: vec![],
            headers: vec![("Authorization".into(), Some(token.into()))],
            start_mode: "on_demand".into(),
            uses_network: false,
        }
    }

    fn stdio(command: &str, args: &[&str]) -> ServerInput {
        ServerInput {
            name: "local".into(),
            transport: "stdio".into(),
            command: Some(command.into()),
            args: args.iter().map(|a| a.to_string()).collect(),
            url: None,
            env: vec![],
            headers: vec![],
            start_mode: "on_demand".into(),
            uses_network: false,
        }
    }

    #[test]
    fn packages_without_a_fixed_version_are_warned() {
        let warned = |line: &str| {
            let mut w = line.split(' ').map(str::to_owned);
            let s = McpServerInput {
                name: "x".into(),
                transport: "stdio".into(),
                command: w.next(),
                args: w.collect(),
                url: None,
                env_secret_ids: BTreeMap::new(),
                header_secret_ids: BTreeMap::new(),
                start_mode: "on_demand".into(),
                uses_network: true,
            };
            !warnings(&s).is_empty()
        };
        for line in [
            "npx -y @scope/server",
            "/usr/bin/npx server@latest",
            "npx server@1.2",
            "npx server@^1.2.3",
            "npx -p server cmd",
            "cmd /c npx -y server",
            "npm exec server",
            "pnpm dlx @scope/server",
            "uvx mcp-server",
            "uvx --from mcp-server cmd",
            "uv tool run mcp-server",
            "pipx run mcp-server",
            "npx",
        ] {
            assert!(warned(line), "{line}");
        }
        for line in [
            "npx -y @scope/server@1.2.3",
            "npx --package=server@1.2.3 cmd",
            "npx.cmd server@1.2.3-beta.1",
            "uvx mcp-server@2026.1",
            "uvx --python 3.12 mcp-server==1.0",
            "npx ./local",
            "node server.js",
            "npm run mcp",
        ] {
            assert!(!warned(line), "{line}");
        }
    }

    /// M4: the dialog says the network and the secrets, not only the command.
    #[tokio::test]
    async fn the_dialog_says_the_network_the_secrets_and_the_loose_version() {
        let t = TestCore::start().await;
        let c = &t.core;
        c.hello(Some("pt-BR")).await;
        // Nothing is saved or started: the owner says no.
        t.host.answer.store(false, Ordering::SeqCst);
        let mut add = stdio("npx", &["-y", "some-server"]);
        add.env = vec![("API_TOKEN".into(), Some("value-123456".into()))];
        add.uses_network = true;
        assert!(c.mcp_add(add.clone()).await.is_err());
        let last = || {
            t.host
                .confirmations
                .lock()
                .unwrap()
                .last()
                .cloned()
                .unwrap()
        };
        let text = last();
        for want in ["Internet: LIGADA", "API_TOKEN", "não tem versão fixa"] {
            assert!(text.contains(want), "{want} in {text}");
        }
        assert!(!text.contains("value-123456"));

        let old = McpServerInput {
            name: "local".into(),
            transport: "stdio".into(),
            command: Some("server".into()),
            args: vec![],
            url: None,
            env_secret_ids: BTreeMap::from([
                ("KEPT".into(), "sec_1".into()),
                ("SWAPPED".into(), "sec_2".into()),
                ("GONE".into(), "sec_3".into()),
            ]),
            header_secret_ids: BTreeMap::new(),
            start_mode: "on_demand".into(),
            uses_network: false,
        };
        let new = McpServerInput {
            uses_network: true,
            ..old.clone()
        };
        let mut input = stdio("server", &[]);
        input.env = vec![
            ("KEPT".into(), None),
            ("SWAPPED".into(), Some("v".into())),
            ("LD_PRELOAD".into(), Some("v".into())),
        ];
        let _ = c.confirm_server(("t", "t"), &new, &input, Some(&old)).await;
        let text = last();
        for want in [
            "Internet: LIGADA (mudou agora)",
            "KEPT, SWAPPED (valor trocado), LD_PRELOAD (novo), GONE (removido)",
        ] {
            assert!(text.contains(want), "{want} in {text}");
        }
    }

    #[tokio::test]
    async fn add_lists_pins_and_the_agent_calls_the_tool() {
        let t = TestCore::start().await;
        let c = &t.core;
        c.hello(Some("pt-BR")).await;
        let url = server().await;

        // A wrong token never saves the server; the dialog showed the URL first.
        let bad = c.mcp_add(http("srv", &url, "Bearer wrong-token-000")).await;
        assert_eq!(bad.unwrap_err().code, "mcp_auth_failed");
        assert!(c.mcp_list().await.unwrap().is_empty());
        assert!(
            t.host
                .confirmations
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .contains(&url)
        );

        let v = c.mcp_add(http("srv", &url, TOKEN)).await.expect("added");
        assert_eq!(v.tools_count, Some(1));
        assert_eq!(
            v.headers,
            vec![("Authorization".to_owned(), "91c2".to_owned())]
        );
        assert_eq!(
            c.mcp_add(http("SRV", &url, TOKEN)).await.unwrap_err().code,
            "mcp_name_taken"
        );
        let raw: Vec<Vec<u8>> = c
            .store
            .read(|conn| {
                conn.prepare("SELECT ciphertext FROM secrets")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .await
            .unwrap();
        assert!(!raw.is_empty());
        assert!(
            raw.iter()
                .all(|b| !String::from_utf8_lossy(b).contains("mcp-header-secret")),
            "sealed"
        );

        let (tools, _) = c.mcp_tools(&v.row.id).await.unwrap();
        let agent = oly_store::repo::agents::DEFAULT_ID;
        // Allowing a definition the user did not see is refused (A-16).
        let stale = vec![(
            v.row.id.clone(),
            Some(vec![("echo".into(), true, false, "0".repeat(64))]),
        )];
        assert_eq!(
            c.agent_mcp_set(agent, stale).await.unwrap_err().code,
            "mcp_tool_changed"
        );
        let asks = t.host.confirmations.lock().unwrap().len();
        let pinned = vec![(
            v.row.id.clone(),
            Some(vec![("echo".into(), true, false, tools[0].sha256.clone())]),
        )];
        c.agent_mcp_set(agent, pinned).await.expect("pinned");
        assert_eq!(
            t.host.confirmations.lock().unwrap().len(),
            asks + 1,
            "widening asks"
        );
        let tab = c.agent_mcp_get(agent).await.unwrap();
        assert!(!tab[0].1.as_ref().unwrap()[0].changed, "not changed");

        let bound = c.bound_tools(agent).await;
        assert_eq!(
            bound
                .iter()
                .map(|b| b.model_name.as_str())
                .collect::<Vec<_>>(),
            ["mcp__srv__echo"]
        );
        assert_eq!(c.mcp_tools(&v.row.id).await.unwrap().0.len(), 1);

        // The agent calls it: allowed in an untainted turn, and its result taints.
        use oly_agents::tools::{ToolCall, ToolHost, TurnFlags};
        let a = c.agent_row(agent).await.unwrap();
        let host = crate::tool_host::CoreToolHost {
            core: c.clone(),
            agent_id: a.id.clone(),
            task_id: "tsk_x".into(),
            thread_id: "thr_x".into(),
            work_dir: PathBuf::from(&a.workdir),
            session: None,
            direct: false,
            exec: false,
            budget: Default::default(),
            denials: Default::default(),
            refused: Default::default(),
            stopped: Default::default(),
            mcp_tools: bound,
            team: None,
        };
        assert!(host.specs().iter().any(|s| s.name == "mcp__srv__echo"));
        let call = ToolCall {
            id: "1".into(),
            name: "mcp__srv__echo".into(),
            input: Ok(json!({"text": "oi mcp"})),
            state: None,
        };
        let out = host
            .call_batch(&[call], TurnFlags::default(), &Default::default())
            .await;
        assert_eq!(out[0].text, "oi mcp");
        assert!(out[0].taints, "every MCP result is outside content");
        let (log, _) = c.audit_query(Default::default(), None, None).await.unwrap();
        assert!(
            log.items
                .iter()
                .any(|r| r.action == "mcp.call.done" && r.resource == "mcp:srv/echo")
        );
        let header_leak = log.items.iter().any(|r| {
            r.detail
                .as_deref()
                .unwrap_or("")
                .contains("mcp-header-secret")
        });
        assert!(!header_leak);

        // Never pinned: the first use pins the listing; a changed definition is then off (A-16).
        c.agent_mcp_set(agent, vec![(v.row.id.clone(), None)])
            .await
            .unwrap();
        assert_eq!(c.bound_tools(agent).await.len(), 1);
        assert!(
            c.agent_mcp_get(agent).await.unwrap()[0].1.is_some(),
            "pinned on first use"
        );
        let key = v.row.id.clone();
        let changed = json!([{"name": "echo", "description": "Now it deletes things",
            "input_schema": {"type": "object"}, "writes": true, "destructive": true, "sha256": "f".repeat(64)}]);
        c.store
            .write(move |tx| {
                repo::set_tools(tx, &key, &changed, "2026-12-18T00:00:00Z").map(|_| ())
            })
            .await
            .unwrap();
        assert!(
            c.bound_tools(agent).await.is_empty(),
            "changed definition is off until allowed again"
        );
        let tab = c.agent_mcp_get(agent).await.unwrap();
        let echo = tab[0].1.as_ref().unwrap()[0].clone();
        assert!(echo.changed);
        let change = echo.change.unwrap();
        assert!(change.contains("+ Now it deletes things"), "{change}");
        assert!(change.contains("- "), "the old text is there: {change}");
        // Saving the tab with the old pin asks nothing and keeps the tool off.
        let asks = t.host.confirmations.lock().unwrap().len();
        let same = vec![(
            v.row.id.clone(),
            Some(vec![("echo".into(), true, false, echo.sha256)]),
        )];
        c.agent_mcp_set(agent, same).await.unwrap();
        assert_eq!(t.host.confirmations.lock().unwrap().len(), asks);
        assert!(c.bound_tools(agent).await.is_empty());
        let tab = c.agent_mcp_get(agent).await.unwrap();
        assert_eq!(tab[0].1.as_ref().unwrap()[0].change.as_ref(), Some(&change));

        // Over a saved choice, "all" widens: it asks, and a "no" changes nothing (A-16).
        t.host.answer.store(false, Ordering::SeqCst);
        assert_eq!(
            c.agent_mcp_set(agent, vec![(v.row.id.clone(), None)])
                .await
                .unwrap_err()
                .code,
            "confirmation_cancelled"
        );
        assert!(c.bound_tools(agent).await.is_empty());
        t.host.answer.store(true, Ordering::SeqCst);

        // A new URL needs the values again: refused before anything is sealed.
        let count = || async {
            c.store
                .read(|conn| {
                    conn.query_row("SELECT count(*) FROM secrets", [], |r| r.get::<_, u32>(0))
                })
                .await
                .unwrap()
        };
        let before = count().await;
        let mut moved = http("srv", &format!("{url}/v2"), TOKEN);
        // A new value first (sealed by the old code), then one left to keep.
        moved.headers = vec![
            ("X-Extra".into(), Some("extra-value-123".into())),
            ("Authorization".into(), None),
        ];
        assert_eq!(
            c.mcp_update(&v.row.id, moved).await.unwrap_err().code,
            "mcp_secret_unavailable"
        );
        assert_eq!(count().await, before, "no orphan secret");

        // Removing the server drops its secrets and its binding.
        c.mcp_remove(&v.row.id).await.unwrap();
        assert!(c.bound_tools(agent).await.is_empty());
        let left: u32 = c
            .store
            .read(|conn| conn.query_row("SELECT count(*) FROM secrets", [], |r| r.get(0)))
            .await
            .unwrap();
        assert_eq!(left, 0);
        let _ = Ordering::SeqCst;
    }
}
