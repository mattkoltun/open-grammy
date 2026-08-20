use std::{
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Mutex,
};

use encoding_rs::UTF_8;
use llama_cpp_2::{
    context::params::LlamaContextParams,
    llama_backend::LlamaBackend,
    llama_batch::LlamaBatch,
    model::{AddBos, LlamaChatMessage, LlamaModel, params::LlamaModelParams},
    sampling::LlamaSampler,
};

const MIN_CONTEXT_TOKENS: u32 = 2_048;
const MAX_CONTEXT_TOKENS: u32 = 8_192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelTarget {
    pub id: String,
    pub family: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionRequest {
    pub model: ModelTarget,
    pub system_prompt: String,
    pub user_prompt: String,
    pub max_output_tokens: u32,
    pub disable_reasoning: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub text: String,
    pub model_id: String,
}

pub trait LlmEngine: Send + Sync {
    fn complete(&self, request: CompletionRequest) -> Result<Completion, String>;
}

#[derive(Default)]
pub struct LlamaCppLlm {
    runtime: Mutex<Option<LlamaRuntime>>,
}

struct LlamaRuntime {
    backend: LlamaBackend,
    loaded_model: Option<LoadedModel>,
}

struct LoadedModel {
    id: String,
    path: PathBuf,
    model: LlamaModel,
}

impl LlamaCppLlm {
    fn initialize_runtime() -> Result<LlamaRuntime, String> {
        let mut backend = LlamaBackend::init()
            .map_err(|error| format!("Could not initialize the llama.cpp backend: {error}"))?;
        backend.void_logs();
        Ok(LlamaRuntime {
            backend,
            loaded_model: None,
        })
    }

    fn ensure_model<'a>(
        runtime: &'a mut LlamaRuntime,
        target: &ModelTarget,
    ) -> Result<&'a LlamaModel, String> {
        let model_changed = runtime
            .loaded_model
            .as_ref()
            .is_none_or(|loaded| loaded.id != target.id || loaded.path != target.path);

        if model_changed {
            let params = if runtime.backend.supports_gpu_offload() {
                LlamaModelParams::default().with_n_gpu_layers(u32::MAX)
            } else {
                LlamaModelParams::default()
            };
            let model = LlamaModel::load_from_file(&runtime.backend, &target.path, &params)
                .map_err(|error| {
                    format!(
                        "Could not load local model {} from {}: {error}",
                        target.id,
                        target.path.display()
                    )
                })?;
            runtime.loaded_model = Some(LoadedModel {
                id: target.id.clone(),
                path: target.path.clone(),
                model,
            });
        }

        Ok(&runtime
            .loaded_model
            .as_ref()
            .expect("a model was loaded above")
            .model)
    }

    fn render_prompt(model: &LlamaModel, request: &CompletionRequest) -> Result<String, String> {
        let user_prompt =
            if request.disable_reasoning && request.model.family.eq_ignore_ascii_case("Qwen3") {
                format!("/no_think\n{}", request.user_prompt)
            } else {
                request.user_prompt.clone()
            };
        let messages = [
            LlamaChatMessage::new("system".into(), request.system_prompt.clone())
                .map_err(|error| format!("Could not create the system message: {error}"))?,
            LlamaChatMessage::new("user".into(), user_prompt)
                .map_err(|error| format!("Could not create the edit message: {error}"))?,
        ];
        let template = model
            .chat_template(None)
            .map_err(|error| format!("The selected model has no usable chat template: {error}"))?;
        model
            .apply_chat_template(&template, &messages, true)
            .map_err(|error| format!("Could not apply the model's chat template: {error}"))
    }

    fn generate(
        backend: &LlamaBackend,
        model: &LlamaModel,
        prompt: &str,
        max_output_tokens: u32,
    ) -> Result<String, String> {
        let prompt_tokens = model
            .str_to_token(prompt, AddBos::Always)
            .map_err(|error| format!("Could not tokenize the light-edit prompt: {error}"))?;
        if prompt_tokens.is_empty() {
            return Err("The light-edit prompt produced no model tokens".into());
        }

        let required_tokens = prompt_tokens
            .len()
            .saturating_add(max_output_tokens as usize)
            .saturating_add(1);
        if required_tokens > MAX_CONTEXT_TOKENS as usize {
            return Err(format!(
                "The captured text is too long for the local rewrite context (requires approximately {required_tokens} tokens; limit is {MAX_CONTEXT_TOKENS})"
            ));
        }
        let context_tokens = u32::try_from(required_tokens)
            .unwrap_or(MAX_CONTEXT_TOKENS)
            .max(MIN_CONTEXT_TOKENS);
        let context_size =
            NonZeroU32::new(context_tokens).expect("the minimum context size is greater than zero");
        let context_params = LlamaContextParams::default().with_n_ctx(Some(context_size));
        let mut context = model
            .new_context(backend, context_params)
            .map_err(|error| format!("Could not create the local model context: {error}"))?;

        let mut batch = LlamaBatch::new(prompt_tokens.len().max(1), 1);
        batch
            .add_sequence(&prompt_tokens, 0, false)
            .map_err(|error| format!("Could not prepare the light-edit prompt: {error}"))?;
        context
            .decode(&mut batch)
            .map_err(|error| format!("The local model could not read the prompt: {error}"))?;

        let mut sampler = LlamaSampler::greedy();
        let mut decoder = UTF_8.new_decoder();
        let mut output = String::new();
        let mut position = batch.n_tokens();

        for _ in 0..max_output_tokens {
            let token = sampler.sample(&context, batch.n_tokens() - 1);
            sampler.accept(token);
            if model.is_eog_token(token) {
                break;
            }

            let piece = model
                .token_to_piece(token, &mut decoder, true, None)
                .map_err(|error| format!("Could not decode the model output: {error}"))?;
            output.push_str(&piece);

            batch.clear();
            batch
                .add(token, position, &[0], true)
                .map_err(|error| format!("Could not continue local generation: {error}"))?;
            position += 1;
            context
                .decode(&mut batch)
                .map_err(|error| format!("The local model stopped during generation: {error}"))?;
        }

        let output = remove_reasoning_trace(&output);
        if output.is_empty() {
            return Err("The local model returned an empty rewrite".into());
        }
        Ok(output)
    }
}

