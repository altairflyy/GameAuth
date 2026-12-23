use crate::{ProviderAdapter, ProviderHealth};
use gameauth_core::process::find_by_names;
use gameauth_core::{DetectedGame, InstallInfo, Platform};
use gameauth_ipc::registry::{
    list_uninstall_entries, parse_exe_from_command, read_reg_string, read_uri_protocol,
};
use gameauth_ipc::service::query_service;
use std::fs;
use std::path::PathBuf;
use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;

pub struct EaAdapter;

const DEFAULT_EA_BASES: &[&str] = &[
    r"C:\Program Files\Electronic Arts\EA Desktop",
    r"C:\Program Files (x86)\Electronic Arts\EA Desktop",
];

fn find_ea_dir() -> (Option<PathBuf>, Option<String>) {
    // 1. Registry: HKLM\SOFTWARE\Electronic Arts\EA Desktop
    for key in [
        r"SOFTWARE\Electronic Arts\EA Desktop",
        r"SOFTWARE\WOW6432Node\Electronic Arts\EA Desktop",
    ] {
        if let Some(app_path) = read_reg_string(HKEY_LOCAL_MACHINE, key, Some("DesktopAppPath")) {
            let p = PathBuf::from(app_path);
            if p.exists() {
                if let Some(parent) = p.parent() {
                    return (Some(parent.to_path_buf()), None);
                }
            }
        }
        if let Some(loc) = read_reg_string(HKEY_LOCAL_MACHINE, key, Some("InstallLocation")) {
            let base = PathBuf::from(loc);
            if base.join("EADesktop.exe").exists() {
                return (Some(base), None);
            }
            if base.join("EA Desktop").join("EADesktop.exe").exists() {
                return (Some(base.join("EA Desktop")), None);
            }
        }
    }

    // 2. Uninstall registry entry ("EA app")
    for entry in list_uninstall_entries() {
        let name_l = entry.display_name.to_ascii_lowercase();
        if name_l == "ea app" || name_l == "ea desktop" {
            if let Some(loc) = entry.install_location {
                let p = PathBuf::from(loc);
                if p.join("EADesktop.exe").exists() {
                    return (Some(p), entry.display_version);
                }
                if p.join("EA Desktop").join("EADesktop.exe").exists() {
                    return (Some(p.join("EA Desktop")), entry.display_version);
                }
            }
        }
    }

    // 3. link2ea:// URI handler
    if let Some(cmd) = read_uri_protocol("link2ea") {
        if let Some(exe) = parse_exe_from_command(&cmd) {
            let p = PathBuf::from(exe);
            if let Some(parent) = p.parent() {
                if parent.join("EADesktop.exe").exists() {
                    return (Some(parent.to_path_buf()), None);
                }
            }
        }
    }

    // 4. Fallback standard directories (flat or versioned)
    for base_str in DEFAULT_EA_BASES {
        let base = PathBuf::from(base_str);
        let flat = base.join("EA Desktop");
        if flat.join("EADesktop.exe").exists() {
            return (Some(flat), None);
        }
        if let Ok(rd) = fs::read_dir(&base) {
            if let Some(best) = rd
                .flatten()
                .filter(|e| e.path().join("EA Desktop").join("EADesktop.exe").exists())
                .max_by_key(|e| e.file_name())
            {
                let ver = Some(best.file_name().to_string_lossy().into_owned());
                return (Some(best.path().join("EA Desktop")), ver);
            }
        }
    }

    (None, None)
}

impl ProviderAdapter for EaAdapter {
    fn platform(&self) -> Platform {
        Platform::Ea
    }

    fn detect_install(&self) -> InstallInfo {
        let (ea_dir, version) = find_ea_dir();
        let main_exe = ea_dir.as_ref().map(|d| d.join("EADesktop.exe"));
        let backend_exe = ea_dir.as_ref().map(|d| d.join("EABackgroundService.exe"));
        let uri_cmd = read_uri_protocol("link2ea");
        let installed = main_exe.as_ref().is_some_and(|p| p.exists());

        let mut notes = Vec::new();
        if installed && uri_cmd.is_none() {
            notes.push(
                "EA Desktop binaries exist on disk, but link2ea:// URI protocol is NOT registered (partial/unregistered install)."
                    .to_string(),
            );
        }
        notes.push(
            "EA App + Javelin anti-cheat currently requires Strategy D (native fallback) to guarantee stability."
                .to_string(),
        );

        InstallInfo {
            platform: Platform::Ea,
            installed,
            version,
            root_dir: ea_dir,
            main_exe,
            backend_exe,
            tech_stack: "Qt5 (C++) + CEF (libcef.dll) + EABackgroundService / EALocalHostSvc"
                .to_string(),
            uri_registered: uri_cmd.is_some(),
            uri_command: uri_cmd,
            notes,
        }
    }

    fn detect_games(&self) -> Vec<DetectedGame> {
        Vec::new()
    }

    fn health(&self) -> ProviderHealth {
        let backend_running = find_by_names(&["EABackgroundService.exe", "EALocalHostSvc.exe"])
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let ui_count = find_by_names(&[
            "EADesktop.exe",
            "EACefSubProcess.exe",
            "QtWebEngineProcess.exe",
        ])
        .map(|v| v.len())
        .unwrap_or(0);
        let services = vec![
            query_service("EABackgroundService"),
            query_service("EAAntiCheatService"),
        ];
        let mut notes = Vec::new();
        if read_uri_protocol("link2ea").is_none() {
            notes.push("link2ea:// URI not registered".to_string());
        }

        ProviderHealth {
            platform: Platform::Ea,
            backend_running,
            frontend_ui_count: ui_count,
            ipc_pipes: Vec::new(),
            services,
            vault_configured: false,
            notes,
        }
    }

    fn process_filter(&self, name: &str) -> bool {
        let l = name.to_ascii_lowercase();
        l == "eadesktop.exe"
            || l == "eabackgroundservice.exe"
            || l == "ealocalhostsvc.exe"
            || l == "easteamproxy.exe"
            || l == "easteamlauncher.exe"
            || l == "easteamauthhelper.exe"
            || l == "eacefsubprocess.exe"
            || l == "qtwebengineprocess.exe"
            || l == "link2ea.exe"
            || l.contains("eaanticheat")
    }
}
