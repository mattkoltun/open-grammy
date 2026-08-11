# Text Extractor Component Design

Status: Implemented prototype  
Platform: macOS  
Primary implementation: [`src/text_extractor/macos.rs`](../src/text_extractor/macos.rs)

## Purpose

The Text Extractor observes the currently focused editable control in the
frontmost macOS application and emits the control's complete current text when
that text changes.

It is the input boundary for the future writing-assistant pipeline:

```text
Text Extractor → debounce → LLM rewrite → suggestion UI → text replacement
```

The component uses the macOS Accessibility API rather than reconstructing text
from global keystrokes. Reading the control's current value preserves edits that
a keystroke stream cannot model reliably, including selection replacement,
deletion, paste, undo, autocorrect, and input-method composition.

## Goals

- Detect the frontmost macOS application.
- Locate its focused editable Accessibility element.
- Extract complete text from native, Chromium, and Electron text controls.
- Emit text only when the observed state changes.
- Exclude secure/password fields.
- Keep macOS-specific APIs behind a platform-independent interface.
- Produce status events that explain unsupported or temporarily unavailable
  controls.
- Avoid observing the console that receives Grammy's output.

## Non-goals

The current component does not:

- Send text to an LLM or any network service.
- Decide when enough text has accumulated for a rewrite.
- Display a suggestion overlay.
- Replace text in the active application.
- Persist captured text.
- Guarantee extraction from applications that do not expose useful
  Accessibility metadata.

## Source layout

```text
src/
├── lib.rs
├── bin/grammy-cli.rs
└── text_extractor/
    ├── mod.rs
    └── macos.rs
```

| File | Responsibility |
| --- | --- |
| `src/lib.rs` | Exposes the extractor as a reusable Rust library. |
| `src/bin/grammy-cli.rs` | Creates the extractor, polls it, and renders console events. |
| `src/text_extractor/mod.rs` | Defines shared event models and the platform-independent `TextExtractor` trait. |
| `src/text_extractor/macos.rs` | Implements application discovery, Accessibility setup, focused-element lookup, filtering, extraction, and deduplication for macOS. |

The Tauri consumer and its state flow are described in the
[Tauri App Design](tauri-app-design.md).

## Component architecture

```mermaid
flowchart TB
    Main["grammy-cli.rs<br/>Console event consumer"]
    Contract["text_extractor/mod.rs<br/>TextExtractor trait<br/>ExtractionEvent<br/>TextSnapshot"]
    Mac["text_extractor/macos.rs<br/>MacOsTextExtractor"]

    CG["Core Graphics<br/>ordered visible windows"]
    WS["NSWorkspace / NSRunningApplication<br/>app name, PID, bundle ID"]
    AX["AXUIElement<br/>focus, role, subrole, value"]

    Main -->|"poll every 200 ms"| Contract
    Contract --> Mac
    Mac --> CG
    Mac --> WS
    Mac --> AX
    Mac -->|"TextChanged or Status"| Contract
    Contract --> Main
    Main -->|"TextChanged"| JSON["JSON Lines on stdout"]
    Main -->|"Status"| Logs["Diagnostics on stderr"]
```

The key boundary is `TextExtractor`. Consumers do not depend on Core Graphics,
Core Foundation, AppKit, or `AXUIElement`.

## Public contract

### Text snapshot

`TextSnapshot` is the normalized output from any platform implementation:

```rust
pub struct TextSnapshot {
    pub pid: libc::pid_t,
    pub application: String,
    pub role: String,
    pub text: String,
}
```

Example:

```json
{
  "pid": 2366,
  "application": "Google Chrome",
  "role": "AXTextArea",
  "text": "The complete current text"
}
```

### Extraction events

```rust
pub enum ExtractionEvent {
    TextChanged(TextSnapshot),
    Status(String),
}
```

- `TextChanged` is product data. A future debounce/LLM pipeline should consume
  this event.
- `Status` is operational data. It reports application transitions,
  compatibility activation, missing Accessibility values, and temporary errors.

### Extractor interface

```rust
pub trait TextExtractor {
    fn poll(&mut self) -> Result<Vec<ExtractionEvent>, String>;
    fn poll_interval(&self) -> Duration;
}
```

The trait is deliberately small:

- A future Windows implementation can implement the same contract.
- Tests can provide a deterministic fake extractor.
- The LLM and UI layers remain independent of platform APIs.
- Returning a vector allows one poll to report an application transition and a
  text change together.

## Runtime flow

