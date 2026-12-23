use crate::{OptimizeResult, ProviderAdapter, ProviderHealth, SessionContext};
use gameauth_core::backup::{ensure_backup, restore_backup, write_text_safe};
use gameauth_core::diag::Diagnostics;
use gameauth_core::process::{close_process_guarded, find_by_names};
use gameauth_core::{DetectedGame, GameAuthError, InstallInfo, LaunchMode, Platform, Result};
use gameauth_ipc::pipes::ubisoft_ipc_pipes;
use gameauth_ipc::registry::{
    list_uninstall_entries, parse_exe_from_command, read_reg_string, read_uri_protocol,
};
use gameauth_ipc::service::query_service;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;

pub struct UbisoftAdapter;

const DEFAULT_ROOTS: &[&str] = &[
    r"C:\Program Files (x86)\Ubisoft\Ubisoft Game Launcher",
    r"C:\Program Files\Ubisoft\Ubisoft Game Launcher",
];

pub fn settings_yaml_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(local)
            .join("Ubisoft Game Launcher")
            .join("settings.yaml"),
    )
}

pub fn find_ubisoft_root() -> Option<PathBuf> {
    // 1. Official Ubisoft Launcher registry keys
    for key in [
        r"SOFTWARE\WOW6432Node\Ubisoft\Launcher",
        r"SOFTWARE\Ubisoft\Launcher",
    ] {
        if let Some(dir) = read_reg_string(HKEY_LOCAL_MACHINE, key, Some("InstallDir")) {
            let p = PathBuf::from(dir.trim().trim_matches('"'));
            if p.join("upc.exe").exists() {
                return Some(p);
            }
        }
    }

    // 2. Windows Uninstall entries
    for entry in list_uninstall_entries() {
        let l = entry.display_name.to_ascii_lowercase();
        if l.contains("ubisoft connect") || l.contains("ubisoft game launcher") {
            if let Some(loc) = entry.install_location {
                let p = PathBuf::from(loc);
                if p.join("upc.exe").exists() {
                    return Some(p);
                }
            }
        }
    }

    // 3. uplay:// URI handler (only if not pointing at GameAuth)
    if let Some(cmd) = read_uri_protocol("uplay") {
        let lower = cmd.to_ascii_lowercase();
        if !lower.contains("gameauth") {
            if let Some(exe) = parse_exe_from_command(&cmd) {
                let p = PathBuf::from(exe);
                if let Some(parent) = p.parent() {
                    if parent.join("upc.exe").exists() {
                        return Some(parent.to_path_buf());
                    }
                }
            }
        }
    }

    // 4. Standard default locations
    for candidate in DEFAULT_ROOTS {
        let p = PathBuf::from(candidate);
        if p.join("upc.exe").exists() {
            return Some(p);
        }
    }
    None
}

/// Discovers candidate primary game `.exe` filenames in a Ubisoft game's install directory
/// (ignoring installers, crash reporters, anti-cheat stubs, and launcher helpers).
fn discover_game_exes(game: &DetectedGame) -> Vec<String> {
    let lower_name = game.name.to_ascii_lowercase();
    if lower_name.contains("rainbow six") {
        return vec!["RainbowSix.exe".to_string()];
    }

    let mut exes = Vec::new();
    let scan_dirs = [
        game.install_dir.clone(),
        game.install_dir.join("bin"),
        game.install_dir.join("Binaries").join("Win64"),
    ];
    for dir in scan_dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                continue;
            }
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let fl = fname.to_ascii_lowercase();
            if fl.contains("installer")
                || fl.contains("unins")
                || fl.contains("redist")
                || fl.contains("vcredist")
                || fl.contains("dxsetup")
                || fl.contains("crash")
                || fl.contains("ubisoft")
                || fl.contains("uplay")
                || fl.contains("launcher")
                || fl.contains("anticheat")
                || fl.contains("_be.exe")
                || fl.contains("_eac")
                || fl.contains("sen_")
            {
                continue;
            }
            if !exes.iter().any(|x: &String| x.eq_ignore_ascii_case(fname)) {
                exes.push(fname.to_string());
            }
        }
    }
    exes
}

impl ProviderAdapter for UbisoftAdapter {
    fn platform(&self) -> Platform {
        Platform::Ubisoft
    }

