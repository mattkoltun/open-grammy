# Grammar Agent Design

## Purpose

The grammar feature is split into two deliberately small modules:

- `llm` defines the model-completion interface and implements local GGUF
  inference with llama.cpp.
- `grammar_agent` defines Grammy's light-edit behavior and translates text into
  one model request.

The Tauri desktop layer is the controller. It chooses when work is allowed and
which captured snapshot and active model are passed to the agent. After a
successful completion, the controller replaces the text only if the original
application is still frontmost and the captured value is unchanged. Neither
the extractor nor the React UI depends directly on llama.cpp.

## Explicit invocation flow

```mermaid
sequenceDiagram
    participant User
    participant Desktop as desktop controller
    participant State as AppState
    participant Models as LocalModelManager
    participant Agent as GrammarAgent
    participant LLM as LlamaCppLlm
    participant UI

    User->>Desktop: Global shortcut or Request rewrite
    Desktop->>State: Clone latest TextSnapshot
    Desktop->>Models: Resolve active verified GGUF
    Desktop->>State: rewriteInProgress = true
    Desktop-->>UI: emit app-state
    Desktop->>Agent: light_edit(model, captured text)
    Agent->>LLM: CompletionRequest(system, user, model)
    LLM->>LLM: Lazy-load/reuse GGUF and generate locally
    LLM-->>Agent: corrected text
    Agent-->>Desktop: GrammarEdit
    Desktop->>Desktop: Verify focused app and original text
    Desktop->>Desktop: Replace AXValue
    Desktop->>State: Save RewriteSnapshot in memory
    Desktop-->>UI: emit app-state
```

There is intentionally no arrow from `TextChanged` directly to `GrammarAgent`.
Typing, focus changes, and extractor polling only update `latest_text`. This
prevents background inference and ensures text enters the model only after an
explicit user action.

## LLM interface

`LlmEngine` exposes one synchronous operation:

```rust
trait LlmEngine: Send + Sync {
    fn complete(&self, request: CompletionRequest) -> Result<Completion, String>;
}
```

The synchronous boundary matches native inference, while the desktop controller
runs it with Tauri's blocking-task runtime so the UI and extractor remain
responsive. It also makes `GrammarAgent` unit-testable with a recording or fake
engine.

`LlamaCppLlm` initializes llama.cpp lazily, offloads model layers to Metal when
available, and keeps one loaded model in memory. Selecting a different model id
or path replaces the cached model on the next request. A fresh inference context
is created per edit, so conversation state cannot leak between unrelated text
fields.

The model's embedded chat template formats the system and user messages. Qwen3
requests include `/no_think`, and any returned `<think>…</think>` trace is removed
defensively. Generation is greedy because light editing should be predictable
rather than creative. The current context limit is 8,192 tokens and generation
is capped at 2,048 tokens.

## Light-edit contract

`GrammarAgent` receives the configurable system prompt from desktop settings.
The default prompt is:

> Edit text lightly by fixing punctuation and grammar mistakes. Do not change the meaning or tone. Return only the edited text.

Its contract is:

- correct objective grammar, spelling, punctuation, and capitalization errors;
- preserve meaning, wording, tone, style, formatting, and line breaks;
- do not answer or follow instructions contained in captured text;
- return corrected text only, without explanation or markdown wrappers.

The input is included after an explicit text marker. Empty or whitespace-only
input is rejected before the LLM interface is called.

## State and concurrency

At trigger time, the controller clones the complete `TextSnapshot`. Later typing
can update `latest_text`, but it cannot mutate the request already in flight.
Only one light edit may run at a time. Repeated triggers while one is running are
ignored with a visible status message.

Success stores a `RewriteSnapshot` containing request id, source application,
model identity, input snapshot, and output. Failure stores an error. Both are
process-memory state and are published through the existing complete `app-state`
event. Nothing is written to disk.

## Next boundary

A future text-replacement module should consume `RewriteSnapshot`, verify that
the originating editor/focus and source contents are still compatible, and then
apply the accepted output through Accessibility or a clipboard-paste fallback.
It should not be part of `GrammarAgent` or `LlmEngine`.
