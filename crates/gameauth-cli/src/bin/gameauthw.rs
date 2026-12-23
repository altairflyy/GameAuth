#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::process::{Command, ExitCode};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Windowless launcher wrapper for Steam LaunchOptions and HKCU URI handlers.
/// Spawns sibling `gameauth.exe` with `CREATE_NO_WINDOW`, waits for completion,
/// and propagates its exit code so Steam tracks session lifecycle cleanly.
fn main() -> ExitCode {
    let Ok(current) = std::env::current_exe() else {
        return ExitCode::FAILURE;
    };
    let Some(dir) = current.parent() else {
        return ExitCode::FAILURE;
    };
    let cli = dir.join("gameauth.exe");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return ExitCode::SUCCESS;
    }

    match Command::new(cli)
        .args(&args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
    {
        Ok(status) => match status.code() {
            Some(0) => ExitCode::SUCCESS,
            Some(code) => ExitCode::from((code & 0xFF) as u8),
            None => ExitCode::FAILURE,
        },
        Err(_) => ExitCode::FAILURE,
    }
}