    fn detect_install(&self) -> InstallInfo {
        let root = find_ubisoft_root();
        let upc = root.as_ref().map(|r| r.join("upc.exe"));
        let installed = upc.as_ref().is_some_and(|p| p.exists());
        let uri_cmd = read_uri_protocol("uplay");
        let version = root.as_ref().and_then(|r| read_ubisoft_version(r));

        let mut notes = Vec::new();
        if installed {
            notes.push("Core backend upc.exe is separable from UplayWebCore.exe (CEF).".to_string());
        }
        if let Some(cfg) = settings_yaml_path() {
            if cfg.exists() {
                notes.push(format!("settings.yaml detected at {}", cfg.display()));
            }
        }

        InstallInfo {
            platform: Platform::Ubisoft,
            installed,
            version,
            root_dir: installed.then_some(root).flatten(),
            main_exe: installed.then_some(upc.clone()).flatten(),
            backend_exe: installed.then_some(upc).flatten(),
            tech_stack: "Custom C++ (upc.exe) + CEF (UplayWebCore.exe)".to_string(),
            uri_registered: uri_cmd.is_some(),
            uri_command: uri_cmd,
            notes,
        }
    }

    fn detect_games(&self) -> Vec<DetectedGame> {
        // Primary detection for Steam-owned Ubisoft titles is handled by the Steam scanner.
        Vec::new()
    }

    fn health(&self) -> ProviderHealth {
        let upc_running = find_by_names(&["upc.exe"])
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let webcore_count = find_by_names(&["UplayWebCore.exe"])
            .map(|v| v.len())
            .unwrap_or(0);
        let ipc_pipes = ubisoft_ipc_pipes();
        let services = vec![
            query_service("UpcElevationService"),
            query_service("sen_service"),
            query_service("BEService"),
        ];

        let mut notes = Vec::new();
        if upc_running && webcore_count > 0 {
            notes.push(format!(
                "{webcore_count} UplayWebCore.exe CEF subprocess(es) active alongside upc.exe"
            ));
        }
        if !ipc_pipes.is_empty() {
            notes.push(format!(
                "{} Ubisoft IPC named pipe(s) active",
                ipc_pipes.len()
            ));
        }

        ProviderHealth {
            platform: Platform::Ubisoft,
            backend_running: upc_running,
            frontend_ui_count: webcore_count,
            ipc_pipes,
            services,
            vault_configured: false,
            notes,
        }
    }

    fn process_filter(&self, name: &str) -> bool {
        let l = name.to_ascii_lowercase();
        l == "upc.exe"
            || l == "ubisoftgamelauncher.exe"
            || l == "ubisoftgamelauncher64.exe"
            || l == "ubisoftconnect.exe"
            || l == "uplaywebcore.exe"
            || l == "uplayservice.exe"
            || l == "upcelevationservice.exe"
            || l == "rainbowsix.exe"
            || l == "rainbowsix_be.exe"
            || l == "rainbowsix_eac.exe"
            || l == "rainbowsixlauncher.exe"
            || l == "sen_launcher.exe"
    }

    fn prepare_launch(
        &self,
        game: &DetectedGame,
        mode: LaunchMode,
        diag: &Diagnostics,
        dry_run: bool,
    ) -> Result<SessionContext> {
        let mut ctx = SessionContext::empty();
        ctx.game_exes = discover_game_exes(game);
        if mode == LaunchMode::Fallback {
            return Ok(ctx);
        }

        let install = self.detect_install();
        let Some(upc) = install.backend_exe else {
            return Err(GameAuthError::NotFound("upc.exe".to_string()));
        };

        let already_running = !find_by_names(&["upc.exe"])?.is_empty();
        if already_running {
            diag.info("ubisoft", "upc.exe already running; reusing active session", None);
            ctx.notes.push("Reused running upc.exe session".to_string());
            return Ok(ctx);
        }

        // NOTE: `-uplay_silent -uplay_steam_mode` exits within seconds if no Steam game
        // attaches immediately; `-uplay_silent` alone stays resident with all 8 IPC pipes
        // ready so Steam's game launcher -> UbisoftGameLauncher handoff never hits
        // `GameStarter.cpp error code: 5` (ACCESS_DENIED).
        let args = vec!["-uplay_silent"];

        if dry_run {
            ctx.notes.push(format!(
                "[dry-run] Would launch: {} {}",
                upc.display(),
                args.join(" ")
            ));
            return Ok(ctx);
        }

        diag.info(
            "ubisoft",
            "starting minimal upc.exe backend",
            Some(serde_json::json!({ "args": args, "game_id": game.id })),
        );

        let child = Command::new(&upc)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let pid = child.id();
        ctx.spawned_pids.push((pid, "upc.exe".to_string()));

        // Wait cleanly (bounded, non-aggressive) for core IPC named pipes to appear.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        while std::time::Instant::now() < deadline {
            if ubisoft_ipc_pipes().len() >= 6 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }

