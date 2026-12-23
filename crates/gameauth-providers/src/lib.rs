pub mod battlenet;
pub mod ea;
pub mod epic;
pub mod epic_auth;
pub mod ubisoft;

use gameauth_core::diag::{redact, Diagnostics};
use gameauth_core::{DetectedGame, InstallInfo, LaunchMode, Platform, Result};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
pub struct ProviderHealth {
    pub platform: Platform,
    pub backend_running: bool,
    pub frontend_ui_count: usize,
    pub ipc_pipes: Vec<String>,
    pub services: Vec<gameauth_ipc::service::ServiceStatus>,
    pub vault_configured: bool,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OptimizeResult {
    pub platform: Platform,
    pub config_path: String,
    pub backup_path: Option<String>,
    pub changed: bool,
    pub summary: String,
}

#[derive(Debug, Clone)]
pub struct DirectLaunchSpec {
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub fallback_exe: Option<PathBuf>,
    pub fallback_args: Vec<String>,
}

impl DirectLaunchSpec {
    pub fn redacted_args_preview(&self) -> String {
        redact(&self.args.join(" "))
    }
}

#[derive(Debug, Clone)]
pub struct SessionContext {
    pub spawned_pids: Vec<(u32, String)>,
    pub pruned_pids: Vec<u32>,
    pub game_exes: Vec<String>,
    pub notes: Vec<String>,
    pub direct_launch: Option<DirectLaunchSpec>,
}

impl SessionContext {
    pub fn empty() -> Self {
        Self {
            spawned_pids: Vec::new(),
            pruned_pids: Vec::new(),
            game_exes: Vec::new(),
            notes: Vec::new(),
            direct_launch: None,
        }
    }
}

pub trait ProviderAdapter: Send + Sync {
    fn platform(&self) -> Platform;
    fn detect_install(&self) -> InstallInfo;
    fn detect_games(&self) -> Vec<DetectedGame>;
    fn health(&self) -> ProviderHealth;
    fn process_filter(&self, name: &str) -> bool;

    /// Optional pre-launch preparation (e.g., ensuring minimal backend without full UI).
    fn prepare_launch(
        &self,
        _game: &DetectedGame,
        _mode: LaunchMode,
        _diag: &Diagnostics,
        _dry_run: bool,
    ) -> Result<SessionContext> {
        Ok(SessionContext::empty())
    }

    /// Optional post-launch optimization (e.g., opt-in CEF pruning once IPC pipes are verified).
    fn post_launch(
        &self,
        _game: &DetectedGame,
        _mode: LaunchMode,
        _ctx: &mut SessionContext,
        _diag: &Diagnostics,
    ) -> Result<()> {
        Ok(())
    }

    /// Graceful cleanup of non-essential processes owned by GameAuth when game exits.
    fn post_exit(&self, _ctx: &SessionContext, _diag: &Diagnostics) {}

    /// Optional reversible configuration optimization (`restore = true` restores original backup).
    fn optimize_config(&self, _restore: bool) -> Result<OptimizeResult> {
        Err(gameauth_core::GameAuthError::Config(format!(
            "{} does not have a reversible config optimizer",
            self.platform().display_name()
        )))
    }
}

pub fn all_adapters() -> Vec<Box<dyn ProviderAdapter>> {
    vec![
        Box::new(ubisoft::UbisoftAdapter),
        Box::new(epic::EpicAdapter),
        Box::new(battlenet::BattleNetAdapter),
        Box::new(ea::EaAdapter),
    ]
}

pub fn adapter_for(platform: Platform) -> Option<Box<dyn ProviderAdapter>> {
    all_adapters().into_iter().find(|a| a.platform() == platform)
}
