import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface LocalModel {
  id: string;
  name: string;
  family: string;
  summary: string;
  parameters: string;
  quantization: string;
  downloadSize: string;
  license: string;
  repositoryUrl: string;
  recommendation: string;
  recommended: boolean;
  installed: boolean;
  active: boolean;
}

interface LocalModelCatalog {
  models: LocalModel[];
  cacheDirectory: string;
  activeModelId: string | null;
  downloadingModelId: string | null;
}

interface DownloadProgress {
  modelId: string;
  downloadedBytes: number;
  totalBytes: number | null;
  percent: number | null;
}

const isTauri = "__TAURI_INTERNALS__" in window;

const previewCatalog: LocalModelCatalog = {
  models: [
    {
      id: "qwen3-1.7b-q4-k-m",
      name: "Qwen3 1.7B",
      family: "Qwen3",
      summary: "The strongest size-to-quality balance in this catalog for everyday grammar correction and concise rewrites.",
      parameters: "1.7B",
      quantization: "Q4_K_M",
      downloadSize: "1.28 GB",
      license: "Apache 2.0",
      repositoryUrl: "https://huggingface.co/ggml-org/Qwen3-1.7B-GGUF",
      recommendation: "Recommended",
      recommended: true,
      installed: false,
      active: false,
    },
    {
      id: "qwen3-0.6b-q4-k-m",
      name: "Qwen3 0.6B",
      family: "Qwen3",
      summary: "A compact option for the quickest responses and lowest memory use, with a smaller quality ceiling.",
      parameters: "0.6B",
      quantization: "Q4_K_M",
      downloadSize: "484 MB",
      license: "Apache 2.0",
      repositoryUrl: "https://huggingface.co/QuantFactory/Qwen3-0.6B-GGUF",
      recommendation: "Fastest",
      recommended: false,
      installed: false,
      active: false,
    },
    {
      id: "qwen2.5-3b-instruct-q4-k-m",
      name: "Qwen2.5 3B Instruct",
      family: "Qwen2.5",
      summary: "A larger instruction-tuned option when rewrite quality matters more than download size and latency.",
      parameters: "3.09B",
      quantization: "Q4_K_M",
      downloadSize: "2.10 GB",
      license: "Qwen Research",
      repositoryUrl: "https://huggingface.co/Qwen/Qwen2.5-3B-Instruct-GGUF",
      recommendation: "Higher quality",
      recommended: false,
      installed: false,
      active: false,
    },
    {
      id: "llama-3.2-3b-instruct-q4-k-m",
      name: "Llama 3.2 3B Instruct",
      family: "Llama 3.2",
      summary: "A capable English-first alternative with broad llama.cpp support and a larger local footprint.",
      parameters: "3B",
      quantization: "Q4_K_M",
      downloadSize: "2.02 GB",
      license: "Llama 3.2 Community",
      repositoryUrl: "https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF",
      recommendation: "English alternative",
      recommended: false,
      installed: false,
      active: false,
    },
  ],
  cacheDirectory: "~/Library/Caches/com.mkoltun.grammy/models",
  activeModelId: null,
  downloadingModelId: null,
};

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function formatBytes(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(0)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export default function LocalModelsSettings() {
  const [catalog, setCatalog] = useState<LocalModelCatalog | null>(null);
  const [selectedId, setSelectedId] = useState("");
  const [progress, setProgress] = useState<DownloadProgress | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let disposed = false;
    let removeProgressListener: (() => void) | undefined;
    let removeCatalogListener: (() => void) | undefined;

    const setInitialCatalog = (next: LocalModelCatalog) => {
      if (disposed) return;
      setCatalog(next);
      setSelectedId((current) =>
        current || next.activeModelId || next.models.find((model) => model.recommended)?.id || next.models[0]?.id || "",
      );
    };

    if (!isTauri) {
      setInitialCatalog(previewCatalog);
      return () => {
        disposed = true;
      };
    }

    void listen<DownloadProgress>("model-download-progress", (event) => {
      if (!disposed) setProgress(event.payload);
    }).then((remove) => {
      if (disposed) remove();
      else removeProgressListener = remove;
    });

    void listen<LocalModelCatalog>("local-model-catalog-changed", (event) => {
      if (!disposed) setInitialCatalog(event.payload);
    }).then((remove) => {
      if (disposed) remove();
      else removeCatalogListener = remove;
    });

    void invoke<LocalModelCatalog>("list_local_models")
      .then(setInitialCatalog)
      .catch((nextError) => {
        if (!disposed) setError(errorMessage(nextError));
      });

    return () => {
      disposed = true;
      removeProgressListener?.();
      removeCatalogListener?.();
    };
  }, []);

  const selected = useMemo(
    () => catalog?.models.find((model) => model.id === selectedId) ?? null,
    [catalog, selectedId],
  );

  const runModelAction = async () => {
    if (!selected || busy) return;
    setBusy(true);
    setError("");
    setProgress(null);

    if (!isTauri) {
      window.setTimeout(() => {
        setCatalog((current) => current && ({
          ...current,
          activeModelId: selected.id,
          models: current.models.map((model) => ({
            ...model,
            installed: model.id === selected.id ? true : model.installed,
            active: model.id === selected.id,
          })),
        }));
        setBusy(false);
      }, 550);
      return;
    }

    try {
      const command = selected.installed ? "select_local_model" : "download_local_model";
      const next = await invoke<LocalModelCatalog>(command, { modelId: selected.id });
      setCatalog(next);
      setProgress(null);
    } catch (nextError) {
      setError(errorMessage(nextError));
    } finally {
      setBusy(false);
    }
  };

  if (!catalog) {
    return <p className="model-loading">Loading the local model catalog…</p>;
  }

  const activeProgress = progress?.modelId === selectedId ? progress : null;
  const downloadingModelId = busy ? selectedId : catalog.downloadingModelId;
  const downloadingModel = catalog.models.find((model) => model.id === downloadingModelId);
  const downloading = Boolean(downloadingModelId);
  const progressPercent = Math.min(100, Math.max(0, activeProgress?.percent ?? 0));
  const actionLabel = selected?.active
    ? "Active model"
    : selected?.installed
      ? "Use this model"
      : `Download ${selected?.downloadSize ?? "model"}`;

  return (
    <>
      <div className="model-picker" role="radiogroup" aria-label="Local rewrite model">
        {catalog.models.map((model) => (
          <label
            className={`model-option${selectedId === model.id ? " selected" : ""}${model.active ? " active" : ""}`}
            key={model.id}
          >
            <input
              type="radio"
              name="local-model"
              value={model.id}
              checked={selectedId === model.id}
              onChange={() => {
                setSelectedId(model.id);
                setError("");
                setProgress(null);
              }}
              disabled={downloading}
            />
            <span className="model-radio" aria-hidden="true"><span /></span>
            <span className="model-option-copy">
              <span className="model-title-line">
                <strong>{model.name}</strong>
                <span className={`model-rank${model.recommended ? " recommended" : ""}`}>{model.recommendation}</span>
                {model.active && <span className="model-installed active">Active</span>}
                {!model.active && model.installed && <span className="model-installed">Installed</span>}
              </span>
              <span className="model-description">{model.summary}</span>
              <span className="model-specs">
                <span>{model.parameters} parameters</span>
                <span>{model.quantization}</span>
                <span>{model.downloadSize}</span>
                <span>{model.license}</span>
              </span>
            </span>
          </label>
        ))}
      </div>

      <div className="model-action-area">
        <div className="model-action-copy">
          {downloading && downloadingModel && (
            <>
              <div className="download-status">
                <span>Downloading {downloadingModel.name}</span>
                <span>
                  {activeProgress
                    ? `${formatBytes(activeProgress.downloadedBytes)}${activeProgress.totalBytes ? ` of ${formatBytes(activeProgress.totalBytes)}` : ""}`
                    : "Connecting…"}
                </span>
              </div>
              <div className="download-track" aria-label="Model download progress">
                <span style={{ width: `${progressPercent}%` }} />
              </div>
            </>
          )}
          {!downloading && (
            <p>
              Models stay on this Mac. Downloading does not enable rewriting until the local inference runtime is connected.
            </p>
          )}
        </div>
        <button
          className="button primary model-action-button"
          type="button"
          onClick={runModelAction}
          disabled={!selected || selected.active || downloading}
        >
          {downloading ? "Downloading…" : actionLabel}
        </button>
      </div>

      {error && <p className="model-error" role="alert">{error}</p>}

      <div className="model-cache-location">
        <span>Model cache</span>
        <code title={catalog.cacheDirectory}>{catalog.cacheDirectory}</code>
      </div>
    </>
  );
}
