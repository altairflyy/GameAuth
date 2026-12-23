use gameauth_core::{GameAuthError, Result};
use std::path::PathBuf;
use std::ptr;
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

const DRIVE_FIXED: u32 = 3;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn read_reg_string(root: HKEY, subkey: &str, value_name: Option<&str>) -> Option<String> {
    let wsub = to_wide(subkey);
    let mut hkey: HKEY = ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(root, wsub.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 {
        return None;
    }

    let wval = value_name.map(to_wide);
    let name_ptr = wval.as_ref().map(|v| v.as_ptr()).unwrap_or(ptr::null());
    let mut reg_type: u32 = 0;
    let mut size: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            ptr::null(),
            &mut reg_type,
            ptr::null_mut(),
            &mut size,
        )
    };
    if rc != 0 || size == 0 || (reg_type != REG_SZ && reg_type != 2 /* REG_EXPAND_SZ */) {
        unsafe { RegCloseKey(hkey) };
        return None;
    }

    let mut buf: Vec<u16> = vec![0; (size as usize + 1) / 2];
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            ptr::null(),
            &mut reg_type,
            buf.as_mut_ptr() as *mut u8,
            &mut size,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if rc != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

pub fn read_uri_protocol(scheme: &str) -> Option<String> {
    let subkey = format!(r"{scheme}\shell\open\command");
    read_reg_string(HKEY_CLASSES_ROOT, &subkey, None)
}

pub fn read_hkcu_uri_protocol(scheme: &str) -> Option<String> {
    let subkey = format!(r"Software\Classes\{scheme}\shell\open\command");
    read_reg_string(HKEY_CURRENT_USER, &subkey, None)
}

/// Extracts the executable path from a Windows registry command string like
/// `"C:\Path\App.exe" "%1"` or `C:\Path\App.exe %1`.
pub fn parse_exe_from_command(cmd: &str) -> Option<String> {
    let t = cmd.trim();
    if let Some(rest) = t.strip_prefix('"') {
        let end = rest.find('"')?;
        let exe = rest[..end].trim();
        if exe.is_empty() {
            None
        } else {
            Some(exe.to_string())
        }
    } else {
        let exe = t.split_whitespace().next()?;
        if exe.is_empty() {
            None
        } else {
            Some(exe.to_string())
        }
    }
}

fn write_hkcu_reg_sz(subkey: &str, value_name: Option<&str>, data: &str) -> Result<()> {
    let wsub = to_wide(subkey);
    let mut hkey: HKEY = ptr::null_mut();
    let mut disp: u32 = 0;
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wsub.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            &mut disp,
        )
    };
    if rc != 0 {
        return Err(GameAuthError::Win32 {
            op: "RegCreateKeyExW",
            code: rc,
        });
    }
    let wval = value_name.map(to_wide);
    let name_ptr = wval.as_ref().map(|v| v.as_ptr()).unwrap_or(ptr::null());
    let wdata = to_wide(data);
    let byte_len = (wdata.len() * 2) as u32;
    let set_rc = unsafe {
        RegSetValueExW(
            hkey,
            name_ptr,
            0,
            REG_SZ,
            wdata.as_ptr() as *const u8,
            byte_len,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if set_rc != 0 {
        return Err(GameAuthError::Win32 {
            op: "RegSetValueExW",
            code: set_rc,
        });
    }
    Ok(())
}

/// Registers a per-user (HKCU, zero-admin) URI protocol handler override.
pub fn set_hkcu_uri_protocol(scheme: &str, command: &str) -> Result<()> {
    let root_key = format!(r"Software\Classes\{scheme}");
    let cmd_key = format!(r"Software\Classes\{scheme}\shell\open\command");
    write_hkcu_reg_sz(&root_key, Some("URL Protocol"), "")?;
    write_hkcu_reg_sz(&cmd_key, None, command)?;
    Ok(())
}

/// Deletes a per-user (HKCU) URI protocol override so Windows falls back cleanly to HKLM.
pub fn delete_hkcu_uri_protocol(scheme: &str) -> Result<bool> {
    let root_key = format!(r"Software\Classes\{scheme}");
    let wsub = to_wide(&root_key);
    let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wsub.as_ptr()) };
    if rc == 0 {
        Ok(true)
    } else if rc == 2 /* ERROR_FILE_NOT_FOUND */ {
        Ok(false)
    } else {
        Err(GameAuthError::Win32 {
            op: "RegDeleteTreeW",
            code: rc,
        })
    }
}

#[derive(Debug, Clone)]
pub struct UninstallEntry {
    pub key_name: String,
    pub display_name: String,
    pub install_location: Option<String>,
    pub publisher: Option<String>,
    pub display_version: Option<String>,
}

