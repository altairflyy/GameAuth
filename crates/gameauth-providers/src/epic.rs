use crate::epic_auth::{self, VAULT_SESSION_KEY};
use crate::{DirectLaunchSpec, ProviderAdapter, ProviderHealth, SessionContext};
use gameauth_core::diag::Diagnostics;
use gameauth_core::process::find_by_names;
use gameauth_core::vault::CredentialVault;
use gameauth_core::{DetectedGame, GameAuthError, InstallInfo, LaunchMode, Platform, Result};
use gameauth_ipc::registry::{
    fixed_drive_roots, parse_exe_from_command, read_uri_protocol, user_desktop_dirs,
};
use gameauth_ipc::service::query_service;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct EpicAdapter;

fn program_data_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

pub fn find_epic_launcher_exe() -> Option<(PathBuf, &'static str)> {
    // 1. New Rust + Tauri + WebView2 Epic Games Launcher (v0.139.0+, Dec 2026)
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let modern = PathBuf::from(local)
            .join("Epic Games")
            .join("Launcher")
            .join("EpicGamesLauncher.exe");
        if modern.exists() {
            return Some((modern, "Rust + Tauri + WebView2 (CEF only in EOS Overlay)"));
        }
    }
    // 2. Active com.epicgames.launcher:// URI handler (when not pointing at GameAuth)
    if let Some(cmd) = read_uri_protocol("com.epicgames.launcher") {
        if !cmd.to_ascii_lowercase().contains("gameauth") {
            if let Some(exe) = parse_exe_from_command(&cmd) {
                let p = PathBuf::from(exe);
                if p.exists() {
                    let stack = if p.to_string_lossy().to_ascii_lowercase().contains("portal") {
                        "Legacy Unreal/Slate + CEF"
                    } else {
                        "Rust + Tauri + WebView2 (CEF only in EOS Overlay)"
                    };
                    return Some((p, stack));
                }
            }
        }
    }
    // 3. Legacy Unreal/CEF launcher paths
    for legacy_str in [
        r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe",
        r"C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe",
    ] {
        let legacy = PathBuf::from(legacy_str);
        if legacy.exists() {
            return Some((legacy, "Legacy Unreal/Slate + CEF"));
        }
    }
    None
}

impl ProviderAdapter for EpicAdapter {
    fn platform(&self) -> Platform {
        Platform::Epic
    }

    fn detect_install(&self) -> InstallInfo {
        let found = find_epic_launcher_exe();
        let uri_cmd = read_uri_protocol("com.epicgames.launcher");
        let (installed, root_dir, main_exe, tech_stack) = match found {
            Some((exe, stack)) => {
                let root = exe.parent().map(PathBuf::from);
                (true, root, Some(exe), stack.to_string())
            }
            None => (false, None, None, "Not installed".to_string()),
        };

        let mut notes = Vec::new();
        if installed {
            notes.push(
                "Strategy B supports direct exchange-code launch (-AUTH_TYPE=exchangecode) when configured in DPAPI vault."
                    .to_string(),
            );
            notes.push(
                "Fortnite and Rocket League both ship EasyAntiCheat binaries; GameAuth keeps EAC intact and falls back automatically if direct launch fails."
                    .to_string(),
            );
        }

        InstallInfo {
            platform: Platform::Epic,
            installed,
            version: None,
            root_dir,
            main_exe,
            backend_exe: None,
            tech_stack,
            uri_registered: uri_cmd.is_some(),
            uri_command: uri_cmd,
            notes,
        }
    }