```mermaid
flowchart TD
    Start["Create MacOsTextExtractor"]
    Permission{"Accessibility permission granted?"}
    Fail["Prompt user and return an error"]
    Poll["Poll every 200 ms"]
    Front["Find frontmost application"]
    Host{"Is it the console host?"}
    Skip["Ignore to prevent feedback loop"]
    Configure["Configure Chromium/Electron Accessibility once per PID"]
    AppElement["Create application AXUIElement"]
    Focus["Read AXFocusedUIElement"]
    Secure{"Secure text field?"}
    IgnoreSecure["Emit Status; do not read text"]
    Candidate{"Text role or settable AXValue?"}
    Parent["Move to AXParent<br/>maximum 5 levels"]
    Read["Read AXValue as CFString or CFAttributedString"]
    Snapshot["Create TextSnapshot"]
    Changed{"Different from previous FocusState?"}
    Emit["Emit TextChanged"]
    Quiet["Emit nothing"]

    Start --> Permission
    Permission -- No --> Fail
    Permission -- Yes --> Poll
    Poll --> Front
    Front --> Host
    Host -- Yes --> Skip --> Poll
    Host -- No --> Configure --> AppElement --> Focus --> Secure
    Secure -- Yes --> IgnoreSecure --> Poll
    Secure -- No --> Candidate
    Candidate -- No --> Parent --> Candidate
    Candidate -- Yes --> Read --> Snapshot --> Changed
    Changed -- Yes --> Emit --> Poll
    Changed -- No --> Quiet --> Poll
```

### Sequence view

```mermaid
sequenceDiagram
    participant Main as grammy-cli.rs
    participant Extractor as MacOsTextExtractor
    participant CG as Core Graphics
    participant AppKit as NSWorkspace
    participant AX as Accessibility API

    Main->>Extractor: new()
    Extractor->>AX: AXIsProcessTrustedWithOptions
    AX-->>Extractor: trusted / untrusted

    loop Every 200 ms
        Main->>Extractor: poll()
        Extractor->>CG: Copy ordered visible-window list
        CG-->>Extractor: owner PID
        Extractor->>AppKit: Resolve application metadata
        AppKit-->>Extractor: name + bundle ID
        Extractor->>AX: Create application AXUIElement
        Extractor->>AX: Read AXFocusedUIElement
        AX-->>Extractor: focused element
        Extractor->>AX: Read role, subrole, AXValue
        AX-->>Extractor: text or unavailable
        Extractor-->>Main: TextChanged / Status / no event
        Main->>Main: Render JSON or diagnostic
    end
```

## Detailed processing stages

### 1. Accessibility permission

Construction calls `AXIsProcessTrustedWithOptions` with the documented prompt
option. If permission is not granted, construction returns an error and the
polling loop never starts.

The permission is powerful because it allows Grammy to inspect other
applications' Accessibility trees. The application must clearly communicate
why this access is needed.

### 2. Frontmost application discovery

The primary source is the ordered Core Graphics window list:

1. Request visible, non-desktop windows.
2. Ignore windows whose layer is not `0`.
3. Take the first valid owner PID.
4. Resolve the PID through `NSRunningApplication` to obtain the application
   name and bundle identifier.

`NSWorkspace.frontmostApplication` is the fallback when the Core Graphics list
cannot provide a suitable application.

Core Graphics is primary because an AppKit-only command-line loop can sometimes
report a stale frontmost application.

### 3. Console-host protection

Grammy writes extraction events to the terminal that launched it. Observing that
same terminal would create a recursive loop:

```text
read terminal → print captured value → terminal changes → read again → ...
```

The extractor reads the console application's macOS bundle identifier from
`__CFBundleIdentifier`. When that bundle is frontmost, extraction is skipped.

When testing an application such as VS Code, Grammy should be launched from a
separate terminal rather than VS Code's integrated terminal.

### 4. Web-framework compatibility

Some Chromium and Electron applications do not expose their complete
Accessibility trees until they detect assistive software.

For each new PID, Grammy:

1. Requests the application `AXRole`.
2. Attempts to set `AXManualAccessibility` to `true`.
3. Attempts to set `AXEnhancedUserInterface` to `true`.
4. Stores the PID in `configured_processes` so setup is normally performed only
   once.

Unsupported compatibility attributes are expected for native applications and
are not fatal. Temporary communication failures remain retryable.

### 5. Focused-element lookup

The extractor creates an application `AXUIElement` from the frontmost PID and
requests `AXFocusedUIElement`.

If the application does not expose a focused element, Grammy emits a `Status`
event rather than fabricating text.

### 6. Editable-control detection

A candidate is accepted when either condition is true:

- Its role is `AXTextField`, `AXTextArea`, or `AXComboBox`.
- Its `AXValue` attribute is settable and contains textual data.

The settable-value rule supports nonstandard editors without treating ordinary
buttons, menus, and document text as user input.

Web applications often place the actual editor inside several Accessibility
containers. If the focused node is not usable, the extractor follows `AXParent`
up to five levels and evaluates each ancestor.

### 7. Secure-field exclusion

If a candidate has the `AXSecureTextField` subrole, extraction stops immediately
and emits a diagnostic status. The component never emits password text.

### 8. Value conversion

`AXValue` is a polymorphic Core Foundation value. The extractor accepts:

- `CFString`
- `CFAttributedString`, converted to its underlying string

Other value types are ignored.

### 9. Deduplication

Polling happens five times per second, but an event is not emitted five times per
second. `MacOsTextExtractor` stores the previous `FocusState` and compares it to
the current state.

```text
previous text = "Hello worl"
current text  = "Hello world"
result        = emit TextChanged

previous text = "Hello world"
current text  = "Hello world"
result        = emit nothing
```

