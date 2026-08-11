# Local Model Manager Design

## Purpose

The local model manager owns Grammy's curated GGUF catalog, model downloads,
cache inspection, integrity verification, and active-model selection. It does
not run inference. Keeping file management separate lets the later rewrite
runtime consume one verified local path without knowing about HTTP or the UI.

## Runtime flow

```text
AI models settings (React)
  │
  ├── list_local_models ───────────────┐
  │                                    ▼
  ├── download_local_model ──► LocalModelManager
  │                              │
  │                              ├── resolve app cache/models
  │                              ├── stream Hugging Face file → *.part
  │◄── model-download-progress ──┤
  │                              ├── verify SHA-256
  │                              ├── atomic rename → *.gguf
  │                              └── persist active model id
  │                                    │
  └◄── local-model-catalog-changed ────┘

Future boundary:

verified *.gguf → local inference runtime → rewrite pipeline → suggestion UI
```

## Storage

Rust resolves directories through Tauri rather than constructing paths from a
home-directory environment variable:

- Model files: `app_cache_dir()/models/`
- Active selection: `app_config_dir()/local-model.json`

For the current macOS bundle identifier (`com.mkoltun.grammy`), the cache is
normally below `~/Library/Caches/com.mkoltun.grammy/models`. The UI displays the
resolved runtime path because platform conventions can differ.

The downloader writes to `<filename>.part`. A partial file is never reported as
installed. Once the stream finishes, its SHA-256 digest must match the catalog;
only then is it renamed to the final `.gguf` name. A failed partial download is
removed. One download may run at a time.

## Curated catalog

The initial catalog favors small instruction models that can fit on ordinary
Macs and use the same llama.cpp-compatible GGUF runtime:

| Model | Parameters | Quantization | Download | Positioning |
|---|---:|---|---:|---|
| Qwen3 1.7B | 1.7B | Q4_K_M | 1.28 GB | Recommended balance |
| Qwen3 0.6B | 0.6B | Q4_K_M | 484 MB | Fastest / lowest memory |
| Qwen2.5 3B Instruct | 3.09B | Q4_K_M | 2.10 GB | Larger quality option |
| Llama 3.2 3B Instruct | 3B | Q4_K_M | 2.02 GB | English-oriented alternative |

These are general instruction models, not grammar-specific fine-tunes. The
ranking is a product choice based on parameter count, file size, instruction
following, licensing, and runtime compatibility—not a claim that one model wins
a grammar benchmark. The inference phase should test the final rewrite prompt on
real user examples. In particular, Qwen3 should be run in non-thinking mode for
short, low-latency edits.

Each catalog record fixes the repository, exact filename, quantization, license
label, and SHA-256. Changing a source file requires updating and reviewing its
digest rather than silently accepting new weights.

## Commands and events

- `list_local_models`: returns metadata, installed state, active selection, any
  current download, and the resolved cache directory.
- `download_local_model`: validates the catalog id, downloads and verifies the
  file, then selects it.
- `select_local_model`: changes the active id only when the corresponding final
  file exists.
- `model-download-progress`: streams downloaded bytes, optional total bytes,
  and percentage to the UI.
- `local-model-catalog-changed`: refreshes settings if a download finishes while
  the user navigates away from and back to the models tab.

## Privacy and trust boundary

Model downloads contact the fixed Hugging Face URLs in the Rust catalog. They do
not include captured text. Captured editor contents remain in the existing
in-memory application state. When inference is added, the local runtime should
receive text in-process and should not require a listening network port.

The UI is intentionally unable to provide an arbitrary URL or filename. This
keeps path construction and download origins within the reviewed catalog and
prevents path traversal through command arguments.
