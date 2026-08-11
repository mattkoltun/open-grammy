#[cfg(not(target_os = "macos"))]
compile_error!("grammy currently supports macOS only");

pub mod desktop;
pub mod text_extractor;