        let pipes = ubisoft_ipc_pipes();
        diag.info(
            "ubisoft",
            "upc.exe IPC readiness check",
            Some(serde_json::json!({ "pipe_count": pipes.len(), "pid": pid })),
        );
        Ok(ctx)
    }

    fn post_launch(
        &self,
        game: &DetectedGame,
        mode: LaunchMode,
        ctx: &mut SessionContext,
        diag: &Diagnostics,
    ) -> Result<()> {
        if mode != LaunchMode::PruneCef {
            return Ok(());
        }

        // Wait until the actual game process is alive before pruning UplayWebCore.exe!
        // Pruning while upc.exe is still in PlayGame / GameStarter handshake stalls launch.
        let target_exes = if !ctx.game_exes.is_empty() {
            ctx.game_exes.clone()
        } else {
            discover_game_exes(game)
        };

        if !target_exes.is_empty() {
            let name_refs: Vec<&str> = target_exes.iter().map(|s| s.as_str()).collect();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
            let mut game_started = false;
            while std::time::Instant::now() < deadline {
                if !find_by_names(&name_refs).unwrap_or_default().is_empty() {
                    game_started = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1000));
            }
            if !game_started {
                diag.warn(
                    "ubisoft",
                    "skipping CEF pruning: target game executable did not start within 90s",
                    Some(serde_json::json!({ "game": game.name })),
                );
                return Ok(());
            }
            // Brief stabilization once the game process is live.
            std::thread::sleep(std::time::Duration::from_secs(5));
        } else {
            // Unknown game exe layout: wait conservatively before pruning.
            std::thread::sleep(std::time::Duration::from_secs(20));
        }

        // Only prune UplayWebCore.exe if core upc.exe and IPC pipes are healthy.
        let upc_alive = !find_by_names(&["upc.exe"])?.is_empty();
        let pipes = ubisoft_ipc_pipes();
        if !upc_alive || pipes.is_empty() {
            diag.warn(
                "ubisoft",
                "skipping CEF pruning: upc.exe or IPC pipes not ready",
                Some(serde_json::json!({ "upc_alive": upc_alive, "pipe_count": pipes.len() })),
            );
            return Ok(());
        }

        let webcores = find_by_names(&["UplayWebCore.exe"])?;
        diag.info(
            "ubisoft",
            "opt-in prune-cef targeting UplayWebCore.exe",
            Some(serde_json::json!({ "count": webcores.len() })),
        );

        for wc in webcores {
            match close_process_guarded(wc.pid, &wc.name, 1500, true) {
                Ok(true) => ctx.pruned_pids.push(wc.pid),
                Ok(false) => {}
                Err(e) => {
                    diag.warn("ubisoft", &format!("skipping {}: {e}", wc.pid), None);
                }
            }
        }
        ctx.notes.push(format!(
            "Pruned {} UplayWebCore.exe CEF subprocess(es) while preserving upc.exe & anti-cheat",
            ctx.pruned_pids.len()
        ));
        Ok(())
    }

    fn post_exit(&self, ctx: &SessionContext, diag: &Diagnostics) {
        // Keep upc.exe alive if a game launcher stub exited while the real game or
        // handoff helper is still running.
        let mut watch_names: Vec<&str> = vec![
            "UbisoftGameLauncher.exe",
            "UbisoftGameLauncher64.exe",
            "sen_launcher.exe",
            "RainbowSix.exe",
            "RainbowSix_BE.exe",
            "RainbowSix_EAC.exe",
        ];
        for exe in &ctx.game_exes {
            watch_names.push(exe.as_str());
        }
        let still_active = find_by_names(&watch_names)
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        if still_active {
            diag.info(
                "ubisoft",
                "keeping upc.exe alive because game or launcher handoff is still active",
                None,
            );
            return;
        }

        // Only close upc.exe if GameAuth itself spawned it for this session.
        for (pid, name) in &ctx.spawned_pids {
            if name.eq_ignore_ascii_case("upc.exe") {
                match close_process_guarded(*pid, name, 4000, false) {
                    Ok(closed) => diag.info(
                        "ubisoft",
                        "post-exit graceful shutdown of spawned upc.exe",
                        Some(serde_json::json!({ "pid": pid, "closed": closed })),
                    ),
                    Err(e) => diag.warn("ubisoft", &format!("post-exit error: {e}"), None),
                }
            }
        }
    }

    fn optimize_config(&self, restore: bool) -> Result<OptimizeResult> {
        let Some(cfg_path) = settings_yaml_path() else {
            return Err(GameAuthError::NotFound(
                "LOCALAPPDATA not set for Ubisoft settings.yaml".to_string(),
            ));
        };
        if !cfg_path.exists() {
            return Err(GameAuthError::NotFound(cfg_path.display().to_string()));
        }

        if restore {
            let restored = restore_backup(&cfg_path)?;
            return Ok(OptimizeResult {
                platform: Platform::Ubisoft,
                config_path: cfg_path.display().to_string(),
                backup_path: None,
                changed: restored,
                summary: if restored {
                    "Restored original settings.yaml from .gameauth.bak".to_string()
                } else {
                    "No .gameauth.bak backup found to restore".to_string()
                },
            });
        }

        let bak = ensure_backup(&cfg_path)?;
        let original = fs::read_to_string(&cfg_path)?;
        let (updated, changed) = optimize_settings_yaml(&original);
        if changed {
            write_text_safe(&cfg_path, &updated)?;
        }

        Ok(OptimizeResult {
            platform: Platform::Ubisoft,
            config_path: cfg_path.display().to_string(),
            backup_path: Some(bak.display().to_string()),
            changed,
            summary: if changed {
                "Disabled overlay, spotlight, and auto-start in settings.yaml (backup preserved)".to_string()
            } else {
                "settings.yaml already optimized".to_string()
            },
        })
    }
}

