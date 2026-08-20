use std::time::Duration;

use serde::Serialize;

mod macos;

pub use macos::{MacOsTextExtractor, replace_focused_text};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TextSnapshot {
    pub pid: libc::pid_t,
    pub application: String,
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtractionEvent {
    TextChanged(TextSnapshot),
    Status(String),
}

/// Platform-independent boundary for focused-text sources.
///
/// A future Windows implementation or a deterministic test double can implement
/// this trait without changing the LLM, overlay, or output layers.
pub trait TextExtractor {
    fn poll(&mut self) -> Result<Vec<ExtractionEvent>, String>;
    fn poll_interval(&self) -> Duration;
}
