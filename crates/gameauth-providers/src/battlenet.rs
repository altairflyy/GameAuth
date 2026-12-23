use crate::{OptimizeResult, ProviderAdapter, ProviderHealth, SessionContext};
use gameauth_core::backup::{ensure_backup, restore_backup, write_text_safe};
use gameauth_core::diag::Diagnostics;
use gameauth_core::process::{close_process_guarded, find_by_names};
use gameauth_core::{DetectedGame, GameAuthError, InstallInfo, LaunchMode, Platform, Result};
use gameauth_ipc::registry::{list_uninstall_entries, parse_exe_from_command, read_uri_protocol};
use gameauth_ipc::service::query_service;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct BattleNetAdapter;

const DEFAULT_ROOTS: &[&str] = &[
    r"C:\Program Files (x86)\Battle.net",
    r"C:\Program Files\Battle.net",
];

fn agent_exe_path() -> Option<PathBuf> {
    let progdata = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    let p = progdata.join("Battle.net").join("Agent").join("Agent.exe");
    p.exists().then_some(p)
}

pub fn config_json_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("Battle.net")
            .join("Battle.net.config"),
    )
}

fn find_battlenet_root() -> Option<PathBuf> {
    // 1. Windows Uninstall registry entry
    for entry in list_uninstall_entries() {
        if entry.display_name.eq_ignore_ascii_case("Battle.net") {
            if let Some(loc) = entry.install_location {
                let p = PathBuf::from(loc);
                if p.join("Battle.net.exe").exists() {
                    return Some(p);
                }
            }
        }
    }
    // 2. URI protocol handler (`battlenet://`)
    if let Some(cmd) = read_uri_protocol("battlenet") {
        if let Some(exe) = parse_exe_from_command(&cmd) {
            let exe_path = PathBuf::from(exe);
            if exe_path.exists() {
                if let Some(parent) = exe_path.parent() {
                    if parent.join("Battle.net.exe").exists() {
                        return Some(parent.to_path_buf());
                    }
                }
            }
        }
    }
    // 3. Standard defaults
    for candidate in DEFAULT_ROOTS {
        let p = PathBuf::from(candidate);
        if p.join("Battle.net.exe").exists() {
            return Some(p);
        }
    }
    None
}

/// Maps well-known Blizzard game display names to their Battle.net `--exec="launch <code>"` product codes.
fn blizzard_product_code(display_name: &str) -> Option<&'static str> {
    let lower = display_name.to_ascii_lowercase();
    if lower.contains("diablo iv") {
        Some("Fen")
    } else if lower.contains("diablo iii") {
        Some("D3")
    } else if lower.contains("diablo ii") {
        Some("OSI")
    } else if lower.contains("overwatch") {
        Some("Pro")
    } else if lower.contains("world of warcraft") {
        Some("WoW")
    } else if lower.contains("call of duty") {
        Some("codhq")
    } else if lower.contains("hearthstone") {
        Some("WTCG")
    } else if lower.contains("starcraft ii") {
        Some("S2")
    } else if lower.contains("starcraft") {
        Some("S1")
    } else if lower.contains("heroes of the storm") {
        Some("Hero")
    } else if lower.contains("warcraft iii") {
        Some("W3")
    } else {
        None
    }
}

fn is_priority_blizzard(display_name: &str) -> bool {
    let lower = display_name.to_ascii_lowercase();
    lower.contains("call of duty")
}

impl ProviderAdapter for BattleNetAdapter {
    fn platform(&self) -> Platform {
        Platform::BattleNet
    }

