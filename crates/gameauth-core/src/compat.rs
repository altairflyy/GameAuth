use crate::{config_path, DetectedGame, LaunchMode, Platform, Result, Strategy};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompatibilityDecision {
    pub game_id: String,
    pub strategy: Strategy,
    pub mode: LaunchMode,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompatibilityConfig {
    #[serde(default)]
    pub overrides: BTreeMap<String, GameOverride>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameOverride {
    pub strategy: Option<Strategy>,
    pub mode: Option<LaunchMode>,
    pub notes: Option<String>,
}

impl CompatibilityConfig {
    pub fn load_default() -> Self {
        let path = config_path();
        if !path.exists() {
            return Self::default();
        }
        fs::read_to_string(path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_default(&self) -> Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)?;
        fs::write(path, content)?;
        Ok(())
    }
}

pub struct CompatibilityEngine {
    cfg: CompatibilityConfig,
}

impl CompatibilityEngine {
    pub fn new(cfg: CompatibilityConfig) -> Self {
        Self { cfg }
    }

    pub fn decide(&self, game: &DetectedGame, requested_mode: LaunchMode) -> CompatibilityDecision {
        if requested_mode == LaunchMode::Fallback {
            return CompatibilityDecision {
                game_id: game.id.clone(),
                strategy: Strategy::D,
                mode: LaunchMode::Fallback,
                reason: "explicit fallback mode requested by user".to_string(),
            };
        }

        if let Some(ov) = self.cfg.overrides.get(&game.id) {
            let strategy = ov.strategy.unwrap_or_else(|| default_strategy(game).0);
            let mode = if requested_mode == LaunchMode::Auto {
                ov.mode.unwrap_or(LaunchMode::Minimal)
            } else {
                requested_mode
            };
            let reason = ov
                .notes
                .clone()
                .unwrap_or_else(|| "user override from compatibility.toml".to_string());
            return CompatibilityDecision {
                game_id: game.id.clone(),
                strategy,
                mode,
                reason,
            };
        }

        let (strategy, default_mode, reason) = default_strategy(game);
        let mode = if requested_mode == LaunchMode::Auto {
            default_mode
        } else {
            requested_mode
        };

        CompatibilityDecision {
            game_id: game.id.clone(),
            strategy,
            mode,
            reason: reason.to_string(),
        }
    }
}

fn default_strategy(game: &DetectedGame) -> (Strategy, LaunchMode, &'static str) {
    let lower_name = game.name.to_ascii_lowercase();

    // Call of Duty (Steam edition) is standalone — Activision + Ricochet, zero Battle.net!
    if game.primary_platform == Platform::Steam
        && game.secondary_platform.is_none()
        && lower_name.contains("call of duty")
    {
        return (
            Strategy::A,
            LaunchMode::Minimal,
            "Steam Call of Duty is standalone (Activision + Ricochet); Battle.net is not required",
        );
    }

    match game.secondary_platform.unwrap_or(game.primary_platform) {
        Platform::Steam => (
            Strategy::A,
            LaunchMode::Minimal,
            "Native Steam title with no secondary launcher required",
        ),
        Platform::Ubisoft => (
            Strategy::C,
            LaunchMode::Minimal,
            "Ubisoft Connect requires upc.exe IPC pipes + anti-cheat; use -uplay_silent and optional opt-in CEF pruning",
        ),
        Platform::Epic => {
            if !game.anti_cheats.is_empty() || lower_name.contains("fortnite") {
                (
                    Strategy::B,
                    LaunchMode::Minimal,
                    "Direct Epic exchange-code launch preserves EasyAntiCheat_EOS; auto-fallback to EpicGamesLauncher v0.139 on failure",
                )
            } else {
                (
                    Strategy::B,
                    LaunchMode::Minimal,
                    "Direct Epic exchange-code launch eliminates WebView2/CEF frontend; auto-fallback to native launcher on failure",
                )
            }
        }
        Platform::BattleNet => (
            Strategy::C,
            LaunchMode::Minimal,
            "Battle.net requires authenticated client handshake; launch via --exec and close UI after game start",
        ),
        Platform::Ea => (
            Strategy::D,
            LaunchMode::Fallback,
            "EA App + Javelin anti-cheat currently lacks a verified headless auth path; use EABackgroundService check + native fallback",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn selects_expected_strategies_by_platform() {
        let engine = CompatibilityEngine::new(CompatibilityConfig::default());

        let r6 = DetectedGame {
            id: "steam:359550".into(),
            name: "Tom Clancy's Rainbow Six Siege".into(),
            primary_platform: Platform::Steam,
            secondary_platform: Some(Platform::Ubisoft),
            steam_appid: Some("359550".into()),
            provider_app_id: Some("1843".into()),
            install_dir: PathBuf::from("D:\\R6"),
            anti_cheats: vec!["BattlEye".into(), "Sentinel".into()],
            is_priority: true,
        };
        assert_eq!(engine.decide(&r6, LaunchMode::Auto).strategy, Strategy::C);

        let cod_steam = DetectedGame {
            id: "steam:cod".into(),
            name: "Call of Duty: Modern Warfare 4".into(),
            primary_platform: Platform::Steam,
            secondary_platform: None,
            steam_appid: Some("cod".into()),
            provider_app_id: None,
            install_dir: PathBuf::from("D:\\CoD"),
            anti_cheats: vec!["Ricochet".into()],
            is_priority: true,
        };
        assert_eq!(engine.decide(&cod_steam, LaunchMode::Auto).strategy, Strategy::A);

        let rl = DetectedGame {
            id: "epic:Sugar".into(),
            name: "Rocket League".into(),
            primary_platform: Platform::Epic,
            secondary_platform: None,
            steam_appid: None,
            provider_app_id: Some("Sugar".into()),
            install_dir: PathBuf::from("C:\\RL"),
            anti_cheats: vec![],
            is_priority: true,
        };
        assert_eq!(engine.decide(&rl, LaunchMode::Auto).strategy, Strategy::B);

        // Explicit fallback always selects Strategy D.
        assert_eq!(engine.decide(&r6, LaunchMode::Fallback).strategy, Strategy::D);
    }
}
