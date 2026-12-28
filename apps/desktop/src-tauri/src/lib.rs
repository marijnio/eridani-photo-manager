use eridani_core::{
    events::emit_library_changed, scanner::invalidate_cloud_scan_cache,
    watcher::start_background_watchers,
};
use std::sync::Arc;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Manager, State,
};
use tauri_plugin_dialog::DialogExt;

struct ServerUrl(Arc<String>);

#[tauri::command]
fn get_server_url(state: State<'_, ServerUrl>) -> String {
    state.0.as_ref().clone()
}

#[tauri::command]
async fn pick_directory(app: tauri::AppHandle, default_path: Option<String>) -> Option<String> {
    let mut dialog = app.dialog().file();
    if let Some(p) = default_path {
        if !p.trim().is_empty() {
            dialog = dialog.set_directory(p);
        }
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    dialog.pick_folder(move |folder| {
        let _ = tx.send(folder.map(|f| f.to_string()));
    });
    rx.await.ok().flatten()
}

#[tauri::command]
async fn pick_file(app: tauri::AppHandle, default_path: Option<String>) -> Option<String> {
    let mut dialog = app.dialog().file();
    if let Some(p) = default_path {
        if !p.trim().is_empty() {
            let path = std::path::Path::new(&p);
            if let Some(parent) = path.parent() {
                if parent.is_dir() {
                    dialog = dialog.set_directory(parent);
                }
            }
        }
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    dialog.pick_file(move |file| {
        let _ = tx.send(file.map(|f| f.to_string()));
    });
    rx.await.ok().flatten()
}

fn spawn_embedded_server() -> String {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("eridani-embedded-server".to_string())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("Failed to start Tokio runtime");
            rt.block_on(async move {
                let _watcher = start_background_watchers();
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("Failed to bind ephemeral localhost port");
                let addr = listener
                    .local_addr()
                    .expect("Failed to read bound localhost address");
                let url = format!("http://{}", addr);
                let _ = tx.send(url);
                let _ = eridani_server::serve(listener).await;
            });
        })
        .expect("Failed to spawn embedded server thread");

    rx.recv().expect("Embedded server failed to report address")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let server_url = spawn_embedded_server();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(ServerUrl(Arc::new(server_url)))
        .invoke_handler(tauri::generate_handler![
            get_server_url,
            pick_directory,
            pick_file
        ])
        .setup(|app| {
            let open_item = MenuItem::with_id(app, "open", "Open Eridani", true, None::<&str>)?;
            let rescan_item =
                MenuItem::with_id(app, "rescan", "Rescan Library", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &rescan_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "rescan" => {
                        invalidate_cloud_scan_cache();
                        emit_library_changed("tray_rescan", None);
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app)?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Eridani desktop app");
}
