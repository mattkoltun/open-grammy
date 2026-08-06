# grammy

`grammy` is the first prototype slice of a macOS writing assistant. It reads
the complete value of the currently focused editable control and writes a JSON
record whenever that value changes.

It deliberately uses the macOS Accessibility API instead of recording global
keystrokes. Reading the editor value preserves the real state after selection
replacement, deletion, paste, undo, autocorrect, and input-method composition.

## Run

```sh
cargo run
```

On the first run, macOS asks for Accessibility access. Enable the requesting
terminal or binary in **System Settings > Privacy & Security > Accessibility**,
then run `cargo run` again. Type in TextEdit, Notes, Safari, or another app and
the process emits JSON Lines such as:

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
- Text stays local and is only written to standard output. There is no network
  or LLM integration in this slice.
- Some applications do not expose editable text through Accessibility. This is
  especially common in custom-rendered editors, terminals, games, and apps with
  incomplete accessibility support. There is no safe API that guarantees access
  to every text control in every macOS application.
- Polling every 200 ms is sufficient for capturing the latest editor state that
  an LLM debounce stage needs. A production app can replace it with per-process
  `AXObserver` notifications while retaining polling as a compatibility fallback.

## Next boundary

The JSON stream is the integration point for the next phase: debounce changes,
send only explicitly allowed text to an LLM, and show a suggestion overlay. Text
replacement should use the focused element's selected-text/value attributes when
available, with clipboard paste as a fallback.
