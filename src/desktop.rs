use std::sync::Mutex;
use std::thread;

use crate::local_models::LocalModelManager;
use crate::text_extractor::{ExtractionEvent, MacOsTextExtractor, TextExtractor, TextSnapshot};
use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, State, WindowEvent,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

const DEFAULT_SHORTCUT: &str = "CommandOrControl+Shift+G";
const MAIN_WINDOW_LABEL: &str = "main";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppSnapshot {
    listening: bool,
    extractor_ready: bool,
    status: String,
    latest_text: Option<TextSnapshot>,
    shortcut: String,
    shortcut_hits: u64,
    event_count: u64,
}

struct AppState {
    snapshot: Mutex<AppSnapshot>,
}

impl AppState {
    fn new() -> Self {
        Self {
            snapshot: Mutex::new(AppSnapshot {
                listening: true,
                extractor_ready: false,
                status: "Starting text extractor…".into(),
                latest_text: None,
                shortcut: DEFAULT_SHORTCUT.into(),
                shortcut_hits: 0,
                event_count: 0,
            }),
        }
    }

    fn read(&self) -> AppSnapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

fn broadcast_state(app: &AppHandle) -> AppSnapshot {
    let snapshot = app.state::<AppState>().read();
    let _ = app.emit("app-state", snapshot.clone());
    snapshot
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn install_tray(app: &mut tauri::App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show Grammy", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Grammy", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &separator, &quit])?;

    let mut tray = TrayIconBuilder::with_id("grammy")
        .tooltip("Grammy — writing assistant")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }

    tray.build(app)?;
    Ok(())
}

fn request_rewrite(app: &AppHandle) -> AppSnapshot {
    {
        let state = app.state::<AppState>();
        let mut snapshot = state
            .snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        snapshot.shortcut_hits += 1;
        snapshot.status = if snapshot.latest_text.is_some() {
            "Rewrite requested for the captured text".into()
        } else {
            "Rewrite requested; waiting for editable text".into()
        };
    }

    let snapshot = broadcast_state(app);
    let _ = app.emit("rewrite-requested", snapshot.shortcut_hits);
    snapshot
}

fn start_text_extractor(app: AppHandle) {
    thread::spawn(move || {
        let mut extractor = match MacOsTextExtractor::new() {
            Ok(extractor) => {
                {
                    let state = app.state::<AppState>();
                    let mut snapshot = state
                        .snapshot
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    snapshot.extractor_ready = true;
                    snapshot.status = "Listening for editable text".into();
                }
                broadcast_state(&app);
                extractor
            }
            Err(error) => {
                {
                    let state = app.state::<AppState>();
                    let mut snapshot = state
                        .snapshot
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    snapshot.status = format!("Text extractor could not start: {error}");
                }
                broadcast_state(&app);
                return;
            }
        };

        loop {
            match extractor.poll() {
                Ok(events) => {
                    for event in events {
                        match event {
                            ExtractionEvent::TextChanged(text) => {
                                let should_emit = {
                                    let state = app.state::<AppState>();
                                    let mut snapshot = state
                                        .snapshot
                                        .lock()
                                        .unwrap_or_else(|poisoned| poisoned.into_inner());

                                    if snapshot.listening {
                                        snapshot.event_count += 1;
                                        snapshot.status =
                                            format!("Captured text from {}", text.application);
                                        snapshot.latest_text = Some(text);
                                        true
                                    } else {
                                        false
                                    }
                                };

                                if should_emit {
                                    broadcast_state(&app);
                                }
                            }
                            ExtractionEvent::Status(message) => {
                                {
                                    let state = app.state::<AppState>();
                                    let mut snapshot = state
                                        .snapshot
                                        .lock()
                                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                                    snapshot.status = message;
                                }
                                broadcast_state(&app);
                            }
                        }
                    }
                }
                Err(error) => {
                    {
                        let state = app.state::<AppState>();
                        let mut snapshot = state
                            .snapshot
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        snapshot.status = format!("Text extractor error: {error}");
                    }
                    broadcast_state(&app);
                }
            }

            thread::sleep(extractor.poll_interval());
        }
    });
}

#[tauri::command]
fn get_app_state(state: State<'_, AppState>) -> AppSnapshot {
    state.read()
}

#[tauri::command]
fn set_listening(app: AppHandle, state: State<'_, AppState>, enabled: bool) -> AppSnapshot {
    {
        let mut snapshot = state
            .snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        snapshot.listening = enabled;
        snapshot.status = if enabled {
            "Listening resumed".into()
        } else {
            "Listening paused".into()
        };
    }
    broadcast_state(&app)
}

#[tauri::command]
fn trigger_primary_action(app: AppHandle) -> AppSnapshot {
    request_rewrite(&app)
}

#[tauri::command]
fn set_global_shortcut(
    app: AppHandle,
    state: State<'_, AppState>,
    shortcut: String,
) -> Result<AppSnapshot, String> {
    let shortcut = shortcut.trim();
    if shortcut.is_empty() || shortcut.len() > 80 {
        return Err("Enter a shortcut between 1 and 80 characters".into());
    }

    let previous = state.read().shortcut;
    if shortcut == previous {
        return Ok(state.read());
    }

    app.global_shortcut()
        .register(shortcut)
        .map_err(|error| format!("Could not register {shortcut}: {error}"))?;

    if let Err(error) = app.global_shortcut().unregister(previous.as_str()) {
        let _ = app.global_shortcut().unregister(shortcut);
        return Err(format!("Could not replace the existing shortcut: {error}"));
    }

    {
        let mut snapshot = state
            .snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        snapshot.shortcut = shortcut.into();
        snapshot.status = format!("Global shortcut changed to {shortcut}");
    }

    Ok(broadcast_state(&app))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .manage(AppState::new())
        .manage(LocalModelManager::default())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        request_rewrite(app);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            get_app_state,
            set_listening,
            trigger_primary_action,
            set_global_shortcut,
            crate::local_models::list_local_models,
            crate::local_models::download_local_model,
            crate::local_models::select_local_model
        ])
        .on_window_event(|window, event| {
            if window.label() == MAIN_WINDOW_LABEL
                && let WindowEvent::CloseRequested { api, .. } = event
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(|app| {
            install_tray(app)?;
            app.global_shortcut().register(DEFAULT_SHORTCUT)?;
            start_text_extractor(app.handle().clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Grammy");

    app.run(|app, event| {
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen {
            has_visible_windows,
            ..
        } = event
            && !has_visible_windows
        {
            show_main_window(app);
        }
    });
}
