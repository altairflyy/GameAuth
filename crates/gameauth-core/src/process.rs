use crate::{GameAuthError, ProcessRole, Result};
use serde::Serialize;
use std::mem::{size_of, zeroed};
use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};

#[derive(Debug, Clone, Serialize)]
pub struct ProcessEntry {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub threads: u32,
    pub role: ProcessRole,
}

/// Hard-protected processes that GameAuth will NEVER terminate or interfere with.
/// Includes anti-cheats, Steam core host, and critical Windows components.
const PROTECTED_SUBSTRINGS: &[&str] = &[
    "beservice",
    "_be.exe",
    "battleye",
    "easyanticheat",
    "_eac.exe",
    "_eac_eos.exe",
    "eaanticheat",
    "javelin",
    "sen_service",
    "sen_launcher",
    "sentinel",
    "ricochet",
    "randgrid",
    "vgc.exe",
    "vgk",
    "steam.exe",
    "steamservice.exe",
    "steamwebhelper.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "smss.exe",
    "explorer.exe",
    "dwm.exe",
];

pub fn is_protected_process(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    PROTECTED_SUBSTRINGS.iter().any(|p| lower.contains(p))
}

pub fn classify_process(name: &str) -> ProcessRole {
    let l = name.to_ascii_lowercase();
    if l == "gameauth.exe" {
        ProcessRole::GameAuthRuntime
    } else if l.contains("beservice")
        || l.contains("_be.exe")
        || l.contains("easyanticheat")
        || l.contains("_eac.exe")
        || l.contains("_eac_eos.exe")
        || l.contains("eaanticheat")
        || l.contains("sen_service")
        || l.contains("sen_launcher")
        || l.contains("randgrid")
        || l == "vgc.exe"
    {
        ProcessRole::AntiCheat
    } else if l == "steam.exe" || l == "steamservice.exe" || l == "steamwebhelper.exe" {
        ProcessRole::SteamHost
    } else if l == "uplaywebcore.exe" || l == "eaciefsubprocess.exe" || l == "eacefsubprocess.exe" || l == "qtwebengineprocess.exe" {
        ProcessRole::FrontendCef
    } else if l == "eosoverlayrenderer-win64-shipping.exe" || l == "overlay.exe" {
        ProcessRole::Overlay
    } else if l == "msedgewebview2.exe" {
        ProcessRole::FrontendWebView
    } else if l.contains("crashreporter") || l == "blizzarderror.exe" || l == "errorreporter.exe" || l == "fenriserror.exe" {
        ProcessRole::CrashReporter
    } else if l == "upc.exe"
        || l == "ubisoftgamelauncher.exe"
        || l == "ubisoftgamelauncher64.exe"
        || l == "uplayservice.exe"
        || l == "upcelevationservice.exe"
        || l == "eabackgroundservice.exe"
        || l == "ealocalhostsvc.exe"
        || l == "easteamproxy.exe"
        || l == "easteamauthhelper.exe"
        || l == "agent.exe"
        || l == "agenthelper.exe"
    {
        ProcessRole::CoreBackend
    } else if l == "eaupdater.exe" || l == "epicgameslauncherupdate.exe" {
        ProcessRole::UpdateOnly
    } else if l == "rainbowsix.exe"
        || l == "fortniteclient-win64-shipping.exe"
        || l == "rocketleague.exe"
        || l == "cod.exe"
        || l == "diablo iv.exe"
        || l.starts_with("bf")
        || l.starts_with("battlefield")
    {
        ProcessRole::Game
    } else {
        ProcessRole::Unknown
    }
}

pub fn list_processes() -> Result<Vec<ProcessEntry>> {
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(GameAuthError::Win32 {
            op: "CreateToolhelp32Snapshot",
            code,
        });
    }

    let mut result = Vec::new();
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

    if unsafe { Process32FirstW(snap, &mut entry) } != 0 {
        loop {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            let role = classify_process(&name);
            result.push(ProcessEntry {
                pid: entry.th32ProcessID,
                ppid: entry.th32ParentProcessID,
                name,
                threads: entry.cntThreads,
                role,
            });
            if unsafe { Process32NextW(snap, &mut entry) } == 0 {
                break;
            }
        }
    }

    unsafe { CloseHandle(snap) };
    Ok(result)
}