impl LlmEngine for LlamaCppLlm {
    fn complete(&self, request: CompletionRequest) -> Result<Completion, String> {
        if !Path::new(&request.model.path).is_file() {
            return Err(format!(
                "The selected model file is missing: {}",
                request.model.path.display()
            ));
        }

        let mut runtime_guard = self
            .runtime
            .lock()
            .map_err(|_| "The local model runtime lock is unavailable".to_string())?;
        if runtime_guard.is_none() {
            *runtime_guard = Some(Self::initialize_runtime()?);
        }
        let runtime = runtime_guard
            .as_mut()
            .expect("the llama.cpp runtime was initialized above");
        let prompt = {
            let model = Self::ensure_model(runtime, &request.model)?;
            Self::render_prompt(model, &request)?
        };
        let model = runtime
            .loaded_model
            .as_ref()
            .expect("the selected model is loaded");
        let text = Self::generate(
            &runtime.backend,
            &model.model,
            &prompt,
            request.max_output_tokens,
        )?;

        Ok(Completion {
            text,
            model_id: request.model.id,
        })
    }
}

fn remove_reasoning_trace(output: &str) -> String {
    let trimmed = output.trim();
    if let Some(end) = trimmed.rfind("</think>") {
        return trimmed[end + "</think>".len()..].trim().to_owned();
    }
    trimmed.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasoning_trace_is_removed_from_qwen_output() {
        assert_eq!(
            remove_reasoning_trace("<think>Do not expose this.</think>\nThe corrected text."),
            "The corrected text."
        );
    }

    #[test]
    fn ordinary_output_is_only_trimmed() {
        assert_eq!(
            remove_reasoning_trace("  Keep this text.\n"),
            "Keep this text."
        );
    }
}
