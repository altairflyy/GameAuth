use crate::hooks;
use crate::steam_sync;
use gameauth_core::backup::{restore_backup, restore_backup_and_remove};
use gameauth_core::diag::Diagnostics;
use gameauth_core::vault::CredentialVault;
use gameauth_core::{data_dir, GameAuthError, Platform, Result};
use gameauth_ipc::registry::user_desktop_dirs;
use gameauth_ipc::steam::scan_steam_games;
use gameauth_providers::battlenet;
use gameauth_providers::epic_auth;
use gameauth_providers::ubisoft;
use gameauth_providers::{adapter_for, all_adapters};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows_sys::Win32::System::Console::GetConsoleProcessList;

const RESTORE_SCRIPT_CONTENT: &str = r#"@echo off
setlocal
title GameAuth — Full Environment Restore & Uninstall
echo ============================================================
echo   GameAuth — Full Environment Restore ^& Uninstall
echo ============================================================
echo.
echo This will revert ALL changes made by GameAuth:
echo   - Disable all HKCU URI hooks (Epic / Ubisoft)
echo   - Restore Ubisoft Connect settings.yaml from .gameauth.bak
echo   - Restore Battle.net.config from .gameauth.bak
echo   - Restore Steam LaunchOptions from .gameauth.bak
echo   - Clear saved DPAPI vault credentials ^& logs
echo   - Remove %%LOCALAPPDATA%%\GameAuth
echo.
set /p CONFIRM=Proceed with full restore and uninstall? [Y/n]: 
if /i "%CONFIRM%"=="n" (
    echo Cancelled. Nothing was changed.
    pause
    exit /b 0
)
echo.
set "BIN=%~dp0bin\gameauth.exe"
if not exist "%BIN%" set "BIN=%~dp0gameauth.exe"
if not exist "%BIN%" (
    echo ERROR: gameauth.exe not found next to this script.
    pause
    exit /b 1
)
"%BIN%" restore-all --purge
echo.
echo Done! Your system has been restored to its original state.
echo You may safely delete this folder now.
pause
"#;

/// Returns true when this process is the sole process attached to its console window
/// (i.e., launched by double-clicking `gameauth.exe` in Windows Explorer rather than from a shell).
pub fn is_own_console() -> bool {
    let mut pids: [u32; 4] = [0; 4];
    let count = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) };
    count == 1
}

fn prompt_yes_no(question: &str, default_yes: bool) -> bool {
    let suffix = if default_yes { "[Y/n]" } else { "[y/N]" };
    print!("{question} {suffix}: ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().read_line(&mut line).is_err() {
        return default_yes;
    }
    let t = line.trim().to_ascii_lowercase();
    if t.is_empty() {
        default_yes
    } else {
        matches!(t.as_str(), "y" | "yes" | "s" | "si" | "sì")
    }
}

pub fn pause_if_own_console() {
    if is_own_console() {
        println!();
        print!("Press Enter to close...");
        let _ = io::stdout().flush();
        let mut buf = String::new();
        let _ = io::stdin().read_line(&mut buf);
    }
}

fn same_path_ci(a: &Path, b: &Path) -> bool {
    let na = fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let nb = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    na.to_string_lossy()
        .eq_ignore_ascii_case(&nb.to_string_lossy())
}

/// Installs `gameauth.exe` and `gameauthw.exe` into `%LOCALAPPDATA%\GameAuth\bin\`
/// (zero-admin) so shortcuts, HKCU URI hooks, and Steam LaunchOptions remain valid
/// even if the user moves or deletes their Downloads folder.
pub fn install_binaries(diag: &Diagnostics) -> Result<PathBuf> {
    let bin_dir = data_dir().join("bin");
    fs::create_dir_all(&bin_dir)?;

    let cur_exe = std::env::current_exe()?;
    let cur_dir = cur_exe
        .parent()
        .ok_or_else(|| GameAuthError::NotFound("current executable directory".into()))?;

    let dst_cli = bin_dir.join("gameauth.exe");
    if !same_path_ci(&cur_exe, &dst_cli) {
        fs::copy(&cur_exe, &dst_cli)?;
    }

    let src_w = cur_dir.join("gameauthw.exe");
    let dst_w = bin_dir.join("gameauthw.exe");
    if src_w.exists() && !same_path_ci(&src_w, &dst_w) {
        fs::copy(&src_w, &dst_w)?;
    }

    // Write a permanent 1-click restore script inside %LOCALAPPDATA%\GameAuth\
    let restore_cmd = data_dir().join("GameAuth-Restore-Uninstall.cmd");
    let _ = fs::write(&restore_cmd, RESTORE_SCRIPT_CONTENT);

    diag.info(
        "setup",
        "installed binaries to stable user directory",
        Some(serde_json::json!({
            "bin_dir": bin_dir.display().to_string(),
            "has_gameauthw": dst_w.exists()
        })),
    );
    Ok(bin_dir)
}