pub fn find_by_names(names: &[&str]) -> Result<Vec<ProcessEntry>> {
    let procs = list_processes()?;
    Ok(procs
        .into_iter()
        .filter(|p| names.iter().any(|n| p.name.eq_ignore_ascii_case(n)))
        .collect())
}

/// Returns true if a given PID is still running (zero-polling event-friendly probe).
pub fn is_pid_alive(pid: u32) -> bool {
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return false;
    }
    let wait = unsafe { WaitForSingleObject(handle, 0) };
    unsafe { CloseHandle(handle) };
    wait != WAIT_OBJECT_0
}

/// Blocks efficiently on the kernel handle until the process exits or timeout elapses.
pub fn wait_for_exit(pid: u32, timeout_ms: u32) -> bool {
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return true;
    }
    let wait = unsafe { WaitForSingleObject(handle, timeout_ms) };
    unsafe { CloseHandle(handle) };
    wait == WAIT_OBJECT_0
}

struct CloseCtx {
    target_pid: u32,
    posted: usize,
}

unsafe extern "system" fn enum_close_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut CloseCtx);
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == ctx.target_pid {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        ctx.posted += 1;
    }
    1
}

/// Gracefully closes a non-protected process (WM_CLOSE first, TerminateProcess only if
/// `force_after_grace` is true and the process does not exit within `grace_ms`).
pub fn close_process_guarded(
    pid: u32,
    expected_name: &str,
    grace_ms: u32,
    force_after_grace: bool,
) -> Result<bool> {
    if is_protected_process(expected_name) {
        return Err(GameAuthError::ProtectedProcess(expected_name.to_string()));
    }

    // Send WM_CLOSE to any top-level windows belonging to this PID.
    let mut ctx = CloseCtx {
        target_pid: pid,
        posted: 0,
    };
    unsafe {
        EnumWindows(Some(enum_close_cb), &mut ctx as *mut CloseCtx as LPARAM);
    }

    if ctx.posted > 0 && wait_for_exit(pid, grace_ms) {
        return Ok(true);
    }

    if !force_after_grace {
        return Ok(!is_pid_alive(pid));
    }

    // Double-check live process name before terminating (protects against PID reuse).
    let live = list_processes()?;
    match live.iter().find(|p| p.pid == pid) {
        Some(proc_info) if proc_info.name.eq_ignore_ascii_case(expected_name) => {
            if is_protected_process(&proc_info.name) {
                return Err(GameAuthError::ProtectedProcess(proc_info.name.clone()));
            }
        }
        Some(_) | None => return Ok(true),
    }

    let handle = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return Ok(!is_pid_alive(pid));
    }
    let ok = unsafe { TerminateProcess(handle, 0) } != 0;
    if ok {
        unsafe { WaitForSingleObject(handle, 2000) };
    }
    unsafe { CloseHandle(handle) };
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_all_anticheats_and_steam() {
        for name in [
            "BEService.exe",
            "RainbowSix_BE.exe",
            "EasyAntiCheat_EOS.exe",
            "FortniteClient-Win64-Shipping_EAC_EOS.exe",
            "RocketLeague_EAC.exe",
            "EAAntiCheat.GameService.exe",
            "sen_service.exe",
            "steam.exe",
            "steamwebhelper.exe",
            "explorer.exe",
        ] {
            assert!(is_protected_process(name), "must protect {name}");
        }
        assert!(!is_protected_process("UplayWebCore.exe"));
        assert!(!is_protected_process("notepad.exe"));
    }

    #[test]
    fn classifies_known_roles() {
        assert_eq!(classify_process("UplayWebCore.exe"), ProcessRole::FrontendCef);
        assert_eq!(classify_process("upc.exe"), ProcessRole::CoreBackend);
        assert_eq!(classify_process("RainbowSix_BE.exe"), ProcessRole::AntiCheat);
        assert_eq!(classify_process("RainbowSix.exe"), ProcessRole::Game);
        assert_eq!(classify_process("msedgewebview2.exe"), ProcessRole::FrontendWebView);
        assert_eq!(classify_process("gameauth.exe"), ProcessRole::GameAuthRuntime);
    }

    #[test]
    fn refuses_to_close_protected_process() {
        let err = close_process_guarded(4, "BEService.exe", 0, true).unwrap_err();
        assert!(matches!(err, GameAuthError::ProtectedProcess(_)));
    }
}