The component also remembers previously reported errors and focus diagnostics to
avoid flooding the console with identical status messages.

## Internal state

`MacOsTextExtractor` keeps only operational state:

| Field | Purpose |
| --- | --- |
| `output_host_bundle_id` | Identifies the console application that must not be observed. |
| `configured_processes` | Prevents repeated Chromium/Electron activation for the same PID. |
| `previous_state` | Deduplicates identical text and focus states. |
| `previous_error` | Deduplicates Accessibility read errors. |
| `previous_configuration_error` | Deduplicates compatibility-setup errors. |
| `previous_frontmost` | Detects application transitions. |
| `host_was_frontmost` | Prevents repeated host-ignore diagnostics. |
| `frontmost_was_missing` | Prevents repeated missing-application diagnostics. |
| `startup_status_pending` | Emits startup status exactly once. |

No extracted text is persisted by this component.

## Error handling

Accessibility errors fall into two broad categories:

### Retryable

- `AXErrorCannotComplete`
- `AXErrorInvalidUIElement`
- Temporary missing/unsupported attributes while focus changes

These become deduplicated `Status` events. Polling continues.

### Fatal

- Accessibility permission is disabled.
- A non-recoverable setup or API error occurs.

These return `Err(String)` to the application loop.

## Output behavior

The extractor itself does not serialize or print events. `grammy-cli.rs` owns
console output:

- `TextChanged` is serialized as one JSON object per line on standard output.
- `Status` is printed with a `[grammy]` prefix on standard error.

Keeping presentation outside the extractor prevents platform code from being
coupled to JSON, logging, an LLM client, or a graphical UI.

## Privacy and security properties

- Secure text fields are excluded.
- Text remains local in the current implementation.
- No network or LLM integration exists in this component.
- No extracted text is written to a file by the extractor.
- The console host is excluded to prevent recursive capture.
- Future LLM integration should add application allowlists/denylists, explicit
  user controls, debounce rules, and clear transmission indicators before any
  text leaves the machine.

## Known limitations

- Applications control what they expose through Accessibility; custom-rendered
  editors may expose no usable value.
- Outlook and other complex clients may use different Accessibility structures
  for navigation and composition controls.
- Chrome may need a short delay after compatibility activation before its full
  web tree becomes available.
- Polling trades a small amount of latency and repeated API work for broad
  compatibility and simpler lifecycle management.
- Launching Grammy from an application's integrated terminal excludes that
  application's bundle as the console host.
- The current snapshot identifies a process and role but not a stable control or
  document identifier.

## Testing strategy

The current unit tests cover pure state and diagnostic behavior. Manual runtime
verification should include:

1. Native editor: TextEdit.
2. Browser control: Chrome `<textarea>` or content-editable application.
3. Electron application: Microsoft Teams message composer.
4. Secure field: verify no `TextChanged` event is emitted.
5. Console host: verify the launching terminal is ignored.
6. Application switching: verify one transition status per change.
7. Editing operations: type, paste, delete, undo, and replace a selection.

Future tests should inject a fake `TextExtractor` into the application pipeline
and isolate more of the macOS state machine behind testable adapters.

## Planned extension points

The next components should consume the shared extraction events rather than
calling macOS APIs directly:

```mermaid
flowchart LR
    Extractor["TextExtractor"]
    Debounce["Rewrite pipeline<br/>debounce + eligibility"]
    LLM["LLM client"]
    UI["Suggestion UI"]
    Replace["Text replacer"]

    Extractor -->|"TextChanged"| Debounce
    Debounce -->|"eligible snapshot"| LLM
    LLM -->|"rewritten text"| UI
    UI -->|"accepted suggestion"| Replace
```

Recommended future modules:

| Module | Responsibility |
| --- | --- |
| `rewrite_pipeline` | Debounce changes, suppress incomplete input, and coordinate rewrite requests. |
| `llm_client` | Own provider configuration, request construction, timeouts, cancellation, and response parsing. |
| `suggestion_ui` | Display pending, ready, and error states without stealing application focus. |
| `text_replacer` | Replace the relevant text or selection in the active control. |
| `privacy` | Application policy, exclusions, redaction, and user-visible transmission controls. |

## Design decisions summary

| Decision | Rationale |
| --- | --- |
| Accessibility values instead of global keystrokes | Preserves the actual edited state, including paste, undo, selection replacement, and IME behavior. |
| Polling at 200 ms | Simple, compatible prototype behavior with acceptable latency for a debounced LLM workflow. |
| Core Graphics before NSWorkspace | More reliable frontmost-window detection for the command-line process. |
| Event-based platform boundary | Keeps future LLM, UI, and replacement logic independent of macOS APIs. |
| Parent traversal limited to five levels | Handles common nested web editors while bounding Accessibility calls. |
| Secure-field hard exclusion | Prevents password extraction by design. |
| Console-host exclusion | Prevents recursive output capture. |
| Status events instead of silent failure | Makes application-specific Accessibility gaps observable and diagnosable. |