    fn detect_games(&self) -> Vec<DetectedGame> {
        let mut games: Vec<DetectedGame> = Vec::new();
        let mut seen_dirs: Vec<PathBuf> = Vec::new();
        let shortcut_ids = scan_desktop_epic_shortcuts();

        // 1. Legacy manifests (%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests\*.item)
        let manifests_dir = program_data_dir()
            .join("Epic")
            .join("EpicGamesLauncher")
            .join("Data")
            .join("Manifests");
        if let Ok(entries) = fs::read_dir(&manifests_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("item") {
                    continue;
                }
                let Ok(raw) = fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
                    continue;
                };
                let app_name = json
                    .get("AppName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let display = json
                    .get("DisplayName")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&app_name)
                    .to_string();
                let install_loc = json
                    .get("InstallLocation")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .unwrap_or_default();
                if app_name.is_empty() || !install_loc.exists() {
                    continue;
                }
                let anti_cheats = detect_epic_anticheats(&install_loc, &display);
                let priority = is_priority_epic(&display);
                seen_dirs.push(normalize_dir(&install_loc));
                games.push(DetectedGame {
                    id: format!("epic:{app_name}"),
                    name: display,
                    primary_platform: Platform::Epic,
                    secondary_platform: None,
                    steam_appid: None,
                    provider_app_id: Some(app_name),
                    install_dir: install_loc,
                    anti_cheats,
                    is_priority: priority,
                });
            }
        }

        // 2. LauncherInstalled.dat (%ProgramData%\Epic\UnrealEngineLauncher\LauncherInstalled.dat)
        let installed_dat = program_data_dir()
            .join("Epic")
            .join("UnrealEngineLauncher")
            .join("LauncherInstalled.dat");
        if let Ok(raw) = fs::read_to_string(&installed_dat) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(list) = json.get("InstallationList").and_then(|v| v.as_array()) {
                    for item in list {
                        let Some(loc_str) = item.get("InstallLocation").and_then(|v| v.as_str())
                        else {
                            continue;
                        };
                        let dir = PathBuf::from(loc_str);
                        if !dir.is_dir() || seen_dirs.contains(&normalize_dir(&dir)) {
                            continue;
                        }
                        let app_name = item
                            .get("AppName")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if app_name.is_empty() {
                            continue;
                        }
                        let ns = item
                            .get("NamespaceId")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let item_id = item.get("ItemId").and_then(|v| v.as_str()).unwrap_or("");
                        let full_id = if !ns.is_empty() && !item_id.is_empty() {
                            format!("{ns}:{item_id}:{app_name}")
                        } else {
                            app_name.to_string()
                        };
                        let folder_name = dir
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(app_name);
                        let (display, _) = classify_epic_folder(folder_name, &dir);
                        let anti_cheats = detect_epic_anticheats(&dir, &display);
                        let priority = is_priority_epic(&display);
                        seen_dirs.push(normalize_dir(&dir));
                        games.push(DetectedGame {
                            id: format!("epic:{app_name}"),
                            name: display,
                            primary_platform: Platform::Epic,
                            secondary_platform: None,
                            steam_appid: None,
                            provider_app_id: Some(full_id),
                            install_dir: dir,
                            anti_cheats,
                            is_priority: priority,
                        });
                    }
                }
            }
        }

        // 3. Direct Desktop shortcut targets (supports custom Epic install folders anywhere on disk)
        for (norm_dir, (actual_dir, app_id)) in &shortcut_ids {
            if seen_dirs.contains(norm_dir) || !actual_dir.is_dir() {
                continue;
            }
            let folder_name = actual_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            let (display, _) = classify_epic_folder(&folder_name, actual_dir);
            let short_id = app_id
                .rsplit(':')
                .next()
                .unwrap_or(&folder_name)
                .to_string();
            let anti_cheats = detect_epic_anticheats(actual_dir, &display);
            let priority = is_priority_epic(&display);
            seen_dirs.push(norm_dir.clone());
            games.push(DetectedGame {
                id: format!("epic:{short_id}"),
                name: display,
                primary_platform: Platform::Epic,
                secondary_platform: None,
                steam_appid: None,
                provider_app_id: Some(app_id.clone()),
                install_dir: actual_dir.clone(),
                anti_cheats,
                is_priority: priority,
            });
        }

        // 4. Modern Epic v0.139+ installs (.egstore across all fixed local drives)
        let mut roots = vec![
            PathBuf::from(r"C:\Program Files\Epic Games"),
            PathBuf::from(r"C:\Program Files (x86)\Epic Games"),
        ];
        for drive in fixed_drive_roots() {
            roots.push(drive.join("Epic Games"));
            roots.push(drive.join("Games").join("Epic Games"));
        }
        for root in roots {
            let Ok(entries) = fs::read_dir(&root) else {
                continue;
            };
            for entry in entries.flatten() {
                let dir = entry.path();
                if !dir.is_dir() {
                    continue;
                }
                if seen_dirs.contains(&normalize_dir(&dir)) {
                    continue;
                }
                if !dir.join(".egstore").is_dir() {
                    continue;
                }
                let folder_name = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let (display, default_app_id) = classify_epic_folder(&folder_name, &dir);
                let app_id = shortcut_ids
                    .get(&normalize_dir(&dir))
                    .map(|(_, id)| id.clone())
                    .unwrap_or(default_app_id);
                let short_id = app_id
                    .rsplit(':')
                    .next()
                    .unwrap_or(&folder_name)
                    .to_string();
                let anti_cheats = detect_epic_anticheats(&dir, &display);
                let priority = is_priority_epic(&display);
                seen_dirs.push(normalize_dir(&dir));
                games.push(DetectedGame {
                    id: format!("epic:{short_id}"),
                    name: display,
                    primary_platform: Platform::Epic,
                    secondary_platform: None,
                    steam_appid: None,
                    provider_app_id: Some(app_id),
                    install_dir: dir,
                    anti_cheats,
                    is_priority: priority,
                });
            }
        }

        games.sort_by(|a, b| a.name.cmp(&b.name));
        games
    }

    fn health(&self) -> ProviderHealth {
        let launcher_running = find_by_names(&["EpicGamesLauncher.exe"])
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let overlay_count = find_by_names(&["EOSOverlayRenderer-Win64-Shipping.exe"])
            .map(|v| v.len())
            .unwrap_or(0);
        let vault_configured = CredentialVault::open_default()
            .exists(VAULT_SESSION_KEY)
            .unwrap_or(false);
        let services = vec![query_service("EasyAntiCheat_EOS")];

        let mut notes = Vec::new();
        if !vault_configured {
            notes.push(
                "No Epic OAuth session stored in DPAPI vault (Strategy C/D fallback active)."
                    .to_string(),
            );
        }
        if overlay_count > 0 {
            notes.push(format!(
                "{overlay_count} EOS CEF overlay process(es) running"
            ));
        }

        ProviderHealth {
            platform: Platform::Epic,
            backend_running: launcher_running,
            frontend_ui_count: overlay_count,
            ipc_pipes: Vec::new(),
            services,
            vault_configured,
            notes,
        }
    }

    fn process_filter(&self, name: &str) -> bool {
        let l = name.to_ascii_lowercase();
        l == "epicgameslauncher.exe"
            || l == "epicwebhelper.exe"
            || l == "eosoverlayrenderer-win64-shipping.exe"
            || l == "fortnitebootstrapper.exe"
            || l == "fortnitelauncher.exe"
            || l == "fortniteclient-win64-shipping.exe"
            || l == "fortniteclient-win64-shipping_eac_eos.exe"
            || l == "rocketleague.exe"
            || l == "rocketleague_eac.exe"
            || l.contains("easyanticheat")
    }

    fn prepare_launch(
        &self,
        game: &DetectedGame,
        mode: LaunchMode,
        diag: &Diagnostics,
        dry_run: bool,
    ) -> Result<SessionContext> {
        let mut ctx = SessionContext::empty();
        if mode == LaunchMode::Fallback {
            return Ok(ctx);
        }

        let app_id = game.provider_app_id.as_deref().unwrap_or(&game.name);
        let encoded_app_id = app_id.replace(':', "%3A");
        let uri = format!("com.epicgames.launcher://apps/{encoded_app_id}?action=launch&silent=true");

        let vault = CredentialVault::open_default();
        if vault.exists(VAULT_SESSION_KEY).unwrap_or(false) {
            let app_name = app_id.rsplit(':').next().unwrap_or(app_id);
            if let Some((exe, working_dir, eac_settings)) = resolve_epic_direct_target(game) {
                let sandbox_id = eac_settings
                    .as_ref()
                    .and_then(|s| s.sandbox_id.clone())
                    .or_else(|| parse_namespace_from_app_id(app_id));
                let deployment_id = eac_settings.as_ref().and_then(|s| s.deployment_id.clone());
                let fallback_exe = find_epic_launcher_exe().map(|(p, _)| p);

                if dry_run {
                    let args = build_direct_launch_args_full(
                        app_name,
                        "<exchange-code>",
                        sandbox_id.as_deref(),
                        deployment_id.as_deref(),
                        None,
                        None,
                    );
                    ctx.notes.push(format!(
                        "[dry-run] Strategy B direct launch ready (EAC intact): {}",
                        exe.display()
                    ));
                    ctx.direct_launch = Some(DirectLaunchSpec {
                        exe,
                        args,
                        working_dir: Some(working_dir),
                        fallback_exe,
                        fallback_args: vec![uri],
                    });
                    return Ok(ctx);
                }

                // Real run: refresh OAuth session if needed & mint single-use exchange code in memory.
                match epic_auth::ensure_valid_session(&vault, diag).and_then(|sess| {
                    let ex = epic_auth::request_exchange_code(&sess)?;
                    Ok((sess, ex))
                }) {
                    Ok((sess, exchange_code)) => {
                        let args = build_direct_launch_args_full(
                            app_name,
                            &exchange_code,
                            sandbox_id.as_deref(),
                            deployment_id.as_deref(),
                            Some(&sess.account_id),
                            sess.display_name.as_deref(),
                        );
                        diag.info(
                            "epic",
                            "prepared Strategy B direct launch with EAC intact",
                            Some(serde_json::json!({
                                "game_id": game.id,
                                "exe": exe.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                                "has_sandbox": sandbox_id.is_some(),
                                "has_deployment": deployment_id.is_some(),
                            })),
                        );
                        ctx.notes.push(format!(
                            "Strategy B direct launch prepared (exchange code never logged): {}",
                            exe.display()
                        ));
                        ctx.direct_launch = Some(DirectLaunchSpec {
                            exe,
                            args,
                            working_dir: Some(working_dir),
                            fallback_exe,
                            fallback_args: vec![uri],
                        });
                        return Ok(ctx);
                    }
                    Err(e) => {
                        diag.warn(
                            "epic",
                            &format!("Strategy B auth/exchange failed, falling back to official launcher URI: {e}"),
                            Some(serde_json::json!({ "game_id": game.id })),
                        );
                        ctx.notes.push(format!(
                            "Strategy B auth failed ({e}); auto-falling back to EpicGamesLauncher URI."
                        ));
                    }
                }
            } else {
                diag.warn(
                    "epic",
                    "direct launch executable not found; falling back to official launcher URI",
                    Some(serde_json::json!({ "game_id": game.id })),
                );
                ctx.notes.push(
                    "Direct launch executable not found; falling back to EpicGamesLauncher URI."
                        .to_string(),
                );
            }
        }

        let Some((exe, _)) = find_epic_launcher_exe() else {
            return Err(GameAuthError::NotFound("EpicGamesLauncher.exe".to_string()));
        };
        if dry_run {
            ctx.notes
                .push(format!("[dry-run] Would invoke: {} {uri}", exe.display()));
            return Ok(ctx);
        }
        diag.info(
            "epic",
            "falling back to official silent URI launch",
            Some(serde_json::json!({ "game_id": game.id })),
        );
        let child = Command::new(exe)
            .arg(&uri)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        ctx.spawned_pids
            .push((child.id(), "EpicGamesLauncher.exe".to_string()));
        Ok(ctx)
    }
}

