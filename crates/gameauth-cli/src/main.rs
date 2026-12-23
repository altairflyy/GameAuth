mod hooks;
mod setup;
mod steam_sync;

use gameauth_core::compat::{CompatibilityConfig, CompatibilityEngine};
use gameauth_core::diag::Diagnostics;
use gameauth_core::metrics::{round1, sample_filtered, sample_self};
use gameauth_core::process::wait_for_exit;
use gameauth_core::vault::CredentialVault;
use gameauth_core::{DetectedGame, LaunchMode, Platform, Result};
use gameauth_ipc::steam::scan_steam_games;
use gameauth_providers::epic_auth;
use gameauth_providers::{adapter_for, all_adapters};
use serde::Serialize;
use std::io::{self, Read, Write};
use std::process::{Command, ExitCode, Stdio};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "--verbose" || a == "-v");
    let diag = Diagnostics::open_default(verbose);

    if args.is_empty() {
        if setup::is_own_console() {
            let res = setup::run_interactive_menu(&diag, cmd_status, cmd_detect);
            return if res.is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        print_help();
        return ExitCode::SUCCESS;
    }

    if matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_help();
        return ExitCode::SUCCESS;
    }

    let result = match args[0].as_str() {
        "setup" | "install" => cmd_setup(&args[1..], &diag),
        "restore-all" | "uninstall" => cmd_restore_all(&args[1..], &diag),
        "status" => cmd_status(&args[1..]),
        "detect" => cmd_detect(&args[1..]),
        "audit" => cmd_audit(&args[1..]),
        "benchmark" => cmd_benchmark(&args[1..]),
        "auth" => cmd_auth(&args[1..], &diag),
        "launch" => cmd_launch(&args[1..], &diag),
        "optimize" => cmd_optimize(&args[1..], &diag),
        "hook" => cmd_hook(&args[1..], &diag),
        "sync-steam" => cmd_sync_steam(&args[1..], &diag),
        "handle-uri" => cmd_handle_uri(&args[1..], &diag),
        "vault" => cmd_vault(&args[1..]),
        "diag" => cmd_diag(&args[1..], &diag),
        other => {
            eprintln!("Unknown command: '{other}'\n");
            print_help();
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            diag.error("cli", &e.to_string(), None);
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    println!(
        "GameAuth v{} — Universal Headless Gaming Runtime (Windows Native Rust)

USAGE:
  gameauth setup [--yes]
  gameauth restore-all [--purge] [--no-restart]
  gameauth status [--json]
  gameauth detect [--all] [--json]
  gameauth audit <ubisoft|epic|battlenet|ea> [--json]
  gameauth benchmark <ubisoft|epic|battlenet|ea|self> [--samples N] [--json]
  gameauth auth status [--json]
  gameauth auth epic [--device] [--code-stdin] [--logout]
  gameauth launch <appid|name> [--mode auto|minimal|prune-cef|fallback] [--dry-run] [-- <cmd...>]
  gameauth optimize <ubisoft|battlenet> [--apply|--restore]
  gameauth hook <status|epic> [--enable|--disable]
  gameauth sync-steam [--apply|--restore] [--mode minimal|prune-cef] [--no-restart]
  gameauth handle-uri <uri> [--dry-run]
  gameauth vault <list|status|set-stdin|delete> [key]
  gameauth diag [--tail N]

Steam Launch Options example:
  \"%LOCALAPPDATA%\\GameAuth\\bin\\gameauthw.exe\" launch 359550 --mode prune-cef -- %command%

Global flags:
  -v, --verbose    Print structured diagnostic events to stderr
  -h, --help       Show this help"
        , env!("CARGO_PKG_VERSION")
    );
}

fn cmd_setup(args: &[String], diag: &Diagnostics) -> Result<()> {
    let yes_all = args.iter().any(|a| a == "--yes" || a == "-y");
    setup::run_setup(yes_all, diag)
}

fn cmd_restore_all(args: &[String], diag: &Diagnostics) -> Result<()> {
    let purge = args.iter().any(|a| a == "--purge");
    let no_restart = args.iter().any(|a| a == "--no-restart");
    setup::run_restore_all(purge, no_restart, diag)
}

fn parse_platform(s: &str) -> Result<Platform> {
    match s.to_ascii_lowercase().as_str() {
        "ubisoft" | "uplay" | "upc" => Ok(Platform::Ubisoft),
        "epic" | "egs" => Ok(Platform::Epic),
        "battlenet" | "bnet" | "blizzard" => Ok(Platform::BattleNet),
        "ea" | "eadesktop" | "origin" => Ok(Platform::Ea),
        other => Err(gameauth_core::GameAuthError::InvalidInput(format!(
            "unknown platform '{other}' (expected: ubisoft, epic, battlenet, ea)"
        ))),
    }
}

fn collect_all_games() -> Vec<DetectedGame> {
    let mut games = scan_steam_games();
    for adapter in all_adapters() {
        games.extend(adapter.detect_games());
    }
    games
}

fn cmd_status(args: &[String]) -> Result<()> {
    let json_mode = args.iter().any(|a| a == "--json");

    #[derive(Serialize)]
    struct PlatformStatus {
        install: gameauth_core::InstallInfo,
        health: gameauth_providers::ProviderHealth,
    }

    let mut statuses = Vec::new();
    for adapter in all_adapters() {
        statuses.push(PlatformStatus {
            install: adapter.detect_install(),
            health: adapter.health(),
        });
    }
    let self_metric = sample_self();
    let vault_keys = CredentialVault::open_default().list_keys().unwrap_or_default();

    if json_mode {
        let out = serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "runtime_self": self_metric,
            "vault_keys": vault_keys,
            "platforms": statuses,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    println!("GameAuth v{} — Runtime Status", env!("CARGO_PKG_VERSION"));
    if let Some(m) = self_metric {
        println!(
            "Runtime self footprint: Private {:.1} MB | WS {:.1} MB | CPU {} ms",
            m.private_bytes as f64 / 1_048_576.0,
            m.working_set_bytes as f64 / 1_048_576.0,
            m.cpu_time_ms
        );
    }
    println!("DPAPI Vault entries: {}", vault_keys.len());
    println!();

    for st in statuses {
        let inst = &st.install;
        let h = &st.health;
        println!(
            "[{}] installed={} uri={} backend_running={} ui_procs={} ipc_pipes={}",
            inst.platform.display_name(),
            inst.installed,
            inst.uri_registered,
            h.backend_running,
            h.frontend_ui_count,
            h.ipc_pipes.len()
        );
        println!("  Tech stack: {}", inst.tech_stack);
        if let Some(ref v) = inst.version {
            println!("  Version:    {v}");
        }
        if !h.services.is_empty() {
            let svc_str: Vec<String> = h
                .services
                .iter()
                .map(|s| format!("{}={}", s.name, s.state))
                .collect();
            println!("  Services:   {}", svc_str.join(", "));
        }
        for note in inst.notes.iter().chain(h.notes.iter()) {
            println!("  Note:       {note}");
        }
        println!();
    }
    Ok(())
}

fn cmd_detect(args: &[String]) -> Result<()> {
    let json_mode = args.iter().any(|a| a == "--json");
    let show_all = args.iter().any(|a| a == "--all");
    let engine = CompatibilityEngine::new(CompatibilityConfig::load_default());

    let games = collect_all_games();
    let filtered: Vec<&DetectedGame> = if show_all {
        games.iter().collect()
    } else {
        games
            .iter()
            .filter(|g| g.is_priority || g.secondary_platform.is_some() || g.primary_platform != Platform::Steam)
            .collect()
    };

    if json_mode {
        let items: Vec<_> = filtered
            .iter()
            .map(|g| {
                let d = engine.decide(g, LaunchMode::Auto);
                serde_json::json!({ "game": g, "decision": d })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }

    println!(
        "Detected {} game(s) total (showing {} relevant; use --all for full Steam list):\n",
        games.len(),
        filtered.len()
    );
    for g in filtered {
        let d = engine.decide(g, LaunchMode::Auto);
        let sec = g
            .secondary_platform
            .map(|p| format!(" + {}", p.display_name()))
            .unwrap_or_default();
        let ac = if g.anti_cheats.is_empty() {
            "none".to_string()
        } else {
            g.anti_cheats.join(", ")
        };
        println!(
            "- {} [{}]\n    Store: {}{} | Anti-Cheat: {}\n    Strategy: {} | Mode: {:?}\n    Reason: {}",
            g.name, g.id, g.primary_platform.display_name(), sec, ac, d.strategy.label(), d.mode, d.reason
        );
    }
    Ok(())
}

fn cmd_audit(args: &[String]) -> Result<()> {
    let json_mode = args.iter().any(|a| a == "--json");
    let plat_arg = args.first().map(|s| s.as_str()).unwrap_or("ubisoft");
    let platform = parse_platform(plat_arg)?;
    let adapter = adapter_for(platform)
        .ok_or_else(|| gameauth_core::GameAuthError::NotFound(platform.display_name().into()))?;

    let report = sample_filtered(|p| adapter.process_filter(&p.name))?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    println!(
        "Live Read-Only Audit: {} ({} process(es))",
        platform.display_name(),
        report.processes.len()
    );
    println!("Note: {}\n", report.note);
    println!(
        "{:<24} {:>5} {:>11} {:>10} {:>8} {:>8}",
        "Role", "Count", "Private MB", "WS MB", "Threads", "CPU (s)"
    );
    println!("{}", "-".repeat(72));
    for r in &report.by_role {
        println!(
            "{:<24} {:>5} {:>11.1} {:>10.1} {:>8} {:>8.1}",
            r.role, r.count, r.private_mb, r.working_set_mb, r.threads, r.cpu_time_s
        );
    }
    Ok(())
}

fn cmd_benchmark(args: &[String]) -> Result<()> {
    let json_mode = args.iter().any(|a| a == "--json");
    let target = args.first().map(|s| s.as_str()).unwrap_or("self");
    let mut samples: usize = 3;
    if let Some(pos) = args.iter().position(|a| a == "--samples") {
        if let Some(val) = args.get(pos + 1).and_then(|s| s.parse::<usize>().ok()) {
            samples = val.clamp(1, 20);
        }
    }

    let mut priv_series = Vec::with_capacity(samples);
    let mut ws_series = Vec::with_capacity(samples);
    let mut proc_counts = Vec::with_capacity(samples);
    let mut thread_counts = Vec::with_capacity(samples);

    for i in 0..samples {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        if target.eq_ignore_ascii_case("self") {
            if let Some(m) = sample_self() {
                priv_series.push(m.private_bytes as f64 / 1_048_576.0);
                ws_series.push(m.working_set_bytes as f64 / 1_048_576.0);
                proc_counts.push(1usize);
                thread_counts.push(m.threads);
            }
        } else {
            let platform = parse_platform(target)?;
            let adapter = adapter_for(platform).unwrap();
            let rep = sample_filtered(|p| {
                adapter.process_filter(&p.name)
                    && !matches!(
                        p.role,
                        gameauth_core::ProcessRole::Game | gameauth_core::ProcessRole::AntiCheat
                    )
            })?;
            let priv_sum: u64 = rep.processes.iter().map(|p| p.private_bytes).sum();
            let ws_sum: u64 = rep.processes.iter().map(|p| p.working_set_bytes).sum();
            let th_sum: u32 = rep.processes.iter().map(|p| p.threads).sum();
            priv_series.push(priv_sum as f64 / 1_048_576.0);
            ws_series.push(ws_sum as f64 / 1_048_576.0);
            proc_counts.push(rep.processes.len());
            thread_counts.push(th_sum);
        }
    }

    let avg = |v: &[f64]| if v.is_empty() { 0.0 } else { round1(v.iter().sum::<f64>() / v.len() as f64) };
    let avg_priv = avg(&priv_series);
    let avg_ws = avg(&ws_series);
    let avg_procs = if proc_counts.is_empty() {
        0.0
    } else {
        round1(proc_counts.iter().sum::<usize>() as f64 / proc_counts.len() as f64)
    };
    let avg_threads = if thread_counts.is_empty() {
        0.0
    } else {
        round1(thread_counts.iter().sum::<u32>() as f64 / thread_counts.len() as f64)
    };

    if json_mode {
        let out = serde_json::json!({
            "target": target,
            "samples": samples,
            "avg_private_mb": avg_priv,
            "avg_working_set_mb": avg_ws,
            "avg_processes": avg_procs,
            "avg_threads": avg_threads,
            "note": "Secondary launcher overhead excludes Game and Anti-Cheat processes. Working set may include shared pages."
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    println!("Benchmark target: {target} ({samples} sample(s))");
    println!("  Avg Private MB : {avg_priv:.1}");
    println!("  Avg WS MB      : {avg_ws:.1} (includes shared pages)");
    println!("  Avg Processes  : {avg_procs:.1}");
    println!("  Avg Threads    : {avg_threads:.1}");
    Ok(())
}

fn cmd_launch(args: &[String], diag: &Diagnostics) -> Result<()> {
    let target = args.first().ok_or_else(|| {
        gameauth_core::GameAuthError::InvalidInput("missing game appid or name".to_string())
    })?;

    let mut mode = LaunchMode::Auto;
    let mut dry_run = false;
    let mut passthrough: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" if i + 1 < args.len() => {
                mode = LaunchMode::parse(&args[i + 1])?;
                i += 2;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            "--verbose" | "-v" => {
                i += 1;
            }
            "--" => {
                passthrough = args[i + 1..].to_vec();
                break;
            }
            other => {
                return Err(gameauth_core::GameAuthError::InvalidInput(format!(
                    "unexpected launch flag '{other}'"
                )));
            }
        }
    }

    let games = collect_all_games();
    let lower = target.to_ascii_lowercase();
    let game = games
        .into_iter()
        .find(|g| {
            g.steam_appid.as_deref() == Some(target.as_str())
                || g.id.eq_ignore_ascii_case(target)
                || g.name.to_ascii_lowercase().contains(&lower)
        })
        .ok_or_else(|| gameauth_core::GameAuthError::NotFound(format!("game '{target}'")))?;

    let engine = CompatibilityEngine::new(CompatibilityConfig::load_default());
    let decision = engine.decide(&game, mode);
    diag.info(
        "runtime",
        "compatibility decision",
        Some(serde_json::json!({
            "game": game.name,
            "strategy": decision.strategy.label(),
            "mode": format!("{:?}", decision.mode),
            "reason": decision.reason
        })),
    );

    println!(
        "[GameAuth] {} -> Strategy {} (mode: {:?})",
        game.name,
        decision.strategy.label(),
        decision.mode
    );
    println!("[GameAuth] Reason: {}", decision.reason);

    let secondary_plat = game.secondary_platform.unwrap_or(game.primary_platform);
    let adapter = adapter_for(secondary_plat);

    // Prepare adapter (with automatic fallback on error!).
    let mut ctx = match adapter.as_ref() {
        Some(ad) if decision.mode != LaunchMode::Fallback => {
            match ad.prepare_launch(&game, decision.mode, diag, dry_run) {
                Ok(c) => c,
                Err(e) => {
                    diag.warn(
                        "fallback",
                        &format!("adapter prepare_launch failed, reverting to native fallback: {e}"),
                        None,
                    );
                    eprintln!("[GameAuth] Adapter failed ({e}); falling back to native launch.");
                    gameauth_providers::SessionContext::empty()
                }
            }
        }
        _ => gameauth_providers::SessionContext::empty(),
    };

    for note in &ctx.notes {
        println!("[GameAuth] {note}");
    }

    if dry_run {
        if let Some(ref spec) = ctx.direct_launch {
            println!("[GameAuth][dry-run] Direct exe: {}", spec.exe.display());
            if let Some(ref wd) = spec.working_dir {
                println!("[GameAuth][dry-run] WorkDir:    {}", wd.display());
            }
            println!("[GameAuth][dry-run] Args:       {}", spec.redacted_args_preview());
            if let Some(ref fb) = spec.fallback_exe {
                println!("[GameAuth][dry-run] Fallback:   {} {}", fb.display(), spec.fallback_args.join(" "));
            }
        }
        if !passthrough.is_empty() {
            println!("[GameAuth][dry-run] Would exec: {}", gameauth_core::diag::redact(&passthrough.join(" ")));
        }
        return Ok(());
    }

    if passthrough.is_empty() {
        if let Some(spec) = ctx.direct_launch.take() {
            let mut cmd = Command::new(&spec.exe);
            cmd.args(&spec.args);
            if let Some(ref wd) = spec.working_dir {
                cmd.current_dir(wd);
            }
            match cmd.spawn() {
                Ok(mut child) => {
                    let game_pid = child.id();
                    diag.info(
                        "runtime",
                        "spawned direct Strategy B game process",
                        Some(serde_json::json!({
                            "pid": game_pid,
                            "game": game.name,
                            "exe": spec.exe.file_name().and_then(|n| n.to_str()).unwrap_or("")
                        })),
                    );
                    println!("[GameAuth] Direct launch started (PID {game_pid}). Monitoring exit without polling...");
                    let _ = wait_for_exit(game_pid, u32::MAX);
                    let _ = child.wait();
                    diag.info(
                        "runtime",
                        "direct launch process exited",
                        Some(serde_json::json!({ "pid": game_pid, "game": game.name })),
                    );
                    if let Some(ref ad) = adapter {
                        ad.post_exit(&ctx, diag);
                    }
                    return Ok(());
                }
                Err(e) => {
                    diag.warn(
                        "fallback",
                        &format!("direct launch spawn failed ({e}); trying fallback launcher"),
                        Some(serde_json::json!({ "game": game.name })),
                    );
                    if let Some(fb_exe) = spec.fallback_exe {
                        eprintln!("[GameAuth] Direct launch failed ({e}); falling back to {}", fb_exe.display());
                        let child = Command::new(fb_exe)
                            .args(&spec.fallback_args)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .spawn()?;
                        ctx.spawned_pids.push((child.id(), "fallback".to_string()));
                        return Ok(());
                    }
                    return Err(e.into());
                }
            }
        }
        println!("[GameAuth] No '-- <command>' supplied; preparation complete.");
        return Ok(());
    }

    // Launch the exact original Steam/game command preserving environment & handles.
    let mut child = Command::new(&passthrough[0]).args(&passthrough[1..]).spawn()?;
    let game_pid = child.id();
    diag.info(
        "runtime",
        "spawned game process",
        Some(serde_json::json!({ "pid": game_pid, "game": game.name })),
    );

    // Opt-in post-launch optimization (e.g., prune-cef) runs after game launch.
    if let Some(ref ad) = adapter {
        if decision.mode == LaunchMode::PruneCef {
            if let Err(e) = ad.post_launch(&game, decision.mode, &mut ctx, diag) {
                diag.warn("fallback", &format!("post_launch failed: {e}"), None);
            }
        }
    }

    // Zero-polling event-driven wait on the process kernel handle.
    let _ = wait_for_exit(game_pid, u32::MAX);
    let _ = child.wait();
    diag.info(
        "runtime",
        "game exited; releasing owned resources",
        Some(serde_json::json!({ "pid": game_pid })),
    );

    if let Some(ref ad) = adapter {
        ad.post_exit(&ctx, diag);
    }
    Ok(())
}

fn cmd_optimize(args: &[String], diag: &Diagnostics) -> Result<()> {
    let plat_arg = args.first().ok_or_else(|| {
        gameauth_core::GameAuthError::InvalidInput("usage: optimize <ubisoft|battlenet> [--apply|--restore]".into())
    })?;
    let platform = parse_platform(plat_arg)?;
    let restore = args.iter().any(|a| a == "--restore");
    let apply = args.iter().any(|a| a == "--apply");

    if !apply && !restore {
        println!("Dry check: pass --apply to optimize (creates .gameauth.bak backup) or --restore to revert.");
        return Ok(());
    }

    let adapter = adapter_for(platform)
        .ok_or_else(|| gameauth_core::GameAuthError::NotFound(platform.display_name().into()))?;
    let res = adapter.optimize_config(restore)?;
    diag.info(
        "optimize",
        &res.summary,
        Some(serde_json::json!({
            "platform": res.platform.as_str(),
            "changed": res.changed,
            "restore": restore
        })),
    );
    println!("[{}] {}", res.platform.display_name(), res.summary);
    println!("  File: {}", res.config_path);
    if let Some(bak) = res.backup_path {
        println!("  Backup: {bak}");
    }
    Ok(())
}

fn cmd_hook(args: &[String], diag: &Diagnostics) -> Result<()> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("status");
    match sub {
        "status" => {
            let store = hooks::load_hooks();
            println!("Universal Per-User URI Hooks (HKCU, zero-admin):");
            for (name, scheme) in [
                ("Epic Games", hooks::SCHEME_EPIC),
                ("Ubisoft Connect", hooks::SCHEME_UBISOFT),
            ] {
                let hkcu = gameauth_ipc::registry::read_hkcu_uri_protocol(scheme);
                let hkcr = gameauth_ipc::registry::read_uri_protocol(scheme);
                let active = hkcu.as_deref().is_some_and(hooks::is_gameauth_handler)
                    || hkcr.as_deref().is_some_and(hooks::is_gameauth_handler);
                let saved = store.hooks.get(scheme);
                let prune = saved.is_some_and(|e| e.prune_cef);
                println!(
                    "  [{name}] {scheme}:// hooked={active} prune_cef={prune} backup={}",
                    saved.is_some()
                );
                if let Some(e) = saved {
                    println!("    Original exe: {}", e.original_exe);
                }
            }
            Ok(())
        }
        other => {
            let platform = parse_platform(other)?;
            let enable = args.iter().any(|a| a == "--enable");
            let disable = args.iter().any(|a| a == "--disable");
            let prune_cef = args.iter().any(|a| a == "--prune-cef");
            let unsafe_force = args.iter().any(|a| a == "--unsafe-force");
            if !enable && !disable {
                println!("Specify --enable or --disable.");
                return Ok(());
            }
            if disable {
                let restored = hooks::disable_hook(platform, diag)?;
                println!(
                    "[{}] Universal URI hook disabled (restored={restored}).",
                    platform.display_name()
                );
            } else {
                let entry = hooks::enable_hook(platform, prune_cef, unsafe_force, diag)?;
                println!(
                    "[{}] Universal URI hook ENABLED for {}:// (prune_cef={}).",
                    platform.display_name(),
                    entry.scheme,
                    entry.prune_cef
                );
                println!("  Original handler backed up: {}", entry.original_exe);
            }
            Ok(())
        }
    }
}

fn cmd_sync_steam(args: &[String], diag: &Diagnostics) -> Result<()> {
    let apply = args.iter().any(|a| a == "--apply");
    let restore = args.iter().any(|a| a == "--restore");
    let no_restart = args.iter().any(|a| a == "--no-restart");
    let mut mode = "prune-cef".to_string();
    if let Some(pos) = args.iter().position(|a| a == "--mode") {
        if let Some(val) = args.get(pos + 1) {
            let parsed = LaunchMode::parse(val)?;
            mode = match parsed {
                LaunchMode::Minimal => "minimal".to_string(),
                LaunchMode::PruneCef => "prune-cef".to_string(),
                LaunchMode::Auto => "auto".to_string(),
                LaunchMode::Fallback => "fallback".to_string(),
            };
        }
    }
    steam_sync::run_sync_steam(apply, restore, &mode, no_restart, false, diag)
}

fn cmd_handle_uri(args: &[String], diag: &Diagnostics) -> Result<()> {
    let dry_run = args.iter().any(|a| a == "--dry-run");
    let uri = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .ok_or_else(|| gameauth_core::GameAuthError::InvalidInput("missing URI".into()))?;
    hooks::handle_uri(uri, dry_run, diag)
}

fn cmd_vault(args: &[String]) -> Result<()> {
    let vault = CredentialVault::open_default();
    let sub = args.first().map(|s| s.as_str()).unwrap_or("list");
    match sub {
        "list" => {
            let keys = vault.list_keys()?;
            if keys.is_empty() {
                println!("Vault is empty (DPAPI directory: {}).", gameauth_core::vault_dir().display());
            } else {
                for k in keys {
                    println!("- {k}");
                }
            }
        }
        "status" => {
            let key = args.get(1).ok_or_else(|| {
                gameauth_core::GameAuthError::InvalidInput("missing vault key".into())
            })?;
            println!("{key}: present={}", vault.exists(key)?);
        }
        "set-stdin" => {
            let key = args.get(1).ok_or_else(|| {
                gameauth_core::GameAuthError::InvalidInput("missing vault key".into())
            })?;
            let mut buf = Vec::new();
            std::io::stdin().read_to_end(&mut buf)?;
            while buf.last().is_some_and(|&b| b == b'\r' || b == b'\n') {
                buf.pop();
            }
            if buf.is_empty() {
                return Err(gameauth_core::GameAuthError::InvalidInput(
                    "empty secret on stdin".into(),
                ));
            }
            vault.set(key, &buf)?;
            println!("Stored '{key}' encrypted with Windows DPAPI.");
        }
        "delete" => {
            let key = args.get(1).ok_or_else(|| {
                gameauth_core::GameAuthError::InvalidInput("missing vault key".into())
            })?;
            let removed = vault.delete(key)?;
            println!("Deleted '{key}': {removed}");
        }
        other => {
            return Err(gameauth_core::GameAuthError::InvalidInput(format!(
                "unknown vault subcommand '{other}'"
            )));
        }
    }
    Ok(())
}

fn cmd_auth(args: &[String], diag: &Diagnostics) -> Result<()> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("status");
    let vault = CredentialVault::open_default();

    match sub {
        "status" => {
            let json_mode = args.iter().any(|a| a == "--json");
            let epic = epic_auth::auth_status(&vault);
            if json_mode {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({ "epic": epic }))?
                );
                return Ok(());
            }
            println!("Authentication Status (DPAPI Vault):");
            if epic.present {
                println!(
                    "  [Epic Games] present=true account={} access_valid={} (ttl {}s) refresh_valid={} (ttl {}s)",
                    epic.account_id_masked.as_deref().unwrap_or("****"),
                    epic.access_valid,
                    epic.access_expires_in_s,
                    epic.refresh_valid,
                    epic.refresh_expires_in_s
                );
            } else {
                println!("  [Epic Games] present=false (run `gameauth auth epic` to sign in)");
            }
            Ok(())
        }
        "epic" => {
            let do_logout = args.iter().any(|a| a == "--logout");
            let use_device = args.iter().any(|a| a == "--device");
            let code_stdin = args.iter().any(|a| a == "--code-stdin");

            if do_logout {
                let removed = epic_auth::logout(&vault, diag)?;
                println!("Epic OAuth session removed from DPAPI vault: {removed}");
                return Ok(());
            }

            if use_device {
                let start = epic_auth::start_device_auth(diag)?;
                println!("Epic Games Device Authorization");
                println!(
                    "Open in browser: {}",
                    start
                        .verification_uri_complete
                        .as_deref()
                        .unwrap_or(&start.verification_uri)
                );
                println!("User code: {}", start.user_code);
                println!("Waiting for approval (expires in {}s)...", start.expires_in);
                let _ = io::stdout().flush();
                let session = epic_auth::poll_device_auth(&start, &vault, diag)?;
                println!(
                    "Authenticated and stored encrypted in DPAPI vault (account: {}).",
                    epic_auth::mask_identifier(&session.account_id)
                );
                return Ok(());
            }

            let raw_input = if code_stdin {
                let mut buf = String::new();
                io::stdin().read_to_string(&mut buf)?;
                buf
            } else {
                println!("Epic Games Interactive OAuth (Authorization Code Flow)");
                println!("1. Open this official Epic login URL in your browser and complete login/2FA:");
                println!("   {}", epic_auth::authorization_url());
                println!("2. After login, Epic displays a small JSON containing \"authorizationCode\".");
                print!("3. Paste the authorizationCode (or the full JSON) here and press Enter: ");
                let _ = io::stdout().flush();
                let mut line = String::new();
                io::stdin().read_line(&mut line)?;
                line
            };

            let code = epic_auth::extract_authorization_code(&raw_input)?;
            let session = epic_auth::exchange_authorization_code(&code, &vault, diag)?;
            println!(
                "Epic OAuth session stored encrypted in Windows DPAPI vault (account: {}, key: {}).",
                epic_auth::mask_identifier(&session.account_id),
                epic_auth::VAULT_SESSION_KEY
            );
            Ok(())
        }
        other => Err(gameauth_core::GameAuthError::InvalidInput(format!(
            "unknown auth subcommand '{other}' (expected: status, epic)"
        ))),
    }
}

fn cmd_diag(args: &[String], diag: &Diagnostics) -> Result<()> {
    let mut tail: usize = 30;
    if let Some(pos) = args.iter().position(|a| a == "--tail") {
        if let Some(val) = args.get(pos + 1).and_then(|s| s.parse::<usize>().ok()) {
            tail = val.clamp(1, 500);
        }
    }
    println!("Diagnostics log: {}", diag.path().display());
    for line in diag.read_tail(tail)? {
        println!("{line}");
    }
    Ok(())
}