/// Minimal section-aware YAML patcher that preserves formatting, comments, and CRLF/LF.
pub fn optimize_settings_yaml(input: &str) -> (String, bool) {
    let newline = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let mut section = String::new();
    let mut changed = false;
    let mut out_lines: Vec<String> = Vec::new();

    for line in input.lines() {
        let trimmed = line.trim();
        if !line.starts_with(' ') && !line.starts_with('\t') && trimmed.ends_with(':') {
            section = trimmed.trim_end_matches(':').to_string();
            out_lines.push(line.to_string());
            continue;
        }

        let new_line = match (section.as_str(), trimmed) {
            ("overlay", "enabled: true") => {
                changed = true;
                line.replacen("enabled: true", "enabled: false", 1)
            }
            ("spotlight", "enabled: true") => {
                changed = true;
                line.replacen("enabled: true", "enabled: false", 1)
            }
            ("user", "start_on_windows_start: true") => {
                changed = true;
                line.replacen("start_on_windows_start: true", "start_on_windows_start: false", 1)
            }
            ("user", "closebehavior: CloseBehavior_Undefined") => {
                changed = true;
                line.replacen("CloseBehavior_Undefined", "CloseBehavior_Minimize", 1)
            }
            _ => line.to_string(),
        };
        out_lines.push(new_line);
    }

    let mut result = out_lines.join(newline);
    if input.ends_with('\n') {
        result.push_str(newline);
    }
    (result, changed)
}

fn read_ubisoft_version(root: &Path) -> Option<String> {
    let ver_file = root.join("version.txt");
    if let Ok(v) = fs::read_to_string(ver_file) {
        let t = v.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimizes_settings_yaml_without_corrupting_other_sections() {
        let sample = "overlay:\r\n  enabled: true\r\n  fps_enabled: false\r\nspotlight:\r\n  enabled: true\r\nautoPatching:\r\n  enabled: true\r\nuser:\r\n  closebehavior: CloseBehavior_Undefined\r\n";
        let (out, changed) = optimize_settings_yaml(sample);
        assert!(changed);
        assert!(out.contains("overlay:\r\n  enabled: false"));
        assert!(out.contains("spotlight:\r\n  enabled: false"));
        assert!(out.contains("autoPatching:\r\n  enabled: true"));
        assert!(out.contains("CloseBehavior_Minimize"));

        let (out2, changed2) = optimize_settings_yaml(&out);
        assert!(!changed2);
        assert_eq!(out, out2);
    }
}
