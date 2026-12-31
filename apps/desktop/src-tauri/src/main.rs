#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::Manager;

fn trigger_local_agent(path: &str) {
    let url = format!("http://127.0.0.1:8080{path}");
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new();
        if let Ok(rt) = rt {
            rt.block_on(async move {
                let _ = reqwest::Client::new().post(&url).send().await;
            });
        }
    });
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let show = MenuItem::with_id(app, "show", "Open MeshPool Dashboard", true, None::<&str>)?;
            let snooze = MenuItem::with_id(app, "snooze", "Snooze / Kill Switch (<1s)", true, None::<&str>)?;
            let resume = MenuItem::with_id(app, "resume", "Resume Node", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit MeshPool", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &snooze, &resume, &quit])?;

            TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("MeshPool — Owner-Controlled Compute Pool")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "snooze" => trigger_local_agent("/local/snooze"),
                    "resume" => trigger_local_agent("/local/resume"),
                    "quit" => {
                        trigger_local_agent("/local/kill");
                        app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running MeshPool Tauri app");
}