fn normalize_dir(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().to_ascii_lowercase().trim_end_matches('\\'))
}

fn is_priority_epic(display_name: &str) -> bool {
    let lower = display_name.to_ascii_lowercase();
    lower.contains("fortnite") || lower.contains("rocket league")
}

fn classify_epic_folder(folder_name: &str, dir: &Path) -> (String, String) {
    let lower = folder_name.to_ascii_lowercase();
    if lower == "fortnite" || dir.join("FortniteGame").is_dir() {
        ("Fortnite".to_string(), "Fortnite".to_string())
    } else if lower == "rocketleague" || dir.join("TAGame").is_dir() {
        ("Rocket League".to_string(), "Sugar".to_string())
    } else {
        (folder_name.to_string(), folder_name.to_string())
    }
}

fn detect_epic_anticheats(dir: &Path, display: &str) -> Vec<String> {
    let mut ac = Vec::new();
    let lower = display.to_ascii_lowercase();
    let fn_eac = dir
        .join("FortniteGame")
        .join("Binaries")
        .join("Win64")
        .join("EasyAntiCheat");
    let fn_eac_exe = dir
        .join("FortniteGame")
        .join("Binaries")
        .join("Win64")
        .join("FortniteClient-Win64-Shipping_EAC_EOS.exe");
    let rl_eac = dir.join("Binaries").join("Win64").join("EasyAntiCheat");
    let rl_eac_exe = dir.join("Binaries").join("Win64").join("RocketLeague_EAC.exe");

    if fn_eac.exists()
        || fn_eac_exe.exists()
        || rl_eac.exists()
        || rl_eac_exe.exists()
        || dir.join("EasyAntiCheat").exists()
        || lower.contains("fortnite")
    {
        ac.push("EasyAntiCheat_EOS".to_string());
    }
    ac
}

