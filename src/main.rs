#[cfg(not(target_os = "macos"))]
compile_error!("grammy currently supports macOS only");

mod text_extractor;

use std::io::{self, Write};
use std::process::ExitCode;
use std::thread;

use text_extractor::{ExtractionEvent, MacOsTextExtractor, TextExtractor, TextSnapshot};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut extractor = MacOsTextExtractor::new()?;

    loop {
        for event in extractor.poll()? {
            match event {
                ExtractionEvent::TextChanged(snapshot) => emit_snapshot(&snapshot)?,
                ExtractionEvent::Status(message) => eprintln!("[grammy] {message}"),
            }
        }
        thread::sleep(extractor.poll_interval());
    }
}

fn emit_snapshot(snapshot: &TextSnapshot) -> Result<(), String> {
    let json = serde_json::to_string(snapshot).map_err(|error| error.to_string())?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{json}").map_err(|error| error.to_string())?;
    stdout.flush().map_err(|error| error.to_string())
}
