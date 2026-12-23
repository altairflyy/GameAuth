use gameauth_core::diag::Diagnostics;
use gameauth_core::process::{close_process_guarded, find_by_names};
use gameauth_core::{data_dir, GameAuthError, LaunchMode, Platform, Result};
use gameauth_ipc::pipes::ubisoft_ipc_pipes;
use gameauth_ipc::registry::{
    delete_hkcu_uri_protocol, parse_exe_from_command, read_hkcu_uri_protocol, read_uri_protocol,
    set_hkcu_uri_protocol,
};
use gameauth_providers::adapter_for;
use gameauth_providers::epic::{self, EpicLaunchUri};
use gameauth_providers::ubisoft;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const SCHEME_EPIC: &str = "com.epicgames.launcher";
pub const SCHEME_UBISOFT: &str = "uplay";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookEntry {
    pub scheme: String,
    pub original_hkcu_command: Option<String>,
    pub original_hkcr_command: String,
    pub original_exe: String,
    #[serde(default)]
    pub prune_cef: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HookStore {
    pub hooks: BTreeMap<String, HookEntry>,
}

fn hooks_file() -> PathBuf {
    data_dir().join("backups").join("uri_hooks.json")
}

pub fn load_hooks() -> HookStore {
    let path = hooks_file();
    if !path.exists() {
        return HookStore::default();
    }
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_hooks(store: &HookStore) -> Result<()> {
    let path = hooks_file();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(store)?;
    gameauth_core::backup::write_text_safe(&path, &text)?;
    Ok(())
}

pub fn is_gameauth_handler(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    lower.contains("gameauthw.exe") || lower.contains("gameauth.exe")
}

/// Prefers the stable installed `%LOCALAPPDATA%\GameAuth\bin\gameauthw.exe` when present,
/// falling back to sibling `gameauthw.exe` or current executable.
pub fn stable_wrapper_exe_path() -> Result<PathBuf> {
    let installed_w = data_dir().join("bin").join("gameauthw.exe");
    if installed_w.exists() {
        return Ok(installed_w);
    }
    let cur = std::env::current_exe()?;
    let dir = cur
        .parent()
        .ok_or_else(|| GameAuthError::NotFound("executable directory".to_string()))?;
    let w = dir.join("gameauthw.exe");
    if w.exists() {
        Ok(w)
    } else {
        Ok(cur)
    }
}

pub fn scheme_for_platform(platform: Platform) -> Result<&'static str> {
    match platform {
        Platform::Epic => Ok(SCHEME_EPIC),
        Platform::Ubisoft => Ok(SCHEME_UBISOFT),
        other => Err(GameAuthError::InvalidInput(format!(
            "universal URI hook is supported for epic (got {})",
            other.as_str()
        ))),
    }
}

pub fn enable_hook(
    platform: Platform,
    prune_cef: bool,
    unsafe_force: bool,
    diag: &Diagnostics,
) -> Result<HookEntry> {
    if platform == Platform::Ubisoft && !unsafe_force {
        return Err(GameAuthError::Config(
            "Ubisoft uplay:// HKCU hook is intentionally blocked for safety: UplayService.exe validates uplay:// in RegistryUtils.cpp and exits with code 1 if overridden. Use `gameauth sync-steam --apply` for Ubisoft Steam games instead (or pass --unsafe-force only for debugging).".to_string(),
        ));
    }

    let scheme = scheme_for_platform(platform)?;
    let mut store = load_hooks();

    let current_hkcr = read_uri_protocol(scheme);
    let current_hkcu = read_hkcu_uri_protocol(scheme);

    // Save the original handler ONLY if not already hooked (never overwrite original backup).
    let entry = if let Some(existing) = store.hooks.get_mut(scheme) {
        existing.prune_cef = prune_cef;
        existing.clone()
    } else {
        let orig_cmd = current_hkcr
            .clone()
            .ok_or_else(|| GameAuthError::NotFound(format!("URI handler '{scheme}://'")))?;
        if is_gameauth_handler(&orig_cmd) {
            return Err(GameAuthError::Config(format!(
                "'{scheme}' already points to GameAuth without a saved backup"
            )));
        }
        let orig_exe = parse_exe_from_command(&orig_cmd).ok_or_else(|| {
            GameAuthError::Config(format!("failed to parse exe from '{orig_cmd}'"))
        })?;
        let created = HookEntry {
            scheme: scheme.to_string(),
            original_hkcu_command: current_hkcu.filter(|c| !is_gameauth_handler(c)),
            original_hkcr_command: orig_cmd,
            original_exe: orig_exe,
            prune_cef,
        };
        store.hooks.insert(scheme.to_string(), created.clone());
        created
    };

    save_hooks(&store)?;

    let wrapper = stable_wrapper_exe_path()?;
    let hook_cmd = format!("\"{}\" handle-uri \"%1\"", wrapper.display());
    set_hkcu_uri_protocol(scheme, &hook_cmd)?;

    diag.info(
        "hook",
        "enabled universal HKCU URI hook",
        Some(serde_json::json!({
            "scheme": scheme,
            "prune_cef": prune_cef,
        })),
    );
    Ok(entry)
}

pub fn disable_hook(platform: Platform, diag: &Diagnostics) -> Result<bool> {
    let scheme = scheme_for_platform(platform)?;
    let mut store = load_hooks();

    let Some(entry) = store.hooks.remove(scheme) else {
        // Best-effort cleanup if HKCU points at GameAuth without a backup record.
        if let Some(cur) = read_hkcu_uri_protocol(scheme) {
            if is_gameauth_handler(&cur) {
                return delete_hkcu_uri_protocol(scheme);
            }
        }
        return Ok(false);
    };

    if let Some(ref orig_hkcu) = entry.original_hkcu_command {
        set_hkcu_uri_protocol(scheme, orig_hkcu)?;
    } else {
        let _ = delete_hkcu_uri_protocol(scheme)?;
    }
    save_hooks(&store)?;

    diag.info(
        "hook",
        "disabled universal HKCU URI hook and restored original handler",
        Some(serde_json::json!({ "scheme": scheme })),
    );
    Ok(true)
}

/// Disables all supported URI hooks cleanly (used by `restore-all`).
pub fn disable_all_hooks(diag: &Diagnostics) -> Vec<(Platform, bool)> {
    let mut results = Vec::new();
    for platform in [Platform::Epic, Platform::Ubisoft] {
        let restored = disable_hook(platform, diag).unwrap_or(false);
        results.push((platform, restored));
    }
    results
}

/// Invokes the saved original launcher executable directly (never ShellExecute on URI)
/// so there is zero risk of recursive URI re-entry.
pub fn forward_to_original(entry: &HookEntry, uri: &str, diag: &Diagnostics) -> Result<()> {
    diag.info(
        "hook",
        "forwarding URI to original launcher binary",
        Some(serde_json::json!({
            "scheme": entry.scheme,
            "exe": PathBuf::from(&entry.original_exe)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
        })),
    );
    Command::new(&entry.original_exe)
        .arg(uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

pub fn handle_uri(uri: &str, dry_run: bool, diag: &Diagnostics) -> Result<()> {
    let lower = uri.to_ascii_lowercase();
    let store = load_hooks();

    if lower.starts_with("com.epicgames.launcher://") {
        let entry = store.hooks.get(SCHEME_EPIC);
        return handle_epic_uri(uri, entry, dry_run, diag);
    }

    if lower.starts_with("uplay://") {
        let entry = store.hooks.get(SCHEME_UBISOFT);
        return handle_ubisoft_uri(uri, entry, dry_run, diag);
    }

    Err(GameAuthError::InvalidInput(format!(
        "unsupported URI scheme: {uri}"
    )))
}

fn handle_epic_uri(
    uri: &str,
    hook_entry: Option<&HookEntry>,
    dry_run: bool,
    diag: &Diagnostics,
) -> Result<()> {
    let parsed = epic::parse_epic_launch_uri(uri);
    let Some(EpicLaunchUri {
        app_id,
        short_name,
        is_launch,
    }) = parsed
    else {
        if dry_run {
            println!("[dry-run] Non-app Epic URI -> forward to original EpicGamesLauncher.exe");
            return Ok(());
        }
        return forward_epic_fallback(uri, hook_entry, diag);
    };

    if !is_launch {
        if dry_run {
            println!("[dry-run] Non-launch Epic action for '{short_name}' -> forward to original EpicGamesLauncher.exe");
            return Ok(());
        }
        return forward_epic_fallback(uri, hook_entry, diag);
    }

    let adapter = adapter_for(Platform::Epic)
        .ok_or_else(|| GameAuthError::NotFound("Epic adapter".to_string()))?;
    let games = adapter.detect_games();
    let matched = games.into_iter().find(|g| {
        let pid = g.provider_app_id.as_deref().unwrap_or("");
        let pid_short = pid.rsplit(':').next().unwrap_or(pid);
        pid.eq_ignore_ascii_case(&app_id)
            || pid_short.eq_ignore_ascii_case(&short_name)
            || g.id.eq_ignore_ascii_case(&format!("epic:{short_name}"))
    });

    let Some(game) = matched else {
        diag.warn(
            "hook",
            "Epic game not found locally for URI; forwarding to original launcher",
            Some(serde_json::json!({ "app": short_name })),
        );
        if dry_run {
            println!("[dry-run] Epic game '{short_name}' not matched locally -> forward to original launcher");
            return Ok(());
        }
        return forward_epic_fallback(uri, hook_entry, diag);
    };

    let ctx = adapter.prepare_launch(&game, LaunchMode::Minimal, diag, dry_run)?;
    if let Some(spec) = ctx.direct_launch {
        if dry_run {
            println!("[dry-run] Intercepted Epic URI -> Strategy B direct launch");
            println!("  Game:    {}", game.name);
            println!("  Exe:     {}", spec.exe.display());
            println!("  Args:    {}", spec.redacted_args_preview());
            return Ok(());
        }
        let mut cmd = Command::new(&spec.exe);
        cmd.args(&spec.args);
        if let Some(ref wd) = spec.working_dir {
            cmd.current_dir(wd);
        }
        match cmd.spawn() {
            Ok(child) => {
                diag.info(
                    "hook",
                    "launched Epic game directly via universal URI hook (0 EGL)",
                    Some(serde_json::json!({
                        "game": game.name,
                        "pid": child.id(),
                        "exe": spec.exe.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                    })),
                );
                return Ok(());
            }
            Err(e) => {
                diag.warn(
                    "fallback",
                    &format!("direct Epic launch failed ({e}); forwarding URI to original launcher"),
                    Some(serde_json::json!({ "game": game.name })),
                );
                return forward_epic_fallback(uri, hook_entry, diag);
            }
        }
    }

    // No Strategy B launch spec available (e.g., no vault session or non-EAC fallback) ->
    // NEVER recursively call ShellExecute; call original exe directly!
    if dry_run {
        println!("[dry-run] Strategy B unavailable for '{}' -> forward to original EpicGamesLauncher.exe", game.name);
        return Ok(());
    }
    forward_epic_fallback(uri, hook_entry, diag)
}

fn forward_epic_fallback(
    uri: &str,
    hook_entry: Option<&HookEntry>,
    diag: &Diagnostics,
) -> Result<()> {
    if let Some(entry) = hook_entry {
        if PathBuf::from(&entry.original_exe).exists() {
            return forward_to_original(entry, uri, diag);
        }
    }
    let (fallback, _) = epic::find_epic_launcher_exe()
        .ok_or_else(|| GameAuthError::NotFound("original EpicGamesLauncher.exe".to_string()))?;
    Command::new(fallback)
        .arg(uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

fn handle_ubisoft_uri(
    uri: &str,
    hook_entry: Option<&HookEntry>,
    dry_run: bool,
    diag: &Diagnostics,
) -> Result<()> {
    let lower = uri.to_ascii_lowercase();
    let is_launch = lower.starts_with("uplay://launch/");
    let prune_cef = hook_entry.is_some_and(|e| e.prune_cef);

    if dry_run {
        println!(
            "[dry-run] Intercepted Ubisoft URI (is_launch={is_launch}, prune_cef={prune_cef}): {uri}"
        );
        return Ok(());
    }

    let upc_exe = ubisoft::find_ubisoft_root().map(|r| r.join("upc.exe"));
    if is_launch {
        if let Some(ref upc) = upc_exe {
            if upc.exists() && find_by_names(&["upc.exe"])?.is_empty() {
                let _ = Command::new(upc)
                    .arg("-uplay_silent")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
                while std::time::Instant::now() < deadline {
                    if !ubisoft_ipc_pipes().is_empty() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                diag.info(
                    "hook",
                    "ensured resident upc.exe -uplay_silent before Ubisoft URI launch",
                    Some(serde_json::json!({ "pipe_count": ubisoft_ipc_pipes().len() })),
                );
            }
        }
    }

    if let Some(entry) = hook_entry {
        forward_to_original(entry, uri, diag)?;
    } else if let Some(ref upc) = upc_exe {
        if upc.exists() {
            Command::new(upc)
                .arg(uri)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
        }
    }

    if is_launch && prune_cef {
        std::thread::sleep(std::time::Duration::from_secs(15));
        let upc_alive = !find_by_names(&["upc.exe"])?.is_empty();
        let pipes = ubisoft_ipc_pipes();
        if upc_alive && !pipes.is_empty() {
            let webcores = find_by_names(&["UplayWebCore.exe"])?;
            let mut pruned = 0usize;
            for wc in webcores {
                if close_process_guarded(wc.pid, &wc.name, 1500, true).unwrap_or(false) {
                    pruned += 1;
                }
            }
            diag.info(
                "hook",
                "post-URI prune-cef completed for Ubisoft Connect",
                Some(serde_json::json!({ "pruned": pruned, "pipes": pipes.len() })),
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_gameauth_handler() {
        assert!(is_gameauth_handler(r#""C:\x\gameauthw.exe" handle-uri "%1""#));
        assert!(is_gameauth_handler(r#""C:\x\gameauth.exe" handle-uri "%1""#));
        assert!(!is_gameauth_handler(r#""C:\x\EpicGamesLauncher.exe" %1"#));
    }

    #[test]
    fn blocks_ubisoft_uplay_hook_by_default() {
        let diag = Diagnostics::open(std::env::temp_dir().join("ga_hook_test.jsonl"), false);
        let err = enable_hook(Platform::Ubisoft, true, false, &diag).unwrap_err();
        assert!(err.to_string().contains("RegistryUtils.cpp"));
    }
}
