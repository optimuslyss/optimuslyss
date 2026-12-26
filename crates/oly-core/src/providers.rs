//! Provider hub (HUB-01, HUB-02): keys, local servers, tests and status.

use std::sync::Arc;
use std::time::Duration;

use oly_domain::events::{EventData, ProviderStatusChange};
use oly_domain::{ApiError, Billing, ProviderKind, ProviderStatus, Vendor};
use oly_providers::{AddrClass, ModelProvider, RemoteModel, SocketOwner};
use oly_secrets::{SecretAad, SecretValue, dedup_mac};
use oly_store::repo::{providers, secrets};
use serde_json::json;

use crate::connector::{
    Client, ConnectRequest, ErrorContext, provider_error, vendor_label, vendor_name,
};
use crate::{Core, is_constraint, new_id, now_iso, store_err};

const SECRET_KIND: &str = "api_key";
/// `provider.add_api_key` / `provider.test` / `model.list` budget (plan §4).
const LIST_TIMEOUT: Duration = Duration::from_secs(15);

/// A provider row with the last 4 characters of its key, for `oly-api`.
#[derive(Debug, Clone)]
pub struct ProviderView {
    pub row: providers::Provider,
    pub key_hint: Option<String>,
    /// What was last found of the CLI (`kind = cli` only).
    pub cli: Option<oly_store::repo::cli_runtimes::CliRuntime>,
}

fn api_vendor(v: Vendor) -> bool {
    matches!(
        v,
        Vendor::Anthropic
            | Vendor::Openai
            | Vendor::Gemini
            | Vendor::Openrouter
            | Vendor::OpenaiCompat
    )
}

fn invalid(field: &str) -> ApiError {
    ApiError::new("invalid_params").with_param("field", field)
}

fn not_found() -> ApiError {
    ApiError::new("not_found").with_param("kind", "provider")
}

/// Key rules (req. 19): 8 to 512 printable ASCII characters, no space.
fn check_key(key: &str) -> Result<(), ApiError> {
    if (8..=512).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic()) {
        Ok(())
    } else {
        Err(invalid("key"))
    }
}

fn check_label(label: &str) -> Result<(), ApiError> {
    if label.chars().count() <= 100 {
        Ok(())
    } else {
        Err(invalid("label"))
    }
}

impl Core {
    pub async fn provider_list(&self) -> Result<Vec<ProviderView>, ApiError> {
        self.store
            .read(|c| {
                providers::list(c)?
                    .into_iter()
                    .map(|row| view(c, row))
                    .collect()
            })
            .await
            .map_err(store_err)
    }

