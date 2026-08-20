use std::sync::{Arc, Mutex};
use std::thread;
use std::{fs, path::PathBuf};

use crate::grammar_agent::{DEFAULT_LIGHT_EDIT_SYSTEM_PROMPT, GrammarAgent};
use crate::llm::{LlamaCppLlm, ModelTarget};
use crate::local_models::{LocalModelManager, active_local_model};
use crate::text_extractor::{
    ExtractionEvent, MacOsTextExtractor, TextExtractor, TextSnapshot, replace_focused_text,
};
use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, State, WindowEvent,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

const DEFAULT_SHORTCUT: &str = "Alt+CommandOrControl+G";
const MAIN_WINDOW_LABEL: &str = "main";
const SETTINGS_FILENAME: &str = "settings.json";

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
    rewrite_in_progress: bool,
    latest_rewrite: Option<RewriteSnapshot>,
    rewrite_error: Option<String>,
    system_prompt: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RewriteSnapshot {
    request_id: u64,
    application: String,
    model_id: String,
    model_name: String,
    input: String,
    output: String,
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
                rewrite_in_progress: false,
                latest_rewrite: None,
                rewrite_error: None,
                system_prompt: DEFAULT_LIGHT_EDIT_SYSTEM_PROMPT.into(),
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

#[derive(serde::Deserialize, serde::Serialize)]
struct PersistedSettings {
    system_prompt: String,
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|directory| directory.join(SETTINGS_FILENAME))
        .map_err(|error| format!("Could not resolve the settings directory: {error}"))
}

fn load_settings(app: &AppHandle) -> Result<(), String> {
    let path = settings_path(app)?;
    let Ok(contents) = fs::read_to_string(path) else {
        return Ok(());
    };
    let settings: PersistedSettings = serde_json::from_str(&contents)
        .map_err(|error| format!("Could not read Grammy settings: {error}"))?;
    if settings.system_prompt.trim().is_empty() || settings.system_prompt.len() > 4_000 {
        return Err("The saved system prompt is empty or too long".into());
    }
    let state = app.state::<AppState>();
    state
        .snapshot
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .system_prompt = settings.system_prompt;
    Ok(())
}

fn save_settings(app: &AppHandle, system_prompt: &str) -> Result<(), String> {
    let path = settings_path(app)?;
    let directory = path
        .parent()
        .ok_or_else(|| "The settings path has no parent directory".to_string())?;
    fs::create_dir_all(directory)
        .map_err(|error| format!("Could not create the settings directory: {error}"))?;
    let contents = serde_json::to_string_pretty(&PersistedSettings {
        system_prompt: system_prompt.into(),
    })
    .map_err(|error| format!("Could not encode Grammy settings: {error}"))?;
    fs::write(path, contents).map_err(|error| format!("Could not save Grammy settings: {error}"))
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
    let job = {
        let state = app.state::<AppState>();
        let mut snapshot = state
            .snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        snapshot.shortcut_hits += 1;
        let request_id = snapshot.shortcut_hits;

        if snapshot.rewrite_in_progress {
            snapshot.status = "A light edit is already running".into();
            None
        } else if let Some(source) = snapshot.latest_text.clone() {
            if source.text.trim().is_empty() {
                snapshot.status = "Rewrite requested; the captured text is empty".into();
                snapshot.rewrite_error = Some("There is no captured text to rewrite".into());
                None
            } else {
                snapshot.rewrite_in_progress = true;
                snapshot.rewrite_error = None;
                snapshot.status = format!("Preparing a light edit for {}", source.application);
                Some((request_id, source, snapshot.system_prompt.clone()))
            }
        } else {
            snapshot.status = "Rewrite requested; waiting for editable text".into();
            snapshot.rewrite_error = Some("There is no captured text to rewrite".into());
            None
        }
    };

    let Some((request_id, source, system_prompt)) = job else {
        return broadcast_state(app);
    };

    let active_model = match active_local_model(app) {
        Ok(model) => model,
        Err(error) => {
            {
                let state = app.state::<AppState>();
                let mut snapshot = state
                    .snapshot
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                snapshot.rewrite_in_progress = false;
                snapshot.rewrite_error = Some(error.clone());
                snapshot.status = format!("Light edit unavailable: {error}");
            }
            return broadcast_state(app);
        }
    };

    {
        let state = app.state::<AppState>();
        let mut snapshot = state
            .snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        snapshot.status = format!("Light editing with {}", active_model.name);
    }

    let snapshot = broadcast_state(app);
    let _ = app.emit("rewrite-requested", snapshot.shortcut_hits);

    let task_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let model_target = ModelTarget {
            id: active_model.id.clone(),
            family: active_model.family.clone(),
            path: active_model.path.clone(),
        };
        let result = task_app
            .state::<GrammarAgent>()
            .light_edit(model_target, source.text.clone(), system_prompt)
            .and_then(|edit| replace_focused_text(&source, &edit.output).map(|_| edit));

        {
            let state = task_app.state::<AppState>();
            let mut snapshot = state
                .snapshot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            snapshot.rewrite_in_progress = false;

            match result {
                Ok(edit) => {
                    snapshot.latest_rewrite = Some(RewriteSnapshot {
                        request_id,
                        application: source.application.clone(),
                        model_id: edit.model_id,
                        model_name: active_model.name,
                        input: edit.input,
                        output: edit.output,
                    });
                    snapshot.rewrite_error = None;
                    snapshot.status = format!("Light edit applied to {}", source.application);
                }
                Err(error) => {
                    snapshot.rewrite_error = Some(error.clone());
                    snapshot.status = format!("Light edit failed: {error}");
                }
            }
        }

        let completed = broadcast_state(&task_app);
        let _ = task_app.emit("rewrite-completed", completed.latest_rewrite);
    });

    snapshot
}

#[tauri::command]
fn set_system_prompt(
    app: AppHandle,
    state: State<'_, AppState>,
    system_prompt: String,
) -> Result<AppSnapshot, String> {
    let system_prompt = system_prompt.trim().to_owned();
    if system_prompt.is_empty() || system_prompt.len() > 4_000 {
        return Err("Enter a system prompt between 1 and 4,000 characters".into());
    }
    save_settings(&app, &system_prompt)?;
    {
        let mut snapshot = state
            .snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        snapshot.system_prompt = system_prompt;
        snapshot.status = "System prompt updated".into();
    }
    Ok(broadcast_state(&app))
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
        .manage(GrammarAgent::new(Arc::new(LlamaCppLlm::default())))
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
            set_system_prompt,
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
            load_settings(&app.handle())?;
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