/// Parses Desktop `*.url` shortcuts across user/OneDrive/public Desktops created by
/// Epic Games Launcher to extract `(actual_install_dir, namespace:catalogItemId:appName)`.
fn scan_desktop_epic_shortcuts() -> HashMap<PathBuf, (PathBuf, String)> {
    let mut map = HashMap::new();
    for desktop in user_desktop_dirs() {
        let Ok(entries) = fs::read_dir(desktop) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("url") {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            if let Some((install_dir, app_id)) = parse_epic_url_shortcut(&raw) {
                map.insert(normalize_dir(&install_dir), (install_dir, app_id));
            }
        }
    }
    map
}

pub fn parse_epic_url_shortcut(content: &str) -> Option<(PathBuf, String)> {
    let mut url = None;
    let mut icon = None;
    for line in content.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("URL=") {
            url = Some(rest.trim());
        } else if let Some(rest) = t.strip_prefix("IconFile=") {
            icon = Some(rest.trim());
        }
    }
    let url = url?;
    let apps_part = url.strip_prefix("com.epicgames.launcher://apps/")?;
    let raw_id = apps_part.split('?').next()?;
    let decoded_id = raw_id.replace("%3A", ":").replace("%3a", ":");
    let icon_path = PathBuf::from(icon?);
    // Walk up from IconFile to find the game install directory containing `.egstore`
    let mut cur = icon_path.parent()?;
    loop {
        if cur.join(".egstore").is_dir() {
            return Some((cur.to_path_buf(), decoded_id));
        }
        cur = cur.parent()?;
    }
}

