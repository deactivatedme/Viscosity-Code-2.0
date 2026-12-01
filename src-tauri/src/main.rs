#![forbid(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(debug_assertions)]
mod ui_smoke;
mod window_fit;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tauri::{
    Emitter, Manager,
    ipc::{Invoke, InvokeBody, InvokeError},
};
use vc_host::{ConnectionOrder, Host, HostConfig};
use vc_protocol::RpcError;

#[derive(Default)]
struct DesktopOrder(Mutex<HashMap<String, ConnectionOrder>>);

fn rpc(invoke: Invoke) -> bool {
    if invoke.message.command() != "rpc" {
        return false;
    }
    let InvokeBody::Json(payload) = invoke.message.payload() else {
        invoke
            .resolver
            .reject(RpcError::invalid_params("RPC input must be JSON"));
        return true;
    };
    let (Some(method), Some(params)) = (payload["method"].as_str(), payload.get("params")) else {
        invoke.resolver.reject(RpcError::invalid_params(
            "RPC method and params are required",
        ));
        return true;
    };
    #[cfg(debug_assertions)]
    if method == "host.smokeDiagnostics"
        && let Some(path) = std::env::var_os("VISCOSITY_SMOKE_DIAGNOSTICS")
    {
        let Some(mut data) = params.as_object().cloned() else {
            invoke
                .resolver
                .reject(RpcError::invalid_params("Expected a diagnostic object"));
            return true;
        };
        data.insert("pid".into(), std::process::id().into());
        data.insert(
            "webviewVersion".into(),
            tauri::webview_version().ok().into(),
        );
        match std::fs::write(path, serde_json::Value::Object(data).to_string()) {
            Ok(()) => invoke.resolver.resolve(()),
            Err(error) => invoke.resolver.reject(RpcError::io(error.to_string())),
        }
        return true;
    }
    let webview = invoke.message.webview_ref();
    #[cfg(debug_assertions)]
    let smoke = webview.try_state::<Arc<ui_smoke::UiSmoke>>();
    #[cfg(debug_assertions)]
    if let Some(smoke) = &smoke
        && matches!(
            method,
            "host.smokeMark" | "host.smokeDone" | "host.smokeFailure" | "host.smokeComplete"
        )
    {
        match smoke.invoke(method, params) {
            Ok(value) => invoke.resolver.resolve(value),
            Err(error) => invoke.resolver.reject(error),
        }
        return true;
    }
    #[cfg(debug_assertions)]
    let smoke_plan = if method == "host.hello" {
        smoke.map(|state| state.plan.clone())
    } else {
        None
    };
    let host = webview.state::<Arc<Host>>();
    let order = webview.state::<DesktopOrder>();
    let job = order
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(webview.label().into())
        .or_default()
        .dispatch(host.inner().clone(), method.into(), params.clone());
    invoke.resolver.respond_async(async move {
        let result = job.await.map_err(InvokeError::from)?;
        #[cfg(debug_assertions)]
        if let Some(plan) = smoke_plan {
            let mut result = result;
            result["smokePlan"] = plan;
            return Ok(result);
        }
        Ok(result)
    });
    true
}

fn launch_path() -> Option<std::path::PathBuf> {
    let argument = std::env::args_os()
        .skip(1)
        .find(|argument| !argument.to_string_lossy().starts_with('-'))?;
    let resolved = vc_platform::canonicalize(std::path::Path::new(&argument)).ok()?;
    resolved.is_dir().then_some(resolved)
}