    /// `provider.add_api_key`: tests the key with the model list and saves only
    /// if it works. With `provider_id`, pastes the key again for that provider,
    /// keeping its id and origin (D-2).
    pub async fn provider_add_api_key(
        &self,
        provider_id: Option<String>,
        vendor: Vendor,
        label: String,
        base_url: Option<String>,
        key: String,
    ) -> Result<ProviderView, ApiError> {
        let key = SecretValue::new(key);
        check_key(key.expose())?;
        check_label(&label)?;
        if !api_vendor(vendor) {
            return Err(invalid("vendor"));
        }
        // From here on the key is hidden from every log, error and event (req. 8).
        let _ = self.redactor.add(&key);
        let existing = match &provider_id {
            Some(id) => {
                let p = self.provider(id).await?;
                if p.vendor != vendor || p.kind != ProviderKind::Api {
                    return Err(invalid("vendor"));
                }
                Some(p)
            }
            None => None,
        };
        let endpoint = self.connector.endpoint(
            vendor,
            existing
                .as_ref()
                .map_or(base_url.as_deref(), |p| p.base_url.as_deref()),
        )?;
        let (keys, new_key) = self.vault.keys_for_write().await?;
        if new_key {
            self.vault_changed().await;
        }
        let mac = dedup_mac(&keys.master, &endpoint.origin, &key);
        let own_secret = existing.as_ref().and_then(|p| p.secret_id.clone());
        let m = mac.clone();
        let dup = self
            .store
            .read(move |c| secrets::find_by_dedup_mac(c, &m))
            .await
            .map_err(store_err)?;
        if dup.is_some() && dup != own_secret {
            let list = self.store.read(providers::list).await.map_err(store_err)?;
            let label = list
                .into_iter()
                .find(|p| p.secret_id == dup)
                .map(|p| p.label);
            let err = ApiError::new("duplicate_provider");
            return Err(match label {
                Some(l) => err.with_param("label", l),
                None => err,
            });
        }
        let cx = ErrorContext {
            vendor,
            host: endpoint.host.clone(),
            local: false,
            adding: true,
            after_first_byte: false,
        };
        let pin = existing.as_ref().and_then(address_class);
        let client = self
            .connect(
                vendor,
                &endpoint.base_url,
                Some(SecretValue::new(key.expose().to_owned())),
                pin,
            )
            .map_err(|e| provider_error(&e, &cx))?;
        list_models(&*client.model, &cx, &self.redactor).await?;
        let pinned = (client.pinned)();

        let secret_id = own_secret.unwrap_or_else(|| new_id("sec"));
        let sealed = keys
            .envelope
            .seal(
                &SecretAad {
                    instance_id: self.vault.instance_id(),
                    secret_id: &secret_id,
                    kind: SECRET_KIND,
                    key_version: keys.version,
                    bound_origin: &endpoint.origin,
                },
                &key,
            )
            .map_err(|_| ApiError::new("internal"))?;
        let chars: Vec<char> = key.expose().chars().collect();
        let label = match label.trim() {
            "" => vendor_label(vendor).to_owned(),
            l => l.to_owned(),
        };
        let secret = secrets::NewSecret {
            id: secret_id.clone(),
            kind: SECRET_KIND.into(),
            label: label.clone(),
            nonce: sealed.nonce.to_vec(),
            ciphertext: sealed.ciphertext,
            key_version: keys.version,
            fingerprint: chars[chars.len() - 4..].iter().collect(),
            dedup_mac: Some(mac),
        };
        let id = existing
            .as_ref()
            .map_or_else(|| new_id("prv"), |p| p.id.clone());
        let row = providers::NewProvider {
            id: id.clone(),
            kind: ProviderKind::Api,
            vendor,
            billing: Billing::Metered,
            label,
            base_url: Some(endpoint.base_url),
            secret_id: Some(secret_id),
            status: ProviderStatus::Connected,
            status_detail: None,
            config: json!({"address_class": pinned}),
        };
        let repaste = existing.is_some();
        let saved = self
            .store
            .write(move |tx| {
                if repaste {
                    secrets::replace(tx, &secret)?;
                    providers::set_status(tx, &row.id, ProviderStatus::Connected, None)?;
                } else {
                    secrets::insert(tx, &secret)?;
                    providers::insert(tx, &row)?;
                }
                Ok(())
            })
            .await;
        match saved {
            Err(e) if is_constraint(&e) => return Err(ApiError::new("duplicate_provider")),
            other => other.map_err(store_err)?,
        }
        self.publish_status(&id, ProviderStatus::Connected, None);
        self.provider_view(&id).await
    }

