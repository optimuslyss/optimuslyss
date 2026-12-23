//! Optimuslyss desktop host (Tauri v2). Only hosts: no business logic here (SRS §2.2).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use oly_api::{ApiError, Core};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{Manager, Runtime, Url, Webview, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;

// One `#[tauri::command]` per `oly-api` catalog command, plus `invoke_handler()`.
oly_api::tauri_commands!();

/// Native dialogs and the system browser for the core.
struct DesktopHost(tauri::AppHandle);

impl oly_core::Host for DesktopHost {
    fn confirm(
        &self,
        title: String,
        message: String,
    ) -> Pin<Box<dyn Future<Output = Result<bool, ApiError>> + Send + '_>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.0
            .dialog()
            .message(message)
            .title(title)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Confirmar".into(),
                "Cancelar".into(),
            ))
            .show(move |ok| {
                let _ = tx.send(ok);
            });
        Box::pin(async move { rx.await.map_err(|_| ApiError::new("internal")) })
    }

    fn open_url(&self, url: &str) -> Result<(), ApiError> {
        self.0
            .opener()
            .open_url(url, None::<&str>)
            .map_err(|_| ApiError::new("internal"))
    }

    fn pick_folder(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<Option<std::path::PathBuf>, ApiError>> + Send + '_>>
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.0.dialog().file().pick_folder(move |picked| {
            let _ = tx.send(picked.and_then(|p| p.into_path().ok()));
        });
        Box::pin(async move { rx.await.map_err(|_| ApiError::new("internal")) })
    }

    /// The core checked it is an agent's folder or a granted one, never a file.
    fn reveal_folder(&self, path: &std::path::Path) -> Result<(), ApiError> {
        self.0
            .opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(|_| ApiError::new("internal"))
    }
}

/// The webview stays on the app's own origin (req. 16, S-15): links leave only
/// through `app.open_external`. The Vite dev server is allowed in debug builds.
fn allowed_navigation(url: &Url) -> bool {
    let target = (url.scheme(), url.host_str(), url.port());
    // The app origin is `http://tauri.localhost` on Windows, `tauri://localhost` elsewhere.
    let app = if cfg!(windows) {
        ("http", Some("tauri.localhost"), None)
    } else {
        ("tauri", Some("localhost"), None)
    };
    target == app
        || cfg!(debug_assertions)
            && matches!(
                (url.scheme(), url.host_str(), url.port()),
                ("http", Some("localhost"), Some(5173))
            )
}

/// A reloaded page subscribes again; until then nothing goes to the old one (plan §3).
fn forget_subscription<R: Runtime>(webview: &Webview<R>) {
    if let Some(core) = webview.try_state::<Arc<Core>>() {
        core.hub()
            .unsubscribe(&format!("tauri:{}", webview.label()));
    }
}

fn setup(app: &mut tauri::App, redactor: oly_core::oly_secrets::Redactor) -> tauri::Result<()> {
    let config = oly_core::CoreConfig {
        data_dir: app.path().app_data_dir()?,
        master_key: oly_core::oly_secrets::MasterKeySource::OsKeyring,
        key_store: None,
        host: Arc::new(DesktopHost(app.handle().clone())),
        connector: oly_core::default_connector(),
        redactor,
    };
    match tauri::async_runtime::block_on(Core::start(config)) {
        Ok(core) => {
            app.manage(core);
        }
        Err(e) => {
            // E.g. another instance holds the data folder: say so and quit.
            tracing::error!(error = %e, "core did not start");
            let handle = app.handle().clone();
            app.dialog()
                .message(e.to_string())
                .title("Optimuslyss")
                .kind(MessageDialogKind::Error)
                .show(move |_| handle.exit(1));
            return Ok(());
        }
    }
    let window = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .cloned()
        .expect("tauri.conf.json declares the main window");
    WebviewWindowBuilder::from_config(app, &window)?
        .on_navigation(allowed_navigation)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()?;
    Ok(())
}

fn main() {
    // Before any thread or file (req. 21, 25).
    oly_core::harden_process();
    oly_core::limit_heaps();
    let redactor = oly_core::oly_secrets::Redactor::new();
    oly_core::init_logging(&redactor);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(invoke_handler())
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Started {
                forget_subscription(webview);
            }
        })
        .setup(move |app| Ok(setup(app, redactor)?))
        .run(tauri::generate_context!())
        .expect("failed to run the Tauri app");
}