fn remote_configuration(app: &tauri::App) -> vc_host::RemoteConfiguration {
    let mut configuration = vc_host::RemoteConfiguration {
        origins: [
            "tauri://localhost",
            "http://tauri.localhost",
            "https://tauri.localhost",
            "http://localhost:1420",
        ]
        .map(str::to_owned)
        .into(),
        ..Default::default()
    };
    // The helper runs on the server, so every desktop platform carries the Linux x86_64
    // build when its installer was given one (`scripts/dist.mjs`).
    let packaged = app
        .path()
        .resolve("helpers/viscosityd", tauri::path::BaseDirectory::Resource)
        .ok();
    // A development build on Linux x86_64 can use the daemon built beside it. On any other
    // desktop that file is a program for the desktop's own platform, not for the server.
    let development = cfg!(all(
        debug_assertions,
        target_os = "linux",
        target_arch = "x86_64"
    ))
    .then(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/release/viscosityd"));
    if let Some(binary) = packaged
        .into_iter()
        .chain(development)
        .find(|file| file.is_file())
    {
        configuration.binaries.insert("linux-x86_64".into(), binary);
    }
    configuration
}

/// What the webview is sent for one read of the event bus; `None` once the bus closed.
/// The bus is lossy by design: a read that skipped events becomes `host.eventsLost`, and
/// the UI refetches from its stream cursors.
fn forwarded(
    next: Result<vc_protocol::EventEnvelope, tokio::sync::broadcast::error::RecvError>,
) -> Option<vc_protocol::EventEnvelope> {
    use tokio::sync::broadcast::error::RecvError;
    match next {
        Ok(event) => Some(event),
        Err(RecvError::Closed) => None,
        Err(RecvError::Lagged(count)) => {
            tracing::warn!(count, "Webview lagged behind host events");
            Some(vc_protocol::EventEnvelope::events_lost(count))
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--permission-mcp")) {
        let endpoint = vc_agents::permission_mcp::endpoint_from_env()
            .ok_or_else(|| std::io::Error::other("Missing permission bridge endpoint"))?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(vc_agents::permission_mcp::run(endpoint))?;
        return Ok(());
    }
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("VISCOSITY_SMOKE_APP_LOG") {
        let file = std::fs::File::create(path)?;
        #[cfg(windows)]
        vc_platform::windows_process::redirect_stderr(&file)?;
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(Mutex::new(vc_secrets::Redacting(file)))
            .init();
        tracing::info!("Desktop smoke diagnostics enabled");
    }
    // Warnings and errors reach stderr in every build, through the one redactor.
    let _ = tracing_subscriber::fmt()
        .with_writer(|| vc_secrets::Redacting(std::io::stderr()))
        .try_init();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .setup(|app| {
            #[cfg(debug_assertions)]
            if let Some(smoke) = ui_smoke::UiSmoke::load()? {
                app.manage(Arc::new(smoke));
            }
            let config = HostConfig {
                launch_path: launch_path(),
                data_dir: match std::env::var_os("VISCOSITY_DATA_DIR") {
                    Some(path) if !path.is_empty() => std::path::PathBuf::from(path),
                    _ => app.path().app_data_dir()?,
                },
                allowed_roots: None,
                host_version: env!("CARGO_PKG_VERSION").into(),
                remote: remote_configuration(app),
            };
            let host = Host::new(config)?;
            let mut events = host.subscribe();
            let mut search = host.subscribe_search();
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let next = tokio::select! {
                        event = events.recv() => event,
                        event = search.recv() => match event {
                            Some(event) => Ok(event),
                            None => break,
                        }
                    };
                    let Some(event) = forwarded(next) else { break };
                    if let Err(error) = app_handle.emit("host-event", event) {
                        tracing::warn!(%error, "Cannot forward host event");
                    }
                }
            });
            app.manage(host);
            app.manage(DesktopOrder::default());
            let config = app
                .config()
                .app
                .windows
                .iter()
                .find(|window| window.label == "main")
                .ok_or_else(|| std::io::Error::other("Main window configuration is missing"))?;
            #[allow(unused_mut)]
            let mut window = tauri::WebviewWindowBuilder::from_config(app, config)?
                .visible(false)
                // The UI's own exports (blob: links) go to the Downloads folder; without a
                // handler macOS cancels every download. Nothing else is downloaded.
                .on_download(|_, event| match event {
                    tauri::webview::DownloadEvent::Requested { url, .. } => url.scheme() == "blob",
                    _ => true,
                });
            // The UI draws its own title bar. Windows and Linux get a frameless window
            // (tauri-runtime-wry keeps edge resizing for undecorated resizable windows; on
            // Windows the shadow also restores the native border and Windows 11 rounding).
            // macOS keeps its native traffic lights over an overlay title bar.
            #[cfg(not(target_os = "macos"))]
            {
                window = window.decorations(false).shadow(true);
            }
            #[cfg(target_os = "macos")]
            {
                window = window
                    .title_bar_style(tauri::TitleBarStyle::Overlay)
                    .hidden_title(true)
                    .traffic_light_position(tauri::LogicalPosition::new(16.0, 20.0));
            }
            #[cfg(windows)]
            if vc_platform::windows_process::apps_use_light_theme().unwrap_or(false) {
                window = window.background_color(tauri::window::Color(255, 255, 255, 255));
            }
            #[cfg(debug_assertions)]
            {
                let streaming = std::env::var_os("VISCOSITY_SMOKE_DIAGNOSTICS").is_some();
                if streaming || app.try_state::<Arc<ui_smoke::UiSmoke>>().is_some() {
                    window = window.initialization_script(format!(
                        "window.__vcSmokeStreaming = {streaming};\n{}",
                        include_str!("smoke-init.js")
                    ));
                }
            }
            let window = window.build()?;
            window_fit::fit(&window, config)?;
            Ok(())
        })
        .invoke_handler(rpc)
        .build(tauri::generate_context!())?
        .run(|app, event| {
            // The host's agents, tasks and terminals end with the app.
            if let tauri::RunEvent::Exit = event
                && let Some(host) = app.try_state::<Arc<Host>>()
            {
                host.shutdown();
            }
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::forwarded;
    use vc_protocol::EventEnvelope;

    #[tokio::test]
    async fn a_lagging_webview_is_told_how_many_events_it_lost_and_keeps_receiving() {
        let (bus, mut events) = tokio::sync::broadcast::channel(2);
        for index in 0..5 {
            let event = EventEnvelope {
                event: "agents.event".into(),
                payload: serde_json::json!(index),
            };
            assert!(bus.send(event).is_ok());
        }
        let lost = forwarded(events.recv().await).unwrap();
        assert_eq!(lost.event, "host.eventsLost");
        assert_eq!(lost.payload, serde_json::json!({ "count": 3 }));
        // The forwarder goes on with what the bus still holds.
        assert_eq!(forwarded(events.recv().await).unwrap().payload, 3);
        assert_eq!(forwarded(events.recv().await).unwrap().payload, 4);
        drop(bus);
        assert!(forwarded(events.recv().await).is_none());
    }
}
