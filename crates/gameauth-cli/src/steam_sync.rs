use crate::hooks::stable_wrapper_exe_path;
use gameauth_core::backup::{
    ensure_backup, restore_backup, restore_backup_and_remove, write_text_safe,
};
use gameauth_core::diag::Diagnostics;
use gameauth_core::process::find_by_names;
use gameauth_core::{GameAuthError, Platform, Result};
use gameauth_ipc::steam::{
    find_localconfig_vdfs, find_steam_root, patch_localconfig_launch_options, scan_steam_games,
    strip_gameauth_launch_options,
};
use std::fs;
use std::process::{Command, Stdio};

const ACTIVE_GAME_EXES: &[&str] = &[
    "RainbowSix.exe",
    "RainbowSix_BE.exe",
    "RocketLeague.exe",
    "FortniteClient-Win64-Shipping.exe",
    "Diablo IV.exe",
    "cod.exe",
];

pub fn run_sync_steam(
    apply: bool,
    restore: bool,
    mode: &str,
    no_restart: bool,
    purge_backups: bool,
    diag: &Diagnostics,
) -> Result<()> {
    let games = scan_steam_games();
    let ubisoft_steam: Vec<(String, String)> = games
        .into_iter()
        .filter(|g| {
            g.primary_platform == Platform::Steam && g.secondary_platform == Some(Platform::Ubisoft)
        })
        .filter_map(|g| g.steam_appid.map(|id| (id, g.name)))
        .collect();

    let vdfs = find_localconfig_vdfs();
    if vdfs.is_empty() {
        if restore {
            println!("[GameAuth] Steam localconfig.vdf not found; nothing to restore.");
            return Ok(());
        }
        return Err(GameAuthError::NotFound("Steam localconfig.vdf".to_string()));
    }

    let wrapper = stable_wrapper_exe_path()?;
    let app_options: Vec<(String, String)> = ubisoft_steam
        .iter()
        .map(|(appid, _)| {
            let cmd = format!(
                "\"{}\" launch {appid} --mode {mode} -- %command%",
                wrapper.display()
            );
            (appid.clone(), cmd)
        })
        .collect();

    if !apply && !restore {
        println!(
            "Dry check: found {} Ubisoft-on-Steam game(s) across {} localconfig.vdf file(s):",
            ubisoft_steam.len(),
            vdfs.len()
        );
        for (id, name) in &ubisoft_steam {
            println!("  - {name} (AppID {id})");
        }
        for p in &vdfs {
            if let Ok(raw) = fs::read_to_string(p) {
                let (_, ch) = patch_localconfig_launch_options(&raw, &app_options);
                println!("  File: {} (pending changes: {ch})", p.display());
            }
        }
        println!("Pass --apply (1-click: gracefully restarts Steam if running) or --restore.");
        return Ok(());
    }

    if apply && ubisoft_steam.is_empty() {
        println!("[GameAuth] No Ubisoft-on-Steam games detected; Steam config untouched.");
        return Ok(());
    }

    // Check if there is actually anything to change before shutting down Steam.
    if apply {
        let mut any_pending = false;
        for vdf_path in &vdfs {
            if let Ok(raw) = fs::read_to_string(vdf_path) {
                let (_, changes) = patch_localconfig_launch_options(&raw, &app_options);
                if changes > 0 {
                    any_pending = true;
                    break;
                }
            }
        }
        if !any_pending {
            println!("[GameAuth] Steam LaunchOptions already up to date (0 changes needed).");
            return Ok(());
        }
    }

    if restore {
        let mut any_to_restore = false;
        for vdf_path in &vdfs {
            let has_bak = gameauth_core::backup::backup_path_for(vdf_path).exists();
            let has_ga = fs::read_to_string(vdf_path)
                .ok()
                .map(|raw| strip_gameauth_launch_options(&raw).1 > 0)
                .unwrap_or(false);
            if has_bak || has_ga {
                any_to_restore = true;
                break;
            }
        }
        if !any_to_restore {
            println!("[GameAuth] Steam localconfig.vdf has no GameAuth changes or backups to restore.");
            return Ok(());
        }
    }

    // Never disrupt an active game session.
    let active_games = find_by_names(ACTIVE_GAME_EXES)?;
    if !active_games.is_empty() {
        return Err(GameAuthError::Config(format!(
            "active game running ({}); close it before syncing Steam localconfig.vdf",
            active_games[0].name
        )));
    }

    let steam_root = find_steam_root();
    let steam_exe = steam_root
        .as_ref()
        .map(|r| r.join("steam.exe"))
        .filter(|p| p.exists());
    let steam_was_running = !find_by_names(&["steam.exe"])?.is_empty();

    if steam_was_running {
        if let Some(ref exe) = steam_exe {
            println!("[GameAuth] Gracefully shutting down Steam via -shutdown...");
            diag.info("sync_steam", "shutting down Steam gracefully via -shutdown", None);
            let _ = Command::new(exe)
                .arg("-shutdown")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
            while std::time::Instant::now() < deadline {
                if find_by_names(&["steam.exe"])
                    .map(|v| v.is_empty())
                    .unwrap_or(false)
                {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            if !find_by_names(&["steam.exe"])?.is_empty() {
                return Err(GameAuthError::Config(
                    "Steam did not exit within 25s; aborting safely without modifying localconfig.vdf"
                        .to_string(),
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(800));
        } else {
            return Err(GameAuthError::Config(
                "Steam is running but steam.exe path could not be resolved".to_string(),
            ));
        }
    }

    let mut total_changes = 0usize;
    let mut touched_files = 0usize;

    if restore {
        for vdf_path in &vdfs {
            let restored_from_bak = if purge_backups {
                restore_backup_and_remove(vdf_path)?
            } else {
                restore_backup(vdf_path)?
            };
            if restored_from_bak {
                touched_files += 1;
                println!("  Restored from backup: {}", vdf_path.display());
            } else if let Ok(raw) = fs::read_to_string(vdf_path) {
                // Fallback surgical strip if `.gameauth.bak` was manually removed.
                let (stripped, changes) = strip_gameauth_launch_options(&raw);
                if changes > 0 {
                    write_text_safe(vdf_path, &stripped)?;
                    touched_files += 1;
                    total_changes += changes;
                    println!(
                        "  Cleaned GameAuth LaunchOptions ({changes} entry/entries): {}",
                        vdf_path.display()
                    );
                }
            }
        }
        diag.info(
            "sync_steam",
            "restored Steam localconfig.vdf",
            Some(serde_json::json!({
                "restored_files": touched_files,
                "purge_backups": purge_backups
            })),
        );
    } else {
        for vdf_path in &vdfs {
            let Ok(raw) = fs::read_to_string(vdf_path) else {
                continue;
            };
            let (updated, changes) = patch_localconfig_launch_options(&raw, &app_options);
            if changes > 0 {
                let bak = ensure_backup(vdf_path)?;
                write_text_safe(vdf_path, &updated)?;
                total_changes += changes;
                touched_files += 1;
                println!(
                    "  Patched: {} ({changes} change(s), backup: {})",
                    vdf_path.display(),
                    bak.display()
                );
            }
        }
        diag.info(
            "sync_steam",
            "synced Ubisoft LaunchOptions into Steam localconfig.vdf",
            Some(serde_json::json!({
                "games": ubisoft_steam.len(),
                "mode": mode,
                "touched_files": touched_files,
                "changes": total_changes
            })),
        );
    }

    if steam_was_running && !no_restart {
        if let Some(ref exe) = steam_exe {
            println!("[GameAuth] Restarting Steam...");
            let _ = Command::new(exe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            diag.info("sync_steam", "restarted Steam after localconfig.vdf sync", None);
        }
    }

    println!(
        "[GameAuth] sync-steam complete (files={touched_files}, changes={total_changes})."
    );
    Ok(())
}