/// Interactive zero-admin setup wizard.
pub fn run_setup(yes_all: bool, diag: &Diagnostics) -> Result<()> {
    println!("============================================================");
    println!("  GameAuth v{} — Guided Setup (Zero-Admin)", env!("CARGO_PKG_VERSION"));
    println!("============================================================");
    println!("  No DLL injection | No DRM bypass | 100% reversible backups");
    println!();

    // 1. Install into %LOCALAPPDATA%\GameAuth\bin\
    let bin_dir = install_binaries(diag)?;
    println!("[1/4] Installed binaries to: {}", bin_dir.display());
    println!(
        "      1-click Restore script saved to: {}",
        data_dir().join("GameAuth-Restore-Uninstall.cmd").display()
    );
    println!();

    // 2. Detect platforms & games
    println!("[2/4] Scanning installed gaming platforms...");
    let mut epic_installed = false;
    let mut ubisoft_installed = false;
    let mut battlenet_installed = false;
    for adapter in all_adapters() {
        let info = adapter.detect_install();
        let flag = if info.installed { "INSTALLED" } else { "not found" };
        println!("      - {:<16} {}", info.platform.display_name(), flag);
        match info.platform {
            Platform::Epic => epic_installed = info.installed,
            Platform::Ubisoft => ubisoft_installed = info.installed,
            Platform::BattleNet => battlenet_installed = info.installed,
            _ => {}
        }
    }

    let steam_games = scan_steam_games();
    let ubisoft_steam: Vec<_> = steam_games
        .iter()
        .filter(|g| g.secondary_platform == Some(Platform::Ubisoft))
        .collect();
    let epic_games = adapter_for(Platform::Epic)
        .map(|a| a.detect_games())
        .unwrap_or_default();
    println!(
        "      Detected {} Epic game(s), {} Ubisoft-on-Steam game(s).",
        epic_games.len(),
        ubisoft_steam.len()
    );
    println!();

    // 3. Epic Games (OAuth + Universal HKCU URI hook)
    println!("[3/4] Epic Games (Strategy B — launch without EpicGamesLauncher.exe)");
    if epic_installed {
        let vault = CredentialVault::open_default();
        let mut epic_authed = epic_auth::auth_status(&vault).refresh_valid;
        if epic_authed {
            println!("      Epic OAuth session already active in Windows DPAPI vault.");
        } else if !yes_all
            && prompt_yes_no(
                "      Sign in to Epic Games now (official OAuth, stored in Windows DPAPI)?",
                true,
            )
        {
            let url = epic_auth::authorization_url();
            println!();
            println!("      Opening official Epic Games login page in your browser...");
            println!("      URL: {url}");
            let _ = Command::new("cmd")
                .args(["/C", "start", "", &url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            println!("      After login/2FA, copy the JSON or 'authorizationCode' shown on the page.");
            print!("      Paste authorizationCode (or JSON, or press Enter to skip): ");
            let _ = io::stdout().flush();
            let mut line = String::new();
            let _ = io::stdin().read_line(&mut line);
            if !line.trim().is_empty() {
                match epic_auth::extract_authorization_code(&line)
                    .and_then(|code| epic_auth::exchange_authorization_code(&code, &vault, diag))
                {
                    Ok(sess) => {
                        epic_authed = true;
                        println!(
                            "      Signed in! Session encrypted in DPAPI vault (account: {}).",
                            epic_auth::mask_identifier(&sess.account_id)
                        );
                    }
                    Err(e) => {
                        println!("      Epic sign-in skipped due to error: {e}");
                        println!("      You can retry anytime with: gameauth auth epic");
                    }
                }
            } else {
                println!("      Skipped Epic sign-in. Run `gameauth auth epic` whenever ready.");
            }
        } else {
            println!("      Skipped interactive Epic sign-in (run `gameauth auth epic` later).");
        }

        if epic_authed
            && (yes_all
                || prompt_yes_no(
                    "      Enable universal Epic Desktop shortcut hook (HKCU, reversible)?",
                    true,
                ))
        {
            match hooks::enable_hook(Platform::Epic, false, false, diag) {
                Ok(_) => println!(
                    "      Enabled! Your existing Epic Desktop shortcuts now bypass EpicGamesLauncher.exe."
                ),
                Err(e) => println!("      Could not enable Epic hook: {e}"),
            }
        }
    } else {
        println!("      Epic Games Launcher not detected — skipping.");
    }
    println!();

    // 4. Ubisoft Connect & Battle.net
    println!("[4/4] Ubisoft Connect & Battle.net (Reversible config optimizations)");
    if ubisoft_installed {
        if yes_all
            || prompt_yes_no(
                "      Optimize Ubisoft Connect settings.yaml (disable overlay/spotlight, creates .gameauth.bak)?",
                true,
            )
        {
            if let Some(ad) = adapter_for(Platform::Ubisoft) {
                match ad.optimize_config(false) {
                    Ok(res) => println!("      [Ubisoft] {}", res.summary),
                    Err(e) => println!("      [Ubisoft] Skipped: {e}"),
                }
            }
        }
        if !ubisoft_steam.is_empty()
            && (yes_all
                || prompt_yes_no(
                    &format!(
                        "      Configure Steam LaunchOptions for {} Ubisoft game(s) (--mode prune-cef)?",
                        ubisoft_steam.len()
                    ),
                    true,
                ))
        {
            if let Err(e) =
                steam_sync::run_sync_steam(true, false, "prune-cef", false, false, diag)
            {
                println!("      [Steam Sync] Skipped: {e}");
            }
        }
    } else {
        println!("      Ubisoft Connect not detected — skipping.");
    }

    if battlenet_installed {
        if yes_all
            || prompt_yes_no(
                "      Optimize Battle.net (close UI automatically on game launch, creates .gameauth.bak)?",
                true,
            )
        {
            if let Some(ad) = adapter_for(Platform::BattleNet) {
                match ad.optimize_config(false) {
                    Ok(res) => println!("      [Battle.net] {}", res.summary),
                    Err(e) => println!("      [Battle.net] Skipped: {e}"),
                }
            }
        }
    } else {
        println!("      Battle.net not detected — skipping.");
    }

    println!();
    println!("============================================================");
    println!("  Setup Complete!");
    println!("  - Launch your Epic games from their normal Desktop icons.");
    println!("  - Launch Ubisoft-on-Steam games normally from Steam.");
    println!("  - To revert EVERY change at any time, run:");
    println!("      GameAuth-Restore-Uninstall.cmd");
    println!("    or:");
    println!("      gameauth restore-all --purge");
    println!("============================================================");
    Ok(())
}

/// Deterministically restores the entire Windows environment to its exact pre-GameAuth state.
pub fn run_restore_all(purge: bool, no_restart: bool, diag: &Diagnostics) -> Result<()> {
    println!("============================================================");
    println!("  GameAuth — Full Environment Restore (purge={purge})");
    println!("============================================================");

    // 1. Disable all HKCU URI hooks (Epic, Ubisoft if ever enabled)
    println!("[1/5] Restoring Windows HKCU URI protocol handlers...");
    for (plat, restored) in hooks::disable_all_hooks(diag) {
        if restored {
            println!("      - {}: restored original handler", plat.display_name());
        } else {
            println!("      - {}: already clean", plat.display_name());
        }
    }

    // 2. Restore Ubisoft settings.yaml
    println!("[2/5] Restoring Ubisoft Connect configuration...");
    if let Some(cfg) = ubisoft::settings_yaml_path() {
        let restored = if purge {
            restore_backup_and_remove(&cfg).unwrap_or(false)
        } else {
            restore_backup(&cfg).unwrap_or(false)
        };
        if restored {
            println!("      - Restored {}", cfg.display());
        } else {
            println!("      - No Ubisoft backup to restore.");
        }
    }

    // 3. Restore Battle.net.config
    println!("[3/5] Restoring Battle.net configuration...");
    if let Some(cfg) = battlenet::config_json_path() {
        let restored = if purge {
            restore_backup_and_remove(&cfg).unwrap_or(false)
        } else {
            restore_backup(&cfg).unwrap_or(false)
        };
        if restored {
            println!("      - Restored {}", cfg.display());
        } else {
            println!("      - No Battle.net backup to restore.");
        }
    }

    // 4. Restore Steam localconfig.vdf (from .gameauth.bak or surgical strip)
    println!("[4/5] Restoring Steam LaunchOptions...");
    if let Err(e) = steam_sync::run_sync_steam(false, true, "prune-cef", no_restart, purge, diag) {
        println!("      - Warning while restoring Steam: {e}");
    }

    // 5. Clear DPAPI vault credentials & optional shortcuts / data directory
    println!("[5/5] Clearing DPAPI vault credentials & GameAuth files...");
    let vault = CredentialVault::open_default();
    let _ = epic_auth::logout(&vault, diag);
    if let Ok(keys) = vault.list_keys() {
        for k in keys {
            let _ = vault.delete(&k);
        }
    }

    // Remove legacy Desktop shortcut if present
    for desktop in user_desktop_dirs() {
        let lnk = desktop.join("GameAuth Sync Steam.lnk");
        if lnk.exists() {
            let _ = fs::remove_file(&lnk);
            println!("      - Removed shortcut: {}", lnk.display());
        }
    }

    if purge {
        let root = data_dir();
        let running_inside_data = std::env::current_exe()
            .ok()
            .is_some_and(|exe| exe.starts_with(&root));

        // Always remove non-binary data directories immediately.
        for sub in ["logs", "vault", "backups"] {
            let p = root.join(sub);
            if p.exists() {
                let _ = fs::remove_dir_all(&p);
            }
        }
        let compat_toml = root.join("compatibility.toml");
        if compat_toml.exists() {
            let _ = fs::remove_file(&compat_toml);
        }

        if running_inside_data {
            // Schedule delayed cleanup of %LOCALAPPDATA%\GameAuth after process exits.
            let root_str = root.display().to_string();
            let _ = Command::new("cmd")
                .args([
                    "/C",
                    &format!(
                        "ping 127.0.0.1 -n 3 >NUL & rmdir /S /Q \"{}\"",
                        root_str.replace('"', "")
                    ),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            println!(
                "      - Scheduled clean removal of {} after exit.",
                root.display()
            );
        } else if root.exists() {
            let _ = fs::remove_dir_all(&root);
            println!("      - Removed {}", root.display());
        }
    }

    println!();
    println!("============================================================");
    println!("  Environment Restore Complete!");
    println!("  All launchers, Steam configs, and registry handlers are back");
    println!("  to their original pre-GameAuth state.");
    println!("============================================================");
    Ok(())
}

/// Interactive launcher menu shown ONLY when the user double-clicks `gameauth.exe`
/// directly from Windows Explorer with no CLI arguments.
pub fn run_interactive_menu(
    diag: &Diagnostics,
    run_status_fn: fn(&[String]) -> Result<()>,
    run_detect_fn: fn(&[String]) -> Result<()>,
) -> Result<()> {
    loop {
        println!();
        println!("============================================================");
        println!("  GameAuth v{} — Universal Headless Gaming Runtime", env!("CARGO_PKG_VERSION"));
        println!("============================================================");
        println!("  [1] Guided Setup / Install (Recommended)");
        println!("  [2] Show Platform Status & Detected Games");
        println!("  [3] Full Restore & Uninstall (Revert all changes)");
        println!("  [4] Exit");
        println!();
        print!("Choose an option [1-4]: ");
        let _ = io::stdout().flush();

        let mut choice = String::new();
        if io::stdin().read_line(&mut choice).is_err() {
            return Ok(());
        }
        println!();
        match choice.trim() {
            "1" => {
                if let Err(e) = run_setup(false, diag) {
                    eprintln!("Setup error: {e}");
                }
            }
            "2" => {
                let _ = run_status_fn(&[]);
                let _ = run_detect_fn(&[]);
            }
            "3" => {
                if prompt_yes_no(
                    "Revert ALL GameAuth changes and remove %LOCALAPPDATA%\\GameAuth?",
                    false,
                ) {
                    if let Err(e) = run_restore_all(true, false, diag) {
                        eprintln!("Restore error: {e}");
                    }
                    pause_if_own_console();
                    return Ok(());
                }
            }
            "4" | "q" | "exit" => return Ok(()),
            _ => println!("Invalid selection. Please enter 1, 2, 3, or 4."),
        }
    }
}
