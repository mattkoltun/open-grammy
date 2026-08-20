use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::{fs::File, io::AsyncWriteExt};

const MODEL_DIRECTORY: &str = "models";
const SELECTION_FILENAME: &str = "local-model.json";
const PROGRESS_EVENT: &str = "model-download-progress";
const CATALOG_EVENT: &str = "local-model-catalog-changed";

#[derive(Clone, Copy)]
struct ModelDefinition {
    id: &'static str,
    name: &'static str,
    family: &'static str,
    summary: &'static str,
    parameters: &'static str,
    quantization: &'static str,
    download_size: &'static str,
    license: &'static str,
    repository_url: &'static str,
    download_url: &'static str,
    filename: &'static str,
    sha256: &'static str,
    recommendation: &'static str,
    recommended: bool,
}

const MODELS: &[ModelDefinition] = &[
    ModelDefinition {
        id: "qwen3-1.7b-q4-k-m",
        name: "Qwen3 1.7B",
        family: "Qwen3",
        summary: "The strongest size-to-quality balance in this catalog for everyday grammar correction and concise rewrites.",
        parameters: "1.7B",
        quantization: "Q4_K_M",
        download_size: "1.28 GB",
        license: "Apache 2.0",
        repository_url: "https://huggingface.co/ggml-org/Qwen3-1.7B-GGUF",
        download_url: "https://huggingface.co/ggml-org/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf?download=true",
        filename: "Qwen3-1.7B-Q4_K_M.gguf",
        sha256: "d2387ca2dbfee2ffabce7120d3770dadca0b293052bc2f0e138fdc940d9bc7b5",
        recommendation: "Recommended",
        recommended: true,
    },
    ModelDefinition {
        id: "qwen3-0.6b-q4-k-m",
        name: "Qwen3 0.6B",
        family: "Qwen3",
        summary: "A compact option for the quickest responses and lowest memory use, with a smaller quality ceiling.",
        parameters: "0.6B",
        quantization: "Q4_K_M",
        download_size: "484 MB",
        license: "Apache 2.0",
        repository_url: "https://huggingface.co/QuantFactory/Qwen3-0.6B-GGUF",
        download_url: "https://huggingface.co/QuantFactory/Qwen3-0.6B-GGUF/resolve/main/Qwen3-0.6B.Q4_K_M.gguf?download=true",
        filename: "Qwen3-0.6B.Q4_K_M.gguf",
        sha256: "7af3fdf842f87b24672f8a7f1dd50404043f0bfb71093ff91c31d2b49df4631d",
        recommendation: "Fastest",
        recommended: false,
    },
    ModelDefinition {
        id: "qwen2.5-3b-instruct-q4-k-m",
        name: "Qwen2.5 3B Instruct",
        family: "Qwen2.5",
        summary: "A larger instruction-tuned option when rewrite quality matters more than download size and latency.",
        parameters: "3.09B",
        quantization: "Q4_K_M",
        download_size: "2.10 GB",
        license: "Qwen Research",
        repository_url: "https://huggingface.co/Qwen/Qwen2.5-3B-Instruct-GGUF",
        download_url: "https://huggingface.co/Qwen/Qwen2.5-3B-Instruct-GGUF/resolve/main/qwen2.5-3b-instruct-q4_k_m.gguf?download=true",
        filename: "qwen2.5-3b-instruct-q4_k_m.gguf",
        sha256: "626b4a6678b86442240e33df819e00132d3ba7dddfe1cdc4fbb18e0a9615c62d",
        recommendation: "Higher quality",
        recommended: false,
    },
    ModelDefinition {
        id: "llama-3.2-3b-instruct-q4-k-m",
        name: "Llama 3.2 3B Instruct",
        family: "Llama 3.2",
        summary: "A capable English-first alternative with broad llama.cpp support and a larger local footprint.",
        parameters: "3B",
        quantization: "Q4_K_M",
        download_size: "2.02 GB",
        license: "Llama 3.2 Community",
        repository_url: "https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF",
        download_url: "https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF/resolve/main/Llama-3.2-3B-Instruct-Q4_K_M.gguf?download=true",
        filename: "Llama-3.2-3B-Instruct-Q4_K_M.gguf",
        sha256: "6c1a2b41161032677be168d354123594c0e6e67d2b9227c84f296ad037c728ff",
        recommendation: "English alternative",
        recommended: false,
    },
];

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelInfo {
    id: String,
    name: String,
    family: String,
    summary: String,
    parameters: String,
    quantization: String,
    download_size: String,
    license: String,
    repository_url: String,
    recommendation: String,
    recommended: bool,
    installed: bool,
    active: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelCatalog {
    models: Vec<LocalModelInfo>,
    cache_directory: String,
    active_model_id: Option<String>,
    downloading_model_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveLocalModel {
    pub id: String,
    pub name: String,
    pub family: String,
    pub path: PathBuf,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DownloadProgress {
    model_id: String,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    percent: Option<f64>,
}

#[derive(Default)]
pub struct LocalModelManager {
    downloading_model_id: Mutex<Option<String>>,
}

impl LocalModelManager {
    fn downloading_model_id(&self) -> Option<String> {
        self.downloading_model_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn begin_download(&self, model_id: &str) -> Result<(), String> {
        let mut downloading = self
            .downloading_model_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some(current) = downloading.as_deref() {
            return Err(format!("A model download is already running: {current}"));
        }

        *downloading = Some(model_id.to_owned());
        Ok(())
    }

    fn finish_download(&self, model_id: &str) {
        let mut downloading = self
            .downloading_model_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if downloading.as_deref() == Some(model_id) {
            *downloading = None;
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalModelSelection {
    active_model_id: String,
}

fn definition(model_id: &str) -> Result<ModelDefinition, String> {
    MODELS
        .iter()
        .copied()
        .find(|model| model.id == model_id)
        .ok_or_else(|| format!("Unknown local model: {model_id}"))
}

fn model_cache_directory(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_cache_dir()
        .map(|directory| directory.join(MODEL_DIRECTORY))
        .map_err(|error| format!("Could not resolve the model cache directory: {error}"))
}

fn selection_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|directory| directory.join(SELECTION_FILENAME))
        .map_err(|error| format!("Could not resolve the model settings directory: {error}"))
}

fn read_active_model_id(app: &AppHandle, cache_directory: &Path) -> Option<String> {
    let path = selection_path(app).ok()?;
    let contents = fs::read_to_string(path).ok()?;
    let selection: LocalModelSelection = serde_json::from_str(&contents).ok()?;
    let model = definition(&selection.active_model_id).ok()?;
    cache_directory
        .join(model.filename)
        .is_file()
        .then_some(selection.active_model_id)
}

fn write_active_model_id(app: &AppHandle, model_id: &str) -> Result<(), String> {
    let path = selection_path(app)?;
    let parent = path
        .parent()
        .ok_or_else(|| "The model settings path has no parent directory".to_string())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Could not create the model settings directory: {error}"))?;
    let contents = serde_json::to_vec_pretty(&LocalModelSelection {
        active_model_id: model_id.to_owned(),
    })
    .map_err(|error| format!("Could not encode the model selection: {error}"))?;
    fs::write(path, contents)
        .map_err(|error| format!("Could not save the active model selection: {error}"))
}

fn build_catalog(
    app: &AppHandle,
    manager: &LocalModelManager,
) -> Result<LocalModelCatalog, String> {
    let cache_directory = model_cache_directory(app)?;
    let active_model_id = read_active_model_id(app, &cache_directory);
    let models = MODELS
        .iter()
        .map(|model| {
            let installed = cache_directory.join(model.filename).is_file();
            LocalModelInfo {
                id: model.id.into(),
                name: model.name.into(),
                family: model.family.into(),
                summary: model.summary.into(),
                parameters: model.parameters.into(),
                quantization: model.quantization.into(),
                download_size: model.download_size.into(),
                license: model.license.into(),
                repository_url: model.repository_url.into(),
                recommendation: model.recommendation.into(),
                recommended: model.recommended,
                installed,
                active: installed && active_model_id.as_deref() == Some(model.id),
            }
        })
        .collect();

    Ok(LocalModelCatalog {
        models,
        cache_directory: cache_directory.display().to_string(),
        active_model_id,
        downloading_model_id: manager.downloading_model_id(),
    })
}

pub fn active_local_model(app: &AppHandle) -> Result<ActiveLocalModel, String> {
    let cache_directory = model_cache_directory(app)?;
    let model_id = read_active_model_id(app, &cache_directory).ok_or_else(|| {
        "Choose and download a local model in Settings > AI models first".to_string()
    })?;
    let model = definition(&model_id)?;
    let path = cache_directory.join(model.filename);

    Ok(ActiveLocalModel {
        id: model.id.into(),
        name: model.name.into(),
        family: model.family.into(),
        path,
    })
}

fn emit_progress(app: &AppHandle, model_id: &str, downloaded: u64, total: Option<u64>) {
    let percent = total
        .filter(|total| *total > 0)
        .map(|total| downloaded as f64 / total as f64 * 100.0);
    let _ = app.emit(
        PROGRESS_EVENT,
        DownloadProgress {
            model_id: model_id.to_owned(),
            downloaded_bytes: downloaded,
            total_bytes: total,
            percent,
        },
    );
}

async fn download_and_verify(app: &AppHandle, model: ModelDefinition) -> Result<(), String> {
    let cache_directory = model_cache_directory(app)?;
    tokio::fs::create_dir_all(&cache_directory)
        .await
        .map_err(|error| format!("Could not create the model cache: {error}"))?;

    let destination = cache_directory.join(model.filename);
    if destination.is_file() {
        return Ok(());
    }

    let partial = cache_directory.join(format!("{}.part", model.filename));
    let result = async {
        let response = reqwest::Client::builder()
            .user_agent(concat!("grammy/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| format!("Could not create the download client: {error}"))?
            .get(model.download_url)
            .send()
            .await
            .map_err(|error| format!("Could not download {}: {error}", model.name))?
            .error_for_status()
            .map_err(|error| format!("The model server rejected the download: {error}"))?;

        let total = response.content_length();
        let mut stream = response.bytes_stream();
        let mut file = File::create(&partial)
            .await
            .map_err(|error| format!("Could not create the temporary model file: {error}"))?;
        let mut digest = Sha256::new();
        let mut downloaded = 0_u64;
        let mut last_progress = Instant::now() - Duration::from_secs(1);

        emit_progress(app, model.id, 0, total);

        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| format!("The model download was interrupted: {error}"))?;
            file.write_all(&chunk)
                .await
                .map_err(|error| format!("Could not write the model to disk: {error}"))?;
            digest.update(&chunk);
            downloaded += chunk.len() as u64;

            if last_progress.elapsed() >= Duration::from_millis(250) {
                emit_progress(app, model.id, downloaded, total);
                last_progress = Instant::now();
            }
        }

        file.flush()
            .await
            .map_err(|error| format!("Could not finish writing the model: {error}"))?;
        drop(file);

        let actual_hash = format!("{:x}", digest.finalize());
        if actual_hash != model.sha256 {
            return Err(format!(
                "The downloaded model failed its SHA-256 check (expected {}, received {actual_hash})",
                model.sha256
            ));
        }

        tokio::fs::rename(&partial, &destination)
            .await
            .map_err(|error| format!("Could not finalize the model download: {error}"))?;
        emit_progress(app, model.id, downloaded, Some(downloaded));
        Ok(())
    }
    .await;

    if result.is_err() {
        let _ = tokio::fs::remove_file(partial).await;
    }
    result
}

#[tauri::command]
pub fn list_local_models(
    app: AppHandle,
    manager: State<'_, LocalModelManager>,
) -> Result<LocalModelCatalog, String> {
    build_catalog(&app, &manager)
}

#[tauri::command]
pub async fn download_local_model(
    app: AppHandle,
    manager: State<'_, LocalModelManager>,
    model_id: String,
) -> Result<LocalModelCatalog, String> {
    let model = definition(&model_id)?;
    manager.begin_download(model.id)?;
    let result = download_and_verify(&app, model).await;
    manager.finish_download(model.id);
    result?;
    write_active_model_id(&app, model.id)?;
    let catalog = build_catalog(&app, &manager)?;
    let _ = app.emit(CATALOG_EVENT, catalog.clone());
    Ok(catalog)
}

#[tauri::command]
pub fn select_local_model(
    app: AppHandle,
    manager: State<'_, LocalModelManager>,
    model_id: String,
) -> Result<LocalModelCatalog, String> {
    let model = definition(&model_id)?;
    let model_path = model_cache_directory(&app)?.join(model.filename);
    if !model_path.is_file() {
        return Err(format!("Download {} before selecting it", model.name));
    }

    write_active_model_id(&app, model.id)?;
    let catalog = build_catalog(&app, &manager)?;
    let _ = app.emit(CATALOG_EVENT, catalog.clone());
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_identifiers_and_files_are_unique() {
        let identifiers: HashSet<_> = MODELS.iter().map(|model| model.id).collect();
        let filenames: HashSet<_> = MODELS.iter().map(|model| model.filename).collect();
        assert_eq!(identifiers.len(), MODELS.len());
        assert_eq!(filenames.len(), MODELS.len());
    }

    #[test]
    fn catalog_has_one_recommended_model_and_valid_hashes() {
        assert_eq!(MODELS.iter().filter(|model| model.recommended).count(), 1);
        assert!(
            MODELS
                .iter()
                .all(|model| model.sha256.len() == 64 && model.sha256.is_ascii())
        );
    }
}
