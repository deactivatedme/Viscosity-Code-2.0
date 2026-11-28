#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::Value;
use std::sync::Arc;
use tauri::{Emitter, Manager, State};
use vc_host::{Host, HostConfig};
use vc_protocol::RpcError;

#[tauri::command]
async fn rpc(host: State<'_, Arc<Host>>, method: String, params: Value) -> Result<Value, RpcError> {
    host.dispatch(&method, params).await
}

fn launch_path() -> Option<std::path::PathBuf> {
    let argument = std::env::args_os()
        .skip(1)
        .find(|argument| !argument.to_string_lossy().starts_with('-'))?;
    let resolved = std::path::Path::new(&argument).canonicalize().ok()?;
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
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        let packaged = app
            .path()
            .resolve("helpers/viscosityd", tauri::path::BaseDirectory::Resource)
            .ok();
        let development = cfg!(debug_assertions).then(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/release/viscosityd")
        });
        if let Some(binary) = packaged
            .into_iter()
            .chain(development)
            .find(|file| file.is_file())
        {
            configuration.binaries.insert("linux-x86_64".into(), binary);
        }
    }
    configuration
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
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .setup(|app| {
            let config = HostConfig {
                launch_path: launch_path(),
                data_dir: app.path().app_data_dir()?,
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
                    match next {
                        Ok(event) => {
                            if let Err(error) = app_handle.emit("host-event", event) {
                                tracing::warn!(%error, "Cannot forward host event");
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(count)) => {
                            tracing::warn!(count, "Webview lagged behind host events")
                        }
                    }
                }
            });
            app.manage(host);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![rpc])
        .run(tauri::generate_context!())?;
    Ok(())
}
