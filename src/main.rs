#[cfg(not(target_os = "macos"))]
compile_error!("grammy currently supports macOS only");

mod observer;

use std::process::ExitCode;

fn main() -> ExitCode {
    match observer::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