    /// `provider.detect_local`: probes, then adds or updates what answered.
    /// Same OS user → `connected`; another user or unknown → `detected` (D6).
    pub async fn provider_detect_local(
        &self,
        endpoint: Option<(Vendor, String, u16)>,
    ) -> Result<Vec<ProviderView>, ApiError> {
        if let Some((v, _, _)) = &endpoint
            && !matches!(v, Vendor::Ollama | Vendor::Lmstudio)
        {
            return Err(invalid("vendor"));
        }
        let found = self.connector.detect_local(endpoint).await?;
        let known = self.store.read(providers::list).await.map_err(store_err)?;
        let mut ids = Vec::new();
        for f in found {
            let auto = f.owner == SocketOwner::SameUser;
            match known
                .iter()
                .find(|p| p.vendor == f.vendor && p.base_url.as_deref() == Some(&f.base_url))
            {
                Some(p) => {
                    let status = if self.owner_ok(p, f.owner, false) {
                        ProviderStatus::Connected
                    } else {
                        ProviderStatus::Detected
                    };
                    if auto && p.config["auto"] != true {
                        let id = p.id.clone();
                        self.store
                            .write(move |tx| merge_config(tx, &id, &json!({"auto": true})))
                            .await
                            .map_err(store_err)?;
                    }
                    if p.status != status {
                        self.set_status(&p.id, status, None).await?;
                    }
                    ids.push(p.id.clone());
                }
                None => {
                    let row = providers::NewProvider {
                        id: new_id("prv"),
                        kind: ProviderKind::Local,
                        vendor: f.vendor,
                        billing: Billing::Local,
                        label: vendor_label(f.vendor).into(),
                        base_url: Some(f.base_url),
                        secret_id: None,
                        status: if auto {
                            ProviderStatus::Connected
                        } else {
                            ProviderStatus::Detected
                        },
                        status_detail: None,
                        config: json!({"auto": auto}),
                    };
                    let (id, status) = (row.id.clone(), row.status);
                    self.store
                        .write(move |tx| providers::insert(tx, &row))
                        .await
                        .map_err(store_err)?;
                    self.publish_status(&id, status, None);
                    ids.push(id);
                }
            }
        }
        let mut out = Vec::new();
        for id in ids {
            out.push(self.provider_view(&id).await?);
        }
        Ok(out)
    }

    /// `provider.test`: the free call again; updates and returns the status.
    /// On a `detected` local server it is also the owner's confirmation (S-16).
    pub async fn provider_test(&self, id: &str) -> Result<ProviderView, ApiError> {
        let p = self.provider(id).await?;
        if p.kind == ProviderKind::Cli {
            return self.provider_cli_verify(id).await;
        }
        match self.client(&p).await {
            Ok((client, cx)) => match list_models(&*client.model, &cx, &self.redactor).await {
                Ok(_) => {
                    let mut patch = json!({"address_class": (client.pinned)()});
                    if p.kind == ProviderKind::Local {
                        // The owner's confirmation (S-16) holds for the UID seen now.
                        let base = p.base_url.as_deref().unwrap_or_default();
                        match self.connector.local_owner(base).await {
                            SocketOwner::OtherUser(uid) => patch["confirmed_uid"] = uid.into(),
                            SocketOwner::Unknown => {
                                self.session_confirmed
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .insert(p.id.clone());
                            }
                            SocketOwner::SameUser => patch["auto"] = true.into(),
                        }
                    }
                    let id = p.id.clone();
                    self.store
                        .write(move |tx| merge_config(tx, &id, &patch))
                        .await
                        .map_err(store_err)?;
                    self.set_status(&p.id, ProviderStatus::Connected, None)
                        .await?;
                }
                Err(e) => {
                    self.set_status(&p.id, ProviderStatus::Error, Some(e.code))
                        .await?;
                }
            },
            Err(e) if e.code == "key_lost" => {
                self.set_status(&p.id, ProviderStatus::KeyLost, None)
                    .await?;
            }
            Err(e) => return Err(e),
        }
        self.provider_view(id).await
    }

    /// `provider.remove` ★: after the native confirmation, deletes the provider
    /// and its secret in one transaction. Usage history stays (CUS-01).
    pub async fn provider_remove(&self, id: &str) -> Result<(), ApiError> {
        let p = self.provider(id).await?;
        let ok = self
            .host
            .confirm(
                "Remover provedor?".into(),
                format!(
                    "\"{}\" e a chave dele serão apagados. O histórico de uso continua.",
                    p.label
                ),
            )
            .await?;
        if !ok {
            return Err(ApiError::new("cancelled_by_user"));
        }
        let id = id.to_owned();
        self.store
            .write(move |tx| providers::delete(tx, &id))
            .await
            .map_err(store_err)?;
        Ok(())
    }

