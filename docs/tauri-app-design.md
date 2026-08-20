# Tauri App Design

Status: Implemented foundation  
Desktop framework: Tauri 2  
Platform: macOS

## Purpose

The Tauri app is Grammy's desktop application shell. It owns process-level
concerns that should not live in the text extractor:

- application lifecycle;
- in-memory product state;
- global shortcut registration;
- menu-bar tray ownership and window lifecycle;
- the background extraction loop;
- Rust-to-UI commands and events;
- the main desktop window.

The extractor remains a reusable library component. This keeps Accessibility
code independent from UI rendering and allows the original JSON Lines CLI to
remain available for diagnostics.

## Architecture

```mermaid
flowchart LR
    Apps["Other macOS apps<br/>focused editable control"]
    AX["MacOsTextExtractor<br/>Rust library"]
    Loop["Background polling thread<br/>Tauri backend"]
    State["AppState<br/>Mutex&lt;AppSnapshot&gt;"]
    Events["Tauri events<br/>app-state"]
    UI["Webview UI<br/>TypeScript + CSS"]
    Commands["Tauri commands<br/>invoke"]
    Shortcut["Global shortcut plugin<br/>Option + Command + G"]
    Tray["Menu-bar tray<br/>show / quit"]
    Agent["GrammarAgent<br/>light-edit policy"]
    LLM["LlamaCppLlm<br/>GGUF + Metal"]

    Apps -->|Accessibility value| AX
    AX -->|TextChanged / Status| Loop
    Loop --> State
    State --> Events --> UI
    UI --> Commands --> State
    Shortcut -->|explicit rewrite| State
    Tray -->|restore window| UI
    State -->|captured snapshot| Agent --> LLM
    LLM -->|suggestion| State
```

## Source layout

```text
grammy/
├── Cargo.toml                       single native package
├── build.rs                         Tauri build hook
├── tauri.conf.json                  Tauri application configuration
├── capabilities/default.json        webview permissions
├── icons/                           generated application icons
├── src/
│   ├── lib.rs                       shared library boundary
│   ├── main.rs                      native Tauri executable
│   ├── desktop.rs                   state, commands, events, and shortcuts
│   ├── grammar_agent.rs             light-edit prompt and orchestration
│   ├── llm.rs                       model-independent interface and llama.cpp runtime
│   ├── local_models.rs              model catalog, download, and active selection
│   ├── bin/grammy-cli.rs            optional console consumer
│   └── text_extractor/              extraction component
├── frontend/                        isolated React/Vite application
│   ├── package.json                 frontend dependencies and scripts
│   ├── index.html                   webview document
│   └── src/
│       ├── App.tsx                  React state bridge and interface
│       ├── SettingsView.tsx         expandable configuration categories
│       ├── main.tsx                 React entry point
│       └── styles.css               application presentation
└── package.json                     workspace and Tauri CLI scripts
```

There is one Cargo package and one Rust source tree. Tauri is an application
module inside that package rather than a nested Rust project. The React app has
its own dependency manifest and build configuration under `frontend/`.

## Managed state

`AppState` contains a mutex-protected `AppSnapshot`. A cloned snapshot is safe
to serialize and send to the UI without keeping the mutex locked.

```rust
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
}
```

This state is intentionally in memory. Captured text is not written to disk.
Persistence can later be added for non-sensitive preferences, such as the
selected shortcut, without persisting captured text.

## Runtime flow

```mermaid
sequenceDiagram
    participant Tauri as Tauri setup
    participant Shortcut as Global shortcut plugin
    participant Tray as Menu-bar tray
    participant Worker as Extractor thread
    participant State as AppState
    participant UI as Webview UI

    Tauri->>Shortcut: Register Alt+CommandOrControl+G
    Tauri->>Worker: Start with cloned AppHandle
    Worker->>Worker: Construct MacOsTextExtractor
    Worker->>State: extractorReady = true
    Worker-->>UI: emit app-state

    loop Every extractor poll interval
        Worker->>Worker: poll()
        Worker->>State: Store TextChanged or Status
        Worker-->>UI: emit app-state snapshot
    end

    UI->>Tauri: invoke set_listening / set_global_shortcut
    Tauri->>State: Update state
    Tauri-->>UI: Return snapshot and emit app-state

    Shortcut->>Tauri: Shortcut pressed
    Tauri->>State: Snapshot latest text and mark rewrite active
    Tauri->>Tauri: Run GrammarAgent on blocking worker
    Tauri->>State: Save suggestion or error
    Tauri-->>UI: emit app-state

    UI->>Tauri: Main window close requested
    Tauri->>UI: Prevent close and hide window
    Note over Worker,State: Extraction and state continue without a visible window
    Tray->>Tauri: Show Grammy or left click
    Tauri->>UI: Show, unminimize, and focus main window
    Tray->>Tauri: Quit Grammy
    Tauri->>Tauri: Exit process
```