#[derive(Debug, Clone, Default)]
pub struct EacSettings {
    pub executable: Option<String>,
    pub product_id: Option<String>,
    pub sandbox_id: Option<String>,
    pub deployment_id: Option<String>,
}

pub fn parse_eac_settings(raw: &str) -> Option<EacSettings> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let get = |k: &str| v.get(k).and_then(|x| x.as_str()).map(|s| s.to_string());
    Some(EacSettings {
        executable: get("executable"),
        product_id: get("productid"),
        sandbox_id: get("sandboxid"),
        deployment_id: get("deploymentid"),
    })
}

fn parse_namespace_from_app_id(app_id: &str) -> Option<String> {
    let mut parts = app_id.split(':');
    let ns = parts.next()?;
    if parts.next().is_some() && !ns.is_empty() {
        Some(ns.to_string())
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicLaunchUri {
    pub app_id: String,
    pub short_name: String,
    pub is_launch: bool,
}

/// Parses `com.epicgames.launcher://apps/<id>?action=launch&silent=true`.
/// Returns `None` for non-app URIs (e.g., `store/...`).
pub fn parse_epic_launch_uri(uri: &str) -> Option<EpicLaunchUri> {
    let rest = uri
        .strip_prefix("com.epicgames.launcher://apps/")
        .or_else(|| {
            let lower = uri.to_ascii_lowercase();
            if lower.starts_with("com.epicgames.launcher://apps/") {
                Some(&uri["com.epicgames.launcher://apps/".len()..])
            } else {
                None
            }
        })?;
    let (raw_id, query) = match rest.split_once('?') {
        Some((a, q)) => (a, q),
        None => (rest, ""),
    };
    let raw_id = raw_id.trim_end_matches('/');
    if raw_id.is_empty() {
        return None;
    }
    let decoded = raw_id.replace("%3A", ":").replace("%3a", ":");
    let short = decoded.rsplit(':').next().unwrap_or(&decoded).to_string();

    let mut is_launch = true;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k.eq_ignore_ascii_case("action") {
                is_launch = v.eq_ignore_ascii_case("launch");
            }
        }
    }

    Some(EpicLaunchUri {
        app_id: decoded,
        short_name: short,
        is_launch,
    })
}