    /// `model.list`: the endpoint's live list; `oly-api` joins it with the catalog.
    pub async fn models(&self, id: &str) -> Result<(Vendor, Vec<RemoteModel>), ApiError> {
        let p = self.provider(id).await?;
        // A CLI has no model endpoint the app may call (§8.1): the catalog's list.
        if p.kind == ProviderKind::Cli {
            let models = self
                .catalog
                .models(p.vendor)
                .iter()
                .map(|m| RemoteModel {
                    id: m.id.clone(),
                    label: Some(m.label.clone()),
                    context_window: m.context_window,
                })
                .collect();
            return Ok((p.vendor, models));
        }
        let (client, cx) = self.client(&p).await?;
        Ok((
            p.vendor,
            list_models(&*client.model, &cx, &self.redactor).await?,
        ))
    }

    pub(crate) async fn provider(&self, id: &str) -> Result<providers::Provider, ApiError> {
        let id = id.to_owned();
        self.store
            .read(move |c| providers::get(c, &id))
            .await
            .map_err(store_err)?
            .ok_or_else(not_found)
    }

    pub(crate) async fn provider_view(&self, id: &str) -> Result<ProviderView, ApiError> {
        let id = id.to_owned();
        self.store
            .read(move |c| providers::get(c, &id)?.map(|row| view(c, row)).transpose())
            .await
            .map_err(store_err)?
            .ok_or_else(not_found)
    }

    /// A client with the stored key opened (local: no key).
    pub(crate) async fn client(
        &self,
        p: &providers::Provider,
    ) -> Result<(Client, ErrorContext), ApiError> {
        let base_url = p.base_url.clone().unwrap_or_default();
        let endpoint = self.connector.endpoint(p.vendor, Some(&base_url))?;
        let key = match &p.secret_id {
            Some(sid) => Some(self.open_secret(sid, &endpoint.origin).await?),
            None => None,
        };
        let cx = ErrorContext {
            vendor: p.vendor,
            host: endpoint.host,
            local: p.kind == ProviderKind::Local,
            adding: false,
            after_first_byte: false,
        };
        let client = self
            .connect(p.vendor, &endpoint.base_url, key, address_class(p))
            .map_err(|e| provider_error(&e, &cx))?;
        Ok((client, cx))
    }

    /// With the catalog's reasoning mapping for this vendor (D11).
    fn connect(
        &self,
        vendor: Vendor,
        base_url: &str,
        key: Option<SecretValue>,
        address_class: Option<AddrClass>,
    ) -> Result<Client, oly_providers::ProviderError> {
        let catalog = self.catalog.clone();
        self.connector.connect(ConnectRequest {
            vendor,
            base_url,
            key,
            address_class,
            reasoning: Arc::new(move |model, effort| {
                let wire = catalog.model_meta(vendor, model)?.reasoning_wire(effort)?;
                Some(serde_json::Value::Object(wire.clone()))
            }),
        })
    }

    pub(crate) async fn open_secret(
        &self,
        secret_id: &str,
        origin: &str,
    ) -> Result<SecretValue, ApiError> {
        let keys = self.vault.keys()?;
        let sid = secret_id.to_owned();
        let row = self
            .store
            .read(move |c| secrets::get(c, &sid))
            .await
            .map_err(store_err)?
            .ok_or_else(|| ApiError::new("key_lost"))?;
        let nonce: [u8; 24] = row
            .nonce
            .as_slice()
            .try_into()
            .map_err(|_| ApiError::new("key_lost"))?;
        let value = keys
            .envelope
            .open(
                &SecretAad {
                    instance_id: self.vault.instance_id(),
                    secret_id: &row.id,
                    kind: &row.kind,
                    key_version: row.key_version,
                    bound_origin: origin,
                },
                &oly_secrets::Sealed {
                    nonce,
                    ciphertext: row.ciphertext,
                },
            )
            .map_err(|_| ApiError::new("key_lost"))?;
        let _ = self.redactor.add(&value);
        Ok(value)
    }