    fn detect_install(&self) -> InstallInfo {
        let root = find_battlenet_root();
        let exe = root.as_ref().map(|r| r.join("Battle.net.exe"));
        let installed = exe.as_ref().is_some_and(|p| p.exists());
        let agent = agent_exe_path();
        let uri_cmd = read_uri_protocol("battlenet");

        let version = root.as_ref().and_then(|r| {
            fs::read_dir(r).ok().and_then(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        if !e.path().is_dir() {
                            return None;
                        }
                        let n = e.file_name().to_string_lossy().into_owned();
                        n.strip_prefix("Battle.net.")
                            .and_then(|num| num.parse::<u64>().ok())
                            .map(|num| (num, n))
                    })
                    .max_by_key(|(num, _)| *num)
                    .map(|(_, n)| n)
            })
        });

        let mut notes = Vec::new();
        if agent.is_some() {
            notes.push("Agent.exe background HTTP daemon detected.".to_string());
        }
        notes.push(
            "Steam editions of standalone Call of Duty do NOT require Battle.net (Strategy A)."
                .to_string(),
        );

        InstallInfo {
            platform: Platform::BattleNet,
            installed,
            version,
            root_dir: installed.then_some(root).flatten(),
            main_exe: installed.then_some(exe).flatten(),
            backend_exe: agent,
            tech_stack: "Qt5 (C++) + CEF (libcef.dll) + Agent.exe daemon".to_string(),
            uri_registered: uri_cmd.is_some(),
            uri_command: uri_cmd,
            notes,
        }
    }

    fn detect_games(&self) -> Vec<DetectedGame> {
        let mut games = Vec::new();
        let mut seen_dirs: Vec<String> = Vec::new();

        // Generic discovery via Windows Uninstall registry (works across ANY drive/custom folder).
        for entry in list_uninstall_entries() {
            let is_blizzard = entry
                .publisher
                .as_deref()
                .is_some_and(|p| p.to_ascii_lowercase().contains("blizzard"));
            if !is_blizzard {
                continue;
            }
            if entry.display_name.eq_ignore_ascii_case("Battle.net") {
                continue;
            }
            let Some(loc) = entry.install_location else {
                continue;
            };
            let dir = PathBuf::from(&loc);
            if !dir.is_dir() {
                continue;
            }
            let norm = dir
                .to_string_lossy()
                .to_ascii_lowercase()
                .trim_end_matches('\\')
                .to_string();
            if seen_dirs.contains(&norm) {
                continue;
            }
            seen_dirs.push(norm);

            let code = blizzard_product_code(&entry.display_name)
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| entry.key_name.clone());
            let mut anti_cheats = Vec::new();
            if entry.display_name.to_ascii_lowercase().contains("call of duty") {
                anti_cheats.push("Ricochet".to_string());
            }

            games.push(DetectedGame {
                id: format!("battlenet:{code}"),
                name: entry.display_name.clone(),
                primary_platform: Platform::BattleNet,
                secondary_platform: None,
                steam_appid: None,
                provider_app_id: Some(code),
                install_dir: dir,
                anti_cheats,
                is_priority: is_priority_blizzard(&entry.display_name),
            });
        }

        games.sort_by(|a, b| a.name.cmp(&b.name));
        games
    }

    fn health(&self) -> ProviderHealth {
        let agent_running = find_by_names(&["Agent.exe"])
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let ui_count = find_by_names(&["Battle.net.exe"])
            .map(|v| v.len())
            .unwrap_or(0);
        let services = vec![query_service("battlenet_helpersvc")];

        ProviderHealth {
            platform: Platform::BattleNet,
            backend_running: agent_running,
            frontend_ui_count: ui_count,
            ipc_pipes: Vec::new(),
            services,
            vault_configured: false,
            notes: vec![
                "Set GameLaunchWindowBehavior=2 via `gameauth optimize battlenet --apply` to close Qt5/CEF UI automatically on game launch."
                    .to_string(),
            ],
        }
    }

    fn process_filter(&self, name: &str) -> bool {
        let l = name.to_ascii_lowercase();
        l == "battle.net.exe"
            || l == "agent.exe"
            || l == "agenthelper.exe"
            || l == "blizzarderror.exe"
            || l == "diablo iv.exe"
            || l == "diablo iv launcher.exe"
            || l == "cod.exe"
            || l == "overwatch.exe"
            || l == "wow.exe"
            || l == "hearthstone.exe"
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

        let install = self.detect_install();
        let Some(exe) = install.main_exe else {
            return Err(GameAuthError::NotFound("Battle.net.exe".to_string()));
        };
        let code = game.provider_app_id.as_deref().unwrap_or("codhq");
        let exec_arg = format!("--exec=\"launch {code}\"");

        if dry_run {
            ctx.notes
                .push(format!("[dry-run] Would launch: {} {exec_arg}", exe.display()));
            return Ok(ctx);
        }

        diag.info(
            "battlenet",
            "launching via --exec handoff",
            Some(serde_json::json!({ "product_code": code })),
        );
        let child = Command::new(exe)
            .arg(format!("--exec=launch {code}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        ctx.spawned_pids
            .push((child.id(), "Battle.net.exe".to_string()));
        Ok(ctx)
    }

    fn post_exit(&self, ctx: &SessionContext, diag: &Diagnostics) {
        for (pid, name) in &ctx.spawned_pids {
            if name.eq_ignore_ascii_case("Battle.net.exe") {
                if let Ok(closed) = close_process_guarded(*pid, name, 3000, false) {
                    diag.info(
                        "battlenet",
                        "post-exit graceful shutdown of Battle.net UI",
                        Some(serde_json::json!({ "pid": pid, "closed": closed })),
                    );
                }
            }
        }
    }

    fn optimize_config(&self, restore: bool) -> Result<OptimizeResult> {
        let Some(cfg_path) = config_json_path() else {
            return Err(GameAuthError::NotFound("APPDATA not set".to_string()));
        };
        if !cfg_path.exists() {
            return Err(GameAuthError::NotFound(cfg_path.display().to_string()));
        }

        if restore {
            let restored = restore_backup(&cfg_path)?;
            return Ok(OptimizeResult {
                platform: Platform::BattleNet,
                config_path: cfg_path.display().to_string(),
                backup_path: None,
                changed: restored,
                summary: if restored {
                    "Restored original Battle.net.config from .gameauth.bak".to_string()
                } else {
                    "No .gameauth.bak backup found to restore".to_string()
                },
            });
        }

        let bak = ensure_backup(&cfg_path)?;
        let raw = fs::read_to_string(&cfg_path)?;
        let (updated, changed) = set_exit_on_game_launch(&raw)?;
        if changed {
            write_text_safe(&cfg_path, &updated)?;
        }

        Ok(OptimizeResult {
            platform: Platform::BattleNet,
            config_path: cfg_path.display().to_string(),
            backup_path: Some(bak.display().to_string()),
            changed,
            summary: if changed {
                "Set Client.GameLaunchWindowBehavior = \"2\" (exit Battle.net UI on game launch)".to_string()
            } else {
                "Battle.net.config already configured to exit on game launch".to_string()
            },
        })
    }
}

/// Helper to check whether a Battle.net backup exists (used by full restore).
pub fn config_path_if_exists() -> Option<PathBuf> {
    config_json_path().filter(|p| Path::new(p).exists())
}

/// Sets `Client.GameLaunchWindowBehavior = "2"` (exit Battle.net completely on game launch).
pub fn set_exit_on_game_launch(raw_json: &str) -> Result<(String, bool)> {
    let mut val: serde_json::Value = serde_json::from_str(raw_json)?;
    let client = val
        .as_object_mut()
        .ok_or_else(|| GameAuthError::Config("Battle.net.config root is not an object".into()))?
        .entry("Client")
        .or_insert_with(|| serde_json::json!({}));

    let client_obj = client
        .as_object_mut()
        .ok_or_else(|| GameAuthError::Config("Battle.net.config Client is not an object".into()))?;

    let already = client_obj
        .get("GameLaunchWindowBehavior")
        .and_then(|v| v.as_str())
        == Some("2");
    if already {
        return Ok((raw_json.to_string(), false));
    }

    client_obj.insert(
        "GameLaunchWindowBehavior".to_string(),
        serde_json::Value::String("2".to_string()),
    );
    let formatted = serde_json::to_string_pretty(&val)?;
    Ok((formatted, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_exit_on_game_launch_idempotently() {
        let input = r#"{"Client":{"AutoLogin":"true"},"Games":{}}"#;
        let (out, changed) = set_exit_on_game_launch(input).unwrap();
        assert!(changed);
        assert!(out.contains("\"GameLaunchWindowBehavior\": \"2\""));
        assert!(out.contains("\"AutoLogin\": \"true\""));

        let (_out2, changed2) = set_exit_on_game_launch(&out).unwrap();
        assert!(!changed2);
    }

    #[test]
    fn maps_blizzard_product_codes() {
        assert_eq!(blizzard_product_code("Diablo IV"), Some("Fen"));
        assert_eq!(blizzard_product_code("Overwatch 2"), Some("Pro"));
        assert_eq!(blizzard_product_code("Call of Duty"), Some("codhq"));
    }
}