#[cfg(test)]
mod tests {
    use super::*;
    use oly_core::fake::{TestCore, transcript};
    use serde_json::{Value, json};
    use std::sync::Mutex;
    use std::time::Duration;
    use tauri::ipc::{Channel, InvokeResponseBody};
    use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder};
    use tauri::{WebviewWindow, ipc::InvokeBody, webview::InvokeRequest};

    struct Mock {
        window: WebviewWindow<MockRuntime>,
        t: TestCore,
    }

    fn window(label: &str) -> Mock {
        let t = tauri::async_runtime::block_on(TestCore::start());
        let app = mock_builder()
            .invoke_handler(invoke_handler())
            .manage(t.core.clone())
            .build(tauri::generate_context!())
            .unwrap();
        let window = WebviewWindowBuilder::new(&app, label, Default::default())
            .build()
            .unwrap();
        Mock { window, t }
    }

    fn invoke(w: &WebviewWindow<MockRuntime>, cmd: &str, body: Value) -> Result<Value, Value> {
        let url = if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        };
        get_ipc_response(
            w,
            InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: url.parse().unwrap(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .map(|b| b.deserialize::<Value>().unwrap())
    }

    fn hello() -> Value {
        json!({"params": {"protocol_version": 1, "client": "test"}})
    }

    #[test]
    fn app_hello_over_ipc() {
        let m = window("main");
        let r = invoke(&m.window, "app_hello", hello()).unwrap();
        assert_eq!(r["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn stream_commands_take_a_channel() {
        let m = window("main");
        let params = json!({"topics": ["task.stream"]});
        let ok = invoke(
            &m.window,
            "app_subscribe",
            json!({"params": params, "onEvent": "__CHANNEL__:1"}),
        )
        .unwrap();
        assert_eq!(ok["topics"], json!(["task.stream"]));
        // Without it Tauri refuses the arguments before the command runs.
        let err = invoke(&m.window, "app_subscribe", json!({"params": params})).unwrap_err();
        assert!(err.as_str().is_some_and(|e| e.contains("onEvent")), "{err}");
    }

    /// The same turn as `oly-server`'s `turn_events_over_websocket`: the two
    /// transports must deliver the same events (plan §1, tests b4).
    #[test]
    fn turn_events_over_the_channel() {
        let m = window("main");
        let got: Arc<Mutex<Vec<oly_api::CoreEvent>>> = Arc::default();
        let g = got.clone();
        let channel = Channel::new(move |body| {
            if let InvokeResponseBody::Json(s) = body {
                g.lock().unwrap().push(serde_json::from_str(&s).unwrap());
            }
            Ok(())
        });
        let webview: Webview<MockRuntime> = m.window.as_ref().clone();
        let state = m.window.state::<Arc<Core>>();
        let params = oly_api::SubscribeParams {
            topics: oly_core::FAMILIES.map(String::from).to_vec(),
        };
        tauri::async_runtime::block_on(app_subscribe(webview, state, params, channel)).unwrap();
        let found = invoke(
            &m.window,
            "provider_detect_local",
            json!({"params": {"endpoint": null}}),
        )
        .unwrap();
        let pid = found["providers"][0]["id"].clone();
        invoke(
            &m.window,
            "chat_send",
            json!({"params": {"thread_id": null, "text": "oi", "reasoning": null,
                "model": {"provider_id": pid, "model_id": "fake-model"}}}),
        )
        .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !got
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e.data, oly_api::EventData::UsageRecorded(_)))
        {
            assert!(std::time::Instant::now() < deadline, "no usage.recorded");
            std::thread::sleep(Duration::from_millis(5));
        }
        let events = got.lock().unwrap().clone();
        assert!(events.iter().all(|e| e.seq >= 1));
        assert_eq!(
            transcript(&events),
            oly_core::fake::expected_echo_transcript("oi")
        );
        // A reload (page load started) stops the delivery to the old page.
        forget_subscription(m.window.as_ref());
        let before = got.lock().unwrap().len();
        invoke(
            &m.window,
            "provider_detect_local",
            json!({"params": {"endpoint": null}}),
        )
        .unwrap();
        m.t.connector
            .set_local_owner(oly_core::SocketOwner::OtherUser(977));
        invoke(
            &m.window,
            "provider_detect_local",
            json!({"params": {"endpoint": null}}),
        )
        .unwrap();
        assert_eq!(got.lock().unwrap().len(), before, "tauri:main unsubscribed");
    }

    #[test]
    fn other_windows_are_denied() {
        // The capability only covers `main`; the ACL refuses before the arguments are read.
        let m = window("other");
        for c in oly_api::COMMANDS {
            let err = invoke(&m.window, c.tauri, hello()).unwrap_err();
            assert!(
                err.as_str().is_some_and(|e| e.contains("not allowed")),
                "{}: {err}",
                c.tauri
            );
        }
    }

    #[test]
    fn capability_grants_exactly_the_catalog_commands() {
        // Equality, not inclusion: nothing beyond the catalog (threat model M1, S-18).
        let cap: Value = serde_json::from_str(include_str!("../capabilities/main.json")).unwrap();
        let mut perms: Vec<&str> = cap["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap())
            .collect();
        let mut want: Vec<String> = oly_api::COMMANDS
            .iter()
            .map(|c| format!("allow-{}", c.tauri.replace('_', "-")))
            .collect();
        perms.sort_unstable();
        want.sort_unstable();
        assert_eq!(perms, want);
    }

    /// S-19 / req. 20: the CSP of SRS §11.2 plus `base-uri` and `form-action`,
    /// prototypes frozen, and nothing that loosens it.
    #[test]
    fn csp_matches_the_srs() {
        let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let security = &conf["app"]["security"];
        assert_eq!(security["freezePrototype"], true);
        assert!(
            security
                .get("dangerousDisableAssetCspModification")
                .is_none()
        );
        let csp = security["csp"].as_str().unwrap();
        let directives: Vec<&str> = csp.split(';').map(str::trim).collect();
        for want in [
            "default-src 'self'",
            "script-src 'self' 'wasm-unsafe-eval'",
            "style-src 'self' 'unsafe-inline'",
            "img-src 'self' data: blob: asset: http://asset.localhost",
            "connect-src 'self' ipc: http://ipc.localhost",
            "object-src 'none'",
            "frame-ancestors 'none'",
            "base-uri 'none'",
            "form-action 'none'",
        ] {
            assert!(directives.contains(&want), "missing `{want}` in {csp}");
        }
        assert!(!csp.contains("'unsafe-eval'") && !csp.contains("https:") && !csp.contains('*'));
        let http: Vec<&str> = csp
            .split(|c: char| c == ';' || c.is_whitespace())
            .filter(|t| t.starts_with("http:"))
            .collect();
        assert!(
            http.iter()
                .all(|t| matches!(*t, "http://ipc.localhost" | "http://asset.localhost")),
            "{http:?}"
        );
    }

    #[test]
    fn navigation_stays_on_the_app_origin() {
        let ok = |u: &str| allowed_navigation(&u.parse().unwrap());
        assert_eq!(ok("tauri://localhost/index.html"), !cfg!(windows));
        assert_eq!(ok("http://tauri.localhost/#/threads"), cfg!(windows));
        assert!(ok("http://localhost:5173/"), "dev server in debug builds");
        for bad in [
            "https://evil.example/",
            "http://localhost:5174/",
            "tauri://evil/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
        ] {
            assert!(!ok(bad), "{bad}");
        }
        // The main window is built in `setup`, with these guards.
        let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["app"]["windows"][0]["create"], false);
        assert_eq!(conf["build"]["devUrl"], "http://localhost:5173");
    }

    /// `cargo test -p oly-desktop --release -- --ignored --nocapture ipc_latency`
    /// Host side only (ACL, routing, serde, command); the webview hop is not included.
    #[test]
    #[ignore]
    fn ipc_latency() {
        let m = window("main");
        let mut ms: Vec<f64> = (0..2000)
            .map(|_| {
                let t = std::time::Instant::now();
                invoke(&m.window, "app_hello", hello()).unwrap();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        ms.sort_by(f64::total_cmp);
        println!(
            "ipc app_hello n=2000 p50={:.3}ms p95={:.3}ms p99={:.3}ms",
            ms[1000], ms[1900], ms[1980]
        );
    }
}
