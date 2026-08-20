#[cfg(not(target_os = "macos"))]
compile_error!("grammy currently supports macOS only");

pub mod desktop;
pub mod grammar_agent;
pub mod llm;
pub mod local_models;
pub mod text_extractor;
