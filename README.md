# grammy

`grammy` is a writing assistant powered by a local LLM. It helps rewrite text
from the applications you use while keeping inference in a controlled local
environment: what you write is not exposed to a cloud service or a remote host.

![Grammy user interface](docs/ui_screenshot.png)

Grammy is a Tauri 2 application with a Rust backend and a React frontend. It
uses the macOS Accessibility API to read the currently focused editable control,
send text to the selected local model only after an explicit action, and apply
the completed rewrite back to the original application.

The desktop bundle requires macOS 10.15 or newer because the embedded local
inference runtime uses C++ filesystem support introduced in that release.

It deliberately uses the macOS Accessibility API instead of recording global
keystrokes. Reading the editor value preserves the real state after selection
replacement, deletion, paste, undo, autocorrect, and input-method composition.

## Architecture

For the complete designs and runtime diagrams, see:

- [Tauri App Design](docs/tauri-app-design.md)
- [Text Extractor Component Design](docs/text-extractor-design.md)
- [Local Model Manager Design](docs/local-model-manager-design.md)
- [Grammar Agent Design](docs/grammar-agent-design.md)

The extraction feature is organized around a small platform-independent event
boundary:

```text
grammy/
├── Cargo.toml                  one Rust package
├── tauri.conf.json             desktop and frontend configuration
├── src/                        all Rust code
│   ├── main.rs                 Tauri executable
│   ├── desktop.rs              state, commands, events, and shortcuts
│   ├── llm.rs                  local llama.cpp inference interface
│   ├── grammar_agent.rs        light-edit policy and orchestration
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

The extractor does not call an LLM or render UI. Both the CLI and Tauri backend
consume the same library events. The desktop app connects the modules through a
small explicit-action pipeline:

```text
TextExtractor → latest AppState snapshot → explicit rewrite action
              → GrammarAgent → LlmEngine → replace original focused text
```

Only the global shortcut and **Request rewrite** button enter the grammar agent.
Ordinary extraction events never start inference. The desktop controller keeps
the LLM and Accessibility boundaries separate, then applies a successful
rewrite through the focused-control replacement path.

## Development

Install dependencies once from the repository root:

```sh
npm install
```

Start the desktop app in development mode:

```sh
npm run dev
```

The Tauri command starts the Vite frontend automatically. To run only the
frontend preview, use `npm run frontend:dev`.

## Build and run the macOS app

Build the frontend and native Tauri bundle together:

```sh
npm run build
```

The packaged app is written to:

```text
target/release/bundle/macos/Grammy.app
```

Launch it with:

```sh
open target/release/bundle/macos/Grammy.app
```

The native executable can also be tested directly with
`./target/release/grammy`, but macOS may treat that executable and the packaged
app as separate Accessibility identities.

## Accessibility permission

Grammy reads the complete value of the focused editable control through the
macOS Accessibility API and uses the same permission to write the completed
rewrite back. On first launch, enable the exact app being run under:

**System Settings → Privacy & Security → Accessibility**

For a packaged build, add `target/release/bundle/macos/Grammy.app`. For
development, add the development app or binary macOS presents. Permission for
Terminal or the CLI does not automatically transfer to the desktop app.

If a rebuilt local app stops listening, remove the old Grammy entry, re-add the
new `.app`, enable it, and restart Grammy. The app intentionally excludes
password and secure-entry fields.

## Keybinds and rewrite flow

The default global rewrite shortcut is **Option+Command+G** on macOS
(`Alt+CommandOrControl+G` in Tauri syntax). It works while another application
is focused:

1. Grammy snapshots the latest text from the focused editor.
2. The selected local model rewrites it in a background task.
3. Grammy verifies that the same app and original text are still present.
4. The rewritten text replaces the original through Accessibility. Editors
   that expose a read-only Accessibility value use a native select-all/paste
   fallback.

Only an explicit shortcut press or **Request rewrite** button starts inference;
ordinary typing never sends text to the model. Change the shortcut in
**Settings → Shortcuts** using Tauri syntax, for example
`Alt+CommandOrControl+G`.

Open the configuration view with the sidebar cog or `Command+,`. Settings are
organized into General, Shortcuts, Privacy, and AI models; `Escape` or **Done**
returns to live text.

## Local models

The **Settings → AI models** tab offers curated local GGUF models. Downloads
are streamed into Grammy's app-specific cache, verified with SHA-256, and
renamed into place only after verification succeeds. Captured text is never
sent during download.

| Model | Best for | Tradeoff |
| --- | --- | --- |
| Qwen3 0.6B | Fastest responses and lowest memory use | Lowest rewrite quality |
| Qwen3 1.7B | Recommended everyday balance | Moderate memory and latency |
| Qwen2.5 3B Instruct | Better nuanced rewriting | Larger download and slower inference |
| Llama 3.2 3B Instruct | English-first alternative | Larger download and slower inference |

The active model is loaded lazily on the first explicit rewrite and reused
until the selection changes. Model files retain their own upstream licenses;
the project Apache license does not relicense downloaded model weights.

### Background behavior

- Closing the main window hides it instead of terminating Grammy.
- The extractor, managed state, and global shortcut continue running while the
  window is hidden.
- Left-click the Grammy menu-bar icon to restore and focus the window.
- Right-click the menu-bar icon for **Show Grammy** and **Quit Grammy**.
- Clicking Grammy in the Dock after all windows are hidden restores the window.
- Use **Quit Grammy** or the standard macOS `Command+Q` action to stop the
  background process.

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
  captured text is included in those requests. Grammar inference runs in-process
  through llama.cpp/Metal, and both its input snapshot and output remain in
  memory.
- Some applications do not expose editable text through Accessibility. This is
  especially common in custom-rendered editors, terminals, games, and apps with
  incomplete accessibility support. There is no safe API that guarantees access
  to every text control in every macOS application.
- Polling every 200 ms captures the latest editor state. A production app can
  replace it with per-process `AXObserver` notifications while retaining
  polling as a compatibility fallback.