/// Resolves the genuine EAC-preserving bootstrapper/executable and working directory
/// for ANY installed Epic game (known titles + generic bounded scan for future installs).
pub fn resolve_epic_direct_target(
    game: &DetectedGame,
) -> Option<(PathBuf, PathBuf, Option<EacSettings>)> {
    let dir = &game.install_dir;

    // 1. Fast path for Fortnite
    let fn_bin = dir.join("FortniteGame").join("Binaries").join("Win64");
    if fn_bin.is_dir() {
        let eac = fs::read_to_string(fn_bin.join("EasyAntiCheat").join("Settings.json"))
            .ok()
            .and_then(|s| parse_eac_settings(&s));
        for candidate in [
            "FortniteBootstrapper.exe",
            "FortniteLauncher.exe",
            "FortniteClient-Win64-Shipping_EAC_EOS.exe",
        ] {
            let exe = fn_bin.join(candidate);
            if exe.exists() {
                return Some((exe, fn_bin, eac));
            }
        }
    }

    // 2. Fast path for Rocket League
    let rl_bin = dir.join("Binaries").join("Win64");
    if rl_bin.is_dir() {
        let eac = fs::read_to_string(rl_bin.join("EasyAntiCheat").join("Settings.json"))
            .ok()
            .and_then(|s| parse_eac_settings(&s));
        for candidate in ["RocketLeague_EAC.exe", "RocketLeague.exe"] {
            let exe = rl_bin.join(candidate);
            if exe.exists() {
                return Some((exe, rl_bin, eac));
            }
        }
    }

    // 3. Generic discovery for ANY future Epic game shipping EasyAntiCheat/Settings.json
    let mut visited = 0usize;
    if let Some((exe, work_dir, eac)) = scan_generic_eac_target(dir, 0, &mut visited) {
        return Some((exe, work_dir, Some(eac)));
    }

    // 4. Legacy `.item` manifest LaunchExecutable lookup (for non-EAC games)
    if let Some(app_id) = game.provider_app_id.as_deref() {
        let short = app_id.rsplit(':').next().unwrap_or(app_id);
        if let Some((exe, work_dir)) = find_legacy_launch_executable(short, dir) {
            return Some((exe, work_dir, None));
        }
    }

    None
}

fn scan_generic_eac_target(
    dir: &Path,
    depth: usize,
    visited: &mut usize,
) -> Option<(PathBuf, PathBuf, EacSettings)> {
    if depth > 4 || *visited > 160 {
        return None;
    }
    *visited += 1;

    let settings_path = dir.join("EasyAntiCheat").join("Settings.json");
    if settings_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&settings_path) {
            if let Some(eac) = parse_eac_settings(&raw) {
                // Prefer bootstrapper / *_EAC_EOS.exe / *_EAC.exe sibling in the same dir.
                if let Ok(rd) = fs::read_dir(dir) {
                    let files: Vec<PathBuf> = rd
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| {
                            p.extension()
                                .and_then(|x| x.to_str())
                                .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
                        })
                        .collect();
                    let find_match = |pred: fn(&str) -> bool| -> Option<PathBuf> {
                        files.iter().find(|p| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| pred(&n.to_ascii_lowercase()))
                        }).cloned()
                    };
                    let chosen = find_match(|n| n.contains("bootstrapper"))
                        .or_else(|| find_match(|n| n.ends_with("_eac_eos.exe")))
                        .or_else(|| find_match(|n| n.ends_with("_eac.exe")))
                        .or_else(|| {
                            eac.executable
                                .as_deref()
                                .map(|e| dir.join(e))
                                .filter(|p| p.exists())
                        });
                    if let Some(exe) = chosen {
                        return Some((exe, dir.to_path_buf(), eac));
                    }
                }
            }
        }
    }

    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name == ".egstore" || name == "content" || name == "paks" || name == "movies" {
            continue;
        }
        if let Some(found) = scan_generic_eac_target(&path, depth + 1, visited) {
            return Some(found);
        }
    }
    None
}

fn find_legacy_launch_executable(short_app_name: &str, install_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let manifests_dir = program_data_dir()
        .join("Epic")
        .join("EpicGamesLauncher")
        .join("Data")
        .join("Manifests");
    let rd = fs::read_dir(manifests_dir).ok()?;
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("item") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let app_match = json
            .get("AppName")
            .and_then(|v| v.as_str())
            .is_some_and(|a| a.eq_ignore_ascii_case(short_app_name));
        if !app_match {
            continue;
        }
        let launch_exe = json.get("LaunchExecutable").and_then(|v| v.as_str())?;
        let full = install_dir.join(launch_exe);
        if full.exists() {
            let wd = full.parent().unwrap_or(install_dir).to_path_buf();
            return Some((full, wd));
        }
    }
    None
}