## Background lifecycle

The main window is a view onto process-owned state; it does not own the worker.
Tauri's global window-event handler intercepts `CloseRequested`, prevents window
destruction, and hides the existing webview. Because the application, managed
state, tray, shortcut plugin, and extractor thread remain alive, background
capture continues normally.

The main window can be restored through three paths:

1. Left-click the menu-bar icon.
2. Choose **Show Grammy** from the tray menu.
3. Reopen Grammy from the macOS Dock while no window is visible.

All three paths call the same `show_main_window` helper, which unminimizes,
shows, and focuses the existing window. The tray's **Quit Grammy** item calls
the application exit path. Standard macOS Quit remains available as well.

The application intentionally retains its Dock icon. It behaves like a regular
desktop app when its window is open and like a background utility after the
window is closed. It can later switch to `ActivationPolicy::Accessory` if a
menu-bar-only experience is preferred.

## Backend commands

| Command | Responsibility |
| --- | --- |
| `get_app_state` | Returns the current serializable snapshot. |
| `set_listening` | Pauses or resumes accepting extracted text events. |
| `set_global_shortcut` | Safely registers a replacement before removing the old shortcut. |
| `trigger_primary_action` | Uses the same rewrite-request path as the global shortcut. |

Shortcut registration stays in Rust instead of the webview. This makes the
backend the authority for global input and avoids trusting arbitrary frontend
code with native shortcut registration.

## Frontend event model

The UI loads one snapshot with `get_app_state`, then listens for `app-state`.
It treats every event as a complete view model rather than reconstructing state
from a series of partial messages. The result is simple recovery after a window
reload: fetch one snapshot and continue listening.

The interface currently provides:

- extractor readiness and status;
- pause/resume control;
- the latest application, Accessibility role, and full text;
- capture and rewrite-request counters;
- editable global shortcut registration;
- the in-progress/error state and latest in-memory suggestion;
- a small in-memory activity feed.

### Configuration view

The sidebar cog opens an in-window settings workspace; it does not create a
second native window. `Command+,` opens it and `Escape` returns to live text.
The view begins with four categories designed to accept additional setting rows:

- **General** controls background listening and reports extractor readiness.
- **Shortcuts** owns the editable system-wide rewrite shortcut.
- **Privacy** exposes enforced secure-field, memory, and network boundaries.
- **AI models** downloads, verifies, and selects the local GGUF rewrite model.

Existing application state remains authoritative. Interactive setting rows call
the same Tauri commands as the live workspace, so the configuration view does
not create a second preferences store or duplicate native state.

## Failure handling

- Extractor construction failures are stored in `status` and shown in the UI.
- Polling failures do not kill the worker; the next interval retries.
- An invalid or unavailable shortcut returns a command error to the form.
- A replacement shortcut is registered before the existing shortcut is removed,
  so a failed replacement does not leave the application without a keybind.
- Poisoned state mutexes recover their inner value rather than panicking the
  desktop process.

## Security and privacy boundary

- macOS Accessibility permission is requested by the extractor running inside
  the Tauri process.
- Secure/password fields remain excluded by the extractor.
- Captured text and generated suggestions stay in process memory and are not
  persisted or transmitted.
- Model inference runs in-process through llama.cpp; only model-weight downloads
  use the network.
- The frontend capability grants only Tauri core defaults. Global shortcuts are
  registered from trusted Rust code, not through the JavaScript plugin API.
- Only the global shortcut and explicit UI action invoke inference. Extraction
  events never trigger model work on their own.

## Next integration boundary

`request_rewrite` is the controller handoff point. It snapshots the current text
and active model, then runs the grammar agent asynchronously without blocking
the extractor thread or Tauri event loop. The next component should apply an
accepted suggestion back to the originating editor after checking that the
target context is still valid.