fn enum_subkeys(root: HKEY, subkey: &str) -> Vec<String> {
    let wsub = to_wide(subkey);
    let mut hkey: HKEY = ptr::null_mut();
    if unsafe { RegOpenKeyExW(root, wsub.as_ptr(), 0, KEY_READ, &mut hkey) } != 0 {
        return Vec::new();
    }

    let mut names = Vec::new();
    let mut idx: u32 = 0;
    loop {
        let mut buf: [u16; 256] = [0; 256];
        let mut len: u32 = buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                hkey,
                idx,
                buf.as_mut_ptr(),
                &mut len,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if rc != 0 {
            break;
        }
        names.push(String::from_utf16_lossy(&buf[..len as usize]));
        idx += 1;
    }

    unsafe { RegCloseKey(hkey) };
    names
}

/// Enumerates installed software entries from standard Windows Uninstall registry hives
/// (HKLM WOW6432Node, HKLM 64-bit, HKCU). Zero-admin read-only.
pub fn list_uninstall_entries() -> Vec<UninstallEntry> {
    let roots: &[(HKEY, &str)] = &[
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ];

    let mut entries = Vec::new();
    for &(root, base) in roots {
        for sub in enum_subkeys(root, base) {
            let full = format!(r"{base}\{sub}");
            let Some(display_name) = read_reg_string(root, &full, Some("DisplayName")) else {
                continue;
            };
            let display_name = display_name.trim().to_string();
            if display_name.is_empty() {
                continue;
            }
            let install_location = read_reg_string(root, &full, Some("InstallLocation"))
                .map(|s| s.trim().trim_matches('"').to_string())
                .filter(|s| !s.is_empty());
            let publisher = read_reg_string(root, &full, Some("Publisher"))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let display_version = read_reg_string(root, &full, Some("DisplayVersion"))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            entries.push(UninstallEntry {
                key_name: sub,
                display_name,
                install_location,
                publisher,
                display_version,
            });
        }
    }
    entries
}

/// Returns all fixed local drive roots (e.g., `C:\`, `D:\`, `F:\`) without probing
/// removable, optical, or disconnected network drives.
pub fn fixed_drive_roots() -> Vec<PathBuf> {
    let mask = unsafe { GetLogicalDrives() };
    let mut roots = Vec::new();
    for bit in 0..26u32 {
        if (mask & (1 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        let root_str = format!("{letter}:\\");
        let wide = to_wide(&root_str);
        if unsafe { GetDriveTypeW(wide.as_ptr()) } == DRIVE_FIXED {
            roots.push(PathBuf::from(root_str));
        }
    }
    roots
}

/// Expands simple `%VAR%` environment placeholders commonly found in `REG_EXPAND_SZ` values.
fn expand_env_vars(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var_name = &after[..end];
            if !var_name.is_empty() {
                if let Ok(val) = std::env::var(var_name) {
                    out.push_str(&val);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(&after[..=end]);
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Returns deduplicated Desktop directories (handles OneDrive-redirected Desktops,
/// standard `%USERPROFILE%\Desktop`, and `%PUBLIC%\Desktop`).
pub fn user_desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !p.is_dir() {
            return;
        }
        let norm = p.to_string_lossy().to_ascii_lowercase();
        if !dirs
            .iter()
            .any(|d: &PathBuf| d.to_string_lossy().to_ascii_lowercase() == norm)
        {
            dirs.push(p);
        }
    };

    if let Some(shell_desktop) = read_reg_string(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
        Some("Desktop"),
    ) {
        push_unique(PathBuf::from(expand_env_vars(&shell_desktop)));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        push_unique(PathBuf::from(profile).join("Desktop"));
    }
    if let Some(public) = std::env::var_os("PUBLIC") {
        push_unique(PathBuf::from(public).join("Desktop"));
    }
    dirs
}

pub fn read_hklm_uninstall_version(display_name_substr: &str) -> Option<String> {
    let lower = display_name_substr.to_ascii_lowercase();
    list_uninstall_entries()
        .into_iter()
        .find(|e| e.display_name.to_ascii_lowercase().contains(&lower))
        .and_then(|e| e.display_version.or(e.install_location))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_exe_from_quoted_and_unquoted_commands() {
        assert_eq!(
            parse_exe_from_command(r#""C:\Program Files\App\launcher.exe" "%1""#).as_deref(),
            Some(r"C:\Program Files\App\launcher.exe")
        );
        assert_eq!(
            parse_exe_from_command(r"C:\App\launcher.exe %1").as_deref(),
            Some(r"C:\App\launcher.exe")
        );
    }

    #[test]
    fn expands_known_env_var() {
        std::env::set_var("GAMEAUTH_TEST_VAR", r"C:\Users\Demo");
        assert_eq!(
            expand_env_vars(r"%GAMEAUTH_TEST_VAR%\Desktop"),
            r"C:\Users\Demo\Desktop"
        );
    }
}