/// Builds standard Epic direct-launch arguments using a short-lived exchange code.
/// NEVER pass the output directly into unredacted logs.
pub fn build_direct_launch_args(
    app_name: &str,
    exchange_code: &str,
    sandbox_id: Option<&str>,
    deployment_id: Option<&str>,
) -> Vec<String> {
    build_direct_launch_args_full(app_name, exchange_code, sandbox_id, deployment_id, None, None)
}

pub fn build_direct_launch_args_full(
    app_name: &str,
    exchange_code: &str,
    sandbox_id: Option<&str>,
    deployment_id: Option<&str>,
    account_id: Option<&str>,
    display_name: Option<&str>,
) -> Vec<String> {
    let mut args = vec![
        "-AUTH_LOGIN=unused".to_string(),
        format!("-AUTH_PASSWORD={exchange_code}"),
        "-AUTH_TYPE=exchangecode".to_string(),
        format!("-epicapp={app_name}"),
        "-epicenv=Prod".to_string(),
        "-EpicPortal".to_string(),
    ];
    if let Some(sb) = sandbox_id {
        args.push(format!("-epicsandboxid={sb}"));
    }
    if let Some(dep) = deployment_id {
        args.push(format!("-epicdeploymentid={dep}"));
    }
    if let Some(uid) = account_id {
        args.push(format!("-epicuserid={uid}"));
    }
    if let Some(name) = display_name {
        args.push(format!("-epicusername={name}"));
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use gameauth_core::diag::redact;

    #[test]
    fn direct_launch_args_are_safe_when_redacted() {
        let args = build_direct_launch_args_full(
            "Sugar",
            "EXCH_SECRET_999",
            Some("sb"),
            Some("dep"),
            Some("uid12345"),
            Some("PlayerOne"),
        );
        assert!(args.contains(&"-AUTH_TYPE=exchangecode".to_string()));
        assert!(args.contains(&"-epicapp=Sugar".to_string()));
        assert!(args.contains(&"-epicdeploymentid=dep".to_string()));
        let joined = args.join(" ");
        let safe = redact(&joined);
        assert!(!safe.contains("EXCH_SECRET_999"));
        assert!(!safe.contains("uid12345"));
        assert!(!safe.contains("PlayerOne"));
        assert!(safe.contains("-AUTH_PASSWORD=[REDACTED]"));
        assert!(safe.contains("-epicuserid=[REDACTED]"));
        assert!(safe.contains("-epicusername=[REDACTED]"));
    }

    #[test]
    fn parses_eac_settings_json() {
        let raw = r#"{"executable":"RocketLeague.exe","productid":"p1","sandboxid":"sb1","deploymentid":"d1"}"#;
        let s = parse_eac_settings(raw).unwrap();
        assert_eq!(s.executable.as_deref(), Some("RocketLeague.exe"));
        assert_eq!(s.sandbox_id.as_deref(), Some("sb1"));
        assert_eq!(s.deployment_id.as_deref(), Some("d1"));
    }

    #[test]
    fn parses_epic_launch_uris() {
        let u = parse_epic_launch_uri(
            "com.epicgames.launcher://apps/9773aa1aa54f4f7b80e44bef04986cea%3A530145df28a24424923f5828cc9031a1%3ASugar?action=launch&silent=true",
        )
        .unwrap();
        assert_eq!(u.short_name, "Sugar");
        assert!(u.is_launch);

        let upd = parse_epic_launch_uri(
            "com.epicgames.launcher://apps/Fortnite?action=update",
        )
        .unwrap();
        assert_eq!(upd.short_name, "Fortnite");
        assert!(!upd.is_launch);

        assert!(parse_epic_launch_uri("com.epicgames.launcher://store/it").is_none());
    }

    #[test]
    fn classifies_modern_epic_folders() {
        let (n, id) = classify_epic_folder("Fortnite", Path::new(r"C:\Program Files\Epic Games\Fortnite"));
        assert_eq!(n, "Fortnite");
        assert_eq!(id, "Fortnite");

        let (n2, id2) = classify_epic_folder("rocketleague", Path::new(r"C:\Program Files\Epic Games\rocketleague"));
        assert_eq!(n2, "Rocket League");
        assert_eq!(id2, "Sugar");
    }
}
