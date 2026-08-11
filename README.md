# grammy

`grammy` is a macOS writing-assistant prototype. Its reusable Rust extractor
reads the complete value of the currently focused editable control. A Tauri 2
desktop app now owns that extractor, the shared UI state, and global shortcuts.

It deliberately uses the macOS Accessibility API instead of recording global
keystrokes. Reading the editor value preserves the real state after selection
replacement, deletion, paste, undo, autocorrect, and input-method composition.

## Architecture

For the complete designs and runtime diagrams, see:

- [Tauri App Design](docs/tauri-app-design.md)
- [Text Extractor Component Design](docs/text-extractor-design.md)
- [Local Model Manager Design](docs/local-model-manager-design.md)

The extraction feature is organized around a small platform-independent event
boundary:

```text
grammy/
├── Cargo.toml                  one Rust package
├── tauri.conf.json             desktop and frontend configuration
├── src/                        all Rust code
│   ├── main.rs                 Tauri executable
│   ├── desktop.rs              state, commands, events, and shortcuts
│   ├── local_models.rs         catalog, download, verification, and selection
│   ├── bin/grammy-cli.rs       optional console extractor
│   └── text_extractor/         shared extraction component
└── frontend/                   self-contained React/Vite app
    ├── package.json
    └── src/
        ├── App.tsx
        ├── main.tsx
        └── styles.css
```

`MacOsTextExtractor` emits two event types:

- `TextChanged(TextSnapshot)` contains the application, process, role, and
  complete current text.
- `Status(String)` contains permission, focus, compatibility, and diagnostic
  information.

The extractor does not serialize JSON, call an LLM, or render UI. Both the CLI
and Tauri backend consume the same library events. This separation lets the
next pipeline use the same events:

```text
TextExtractor → debounce/rewrite pipeline → suggestion overlay → text replacement
```

Likely next modules are `rewrite_pipeline` for debouncing and LLM requests and
`text_replacer` for applying a chosen suggestion. Neither module needs to depend
directly on macOS Accessibility internals.

## Run the desktop app

Install the frontend dependencies once, then start Tauri:

```sh
npm install
npm run dev
```

On first launch, enable **Grammy** (or the development binary) in **System
Settings > Privacy & Security > Accessibility**, then restart the app. The
permission belongs to the Tauri app; permission previously granted to Terminal
for the CLI does not automatically transfer to it.

The default global shortcut is `CommandOrControl+Shift+G`, which resolves to
`Command+Shift+G` on macOS. It currently emits a rewrite-request event and
updates the shared UI state. The LLM request and text replacement are the next
pipeline stages.

Open the configuration view with the sidebar cog or `Command+,`. Settings are
organized into General, Shortcuts, Privacy, and AI models; `Escape` or **Done**
returns to live text.

The **AI models** tab offers a curated set of local GGUF models. Downloads are
streamed into Grammy's app-specific cache, verified with SHA-256, and renamed
into place only after verification succeeds. The active model choice persists
in the app configuration directory. This phase manages model files; local
inference and rewrite generation are not connected yet.

### Background behavior

- Closing the main window hides it instead of terminating Grammy.
- The extractor, managed state, and global shortcut continue running while the
  window is hidden.
- Left-click the Grammy menu-bar icon to restore and focus the window.
- Right-click the menu-bar icon for **Show Grammy** and **Quit Grammy**.
- Clicking Grammy in the Dock after all windows are hidden restores the window.
- Use **Quit Grammy** or the standard macOS `Command+Q` action to stop the
  background process.

Create a macOS application bundle with:

```sh
npm run build
```

The resulting `Grammy.app` is written below `target/release/bundle/macos/`.

## Run the console extractor

```sh
cargo run --bin grammy-cli
```

On the first run, macOS asks for Accessibility access. Enable the requesting
terminal or binary in **System Settings > Privacy & Security > Accessibility**,
then run `cargo run --bin grammy-cli` again. Type in TextEdit, Notes, Safari, or
another app and the process emits JSON Lines such as:

```json
{"pid":1234,"application":"TextEdit","role":"AXTextArea","text":"The complete current text"}
```

Stop it with Ctrl-C.

The console application's macOS bundle identifier is treated as the output host
and is not observed. Otherwise, printing captured terminal contents would change
those same contents and create an infinite feedback loop. Launch from a dedicated
terminal, then switch to the application you want to test. To test an editor such
as VS Code, do not launch `grammy` from that editor's integrated terminal.

The program also prints a diagnostic whenever focus moves to a control whose
text cannot be read. For example:

```text
[grammy] focused app=Example pid=1234 role=AXGroup subrole=<unknown>; no string AXValue was exposed on the focused element or its ancestors
```

This makes application-specific Accessibility gaps visible instead of silently
discarding them.

The frontmost process is discovered from the ordered Core Graphics window list,
with AppKit's `NSWorkspace` as a fallback. Every detected application transition
is printed. Its application Accessibility object is then queried directly. This
avoids relying on the system-wide focused-element endpoint, which can return
`AXErrorCannotComplete` on some macOS/application combinations.

## Scope and privacy

- The focused element and up to five ancestors are checked. Standard text roles
  and nonstandard controls with a settable string or attributed-string `AXValue`
  are emitted; unrelated menu, button, and page content is ignored.
- Electron accessibility is enabled for focused processes through its documented
  `AXManualAccessibility` compatibility attribute. This is needed by applications
  such as VS Code before they expose their Chromium accessibility tree.
- Chromium applications are also sent `AXEnhancedUserInterface`, and their
  application accessibility role is requested. Chrome can take a few seconds to
  expose its complete web accessibility tree after this activation.
- Secure/password fields are always excluded.
- Captured text stays local. The CLI writes it to standard output and the Tauri
  app holds the latest value in memory. Model downloads use the network, but no
  captured text is included in those requests and LLM inference is not connected
  yet.
- Some applications do not expose editable text through Accessibility. This is
  especially common in custom-rendered editors, terminals, games, and apps with
  incomplete accessibility support. There is no safe API that guarantees access
  to every text control in every macOS application.
- Polling every 200 ms is sufficient for capturing the latest editor state that
  an LLM debounce stage needs. A production app can replace it with per-process
  `AXObserver` notifications while retaining polling as a compatibility fallback.

## Next boundary

The extractor event stream and Tauri's `rewrite-requested` action are the
integration points for the next phase: debounce changes, send only explicitly
allowed text to an LLM, and show a suggestion overlay. Text replacement should
use the focused element's selected-text/value attributes when available, with
clipboard paste as a fallback.