    /// After start or unlock: every stored key goes into the redactor; a key that
    /// does not open marks its provider `key_lost` (nothing is deleted, req. 2).
    pub(crate) async fn sync_secrets(&self) {
        let Ok(list) = self.store.read(providers::list).await else {
            return;
        };
        let locked = self.vault.keys().err().map(|e| e.code);
        for p in list.iter().filter(|p| p.secret_id.is_some()) {
            let lost = match locked.as_deref() {
                Some("key_lost") => true,
                Some(_) => continue, // locked: nothing to check yet
                None => {
                    let origin = self
                        .connector
                        .endpoint(p.vendor, p.base_url.as_deref())
                        .map(|e| e.origin)
                        .unwrap_or_default();
                    let sid = p.secret_id.as_deref().unwrap_or_default();
                    self.open_secret(sid, &origin).await.is_err()
                }
            };
            if lost && p.status != ProviderStatus::KeyLost {
                let _ = self.set_status(&p.id, ProviderStatus::KeyLost, None).await;
            }
        }
    }

    /// D6: whether a local server may be used without asking (again).
    /// - same user: yes;
    /// - another user: only the UID the owner confirmed with `provider.test`;
    /// - not verifiable (Windows): confirmed in this session; on Linux at turn time
    ///   it means nobody listens, so a server connected as ours just fails as unreachable.
    pub(crate) fn owner_ok(
        &self,
        p: &providers::Provider,
        owner: SocketOwner,
        at_turn: bool,
    ) -> bool {
        match owner {
            SocketOwner::SameUser => true,
            SocketOwner::OtherUser(uid) => p.config["confirmed_uid"].as_u64() == Some(uid.into()),
            SocketOwner::Unknown => {
                self.session_confirmed
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(&p.id)
                    || at_turn && cfg!(target_os = "linux") && p.config["auto"] == true
            }
        }
    }

    pub(crate) async fn set_status(
        &self,
        id: &str,
        status: ProviderStatus,
        detail: Option<String>,
    ) -> Result<(), ApiError> {
        let (i, d) = (id.to_owned(), detail.clone());
        self.store
            .write(move |tx| providers::set_status(tx, &i, status, d.as_deref()))
            .await
            .map_err(store_err)?;
        self.publish_status(id, status, detail);
        Ok(())
    }

    fn publish_status(&self, id: &str, status: ProviderStatus, detail: Option<String>) {
        self.hub.publish(
            "provider.status",
            now_iso(),
            EventData::ProviderStatus(ProviderStatusChange {
                provider_id: id.to_owned(),
                status,
                detail,
            }),
        );
    }
}

async fn list_models(
    client: &dyn ModelProvider,
    cx: &ErrorContext,
    redactor: &oly_secrets::Redactor,
) -> Result<Vec<RemoteModel>, ApiError> {
    match tokio::time::timeout(LIST_TIMEOUT, client.list_models()).await {
        // A local server with nothing pulled cannot answer a turn (plan §4).
        Ok(Ok(models)) if models.is_empty() && cx.local => {
            Err(ApiError::new("local_no_models").with_param("host", &cx.host))
        }
        Ok(Ok(models)) => Ok(models),
        Ok(Err(e)) => {
            tracing::warn!(
                vendor = %vendor_name(cx.vendor),
                status = ?e.status,
                detail = %e.detail.redact_with(|t| redactor.redact(t)),
                "model list failed"
            );
            Err(provider_error(&e, cx))
        }
        Err(_) => {
            let mut err = ApiError::new("timeout").with_param("host", &cx.host);
            err.retryable = true;
            Err(err)
        }
    }
}

fn view(c: &rusqlite::Connection, row: providers::Provider) -> rusqlite::Result<ProviderView> {
    let key_hint = match &row.secret_id {
        Some(sid) => secrets::get(c, sid)?.map(|s| s.fingerprint),
        None => None,
    };
    let cli = match row.kind {
        ProviderKind::Cli => oly_store::repo::cli_runtimes::get(c, &row.id)?,
        _ => None,
    };
    Ok(ProviderView { row, key_hint, cli })
}

/// The address class pinned at the first connection (S-11).
fn address_class(p: &providers::Provider) -> Option<AddrClass> {
    serde_json::from_value(p.config["address_class"].clone()).ok()
}

/// shortcut: `oly_store::repo::providers` has no config update yet; move it there.
fn merge_config(
    tx: &rusqlite::Connection,
    id: &str,
    patch: &serde_json::Value,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE providers SET config = json_patch(config, ?2) WHERE id = ?1",
        rusqlite::params![id, patch.to_string()],
    )
    .map(drop)
}
