use gameauth_core::{DetectedGame, Platform};
use std::fs;
use std::path::{Path, PathBuf};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

/// Finds Steam root directory on Windows (Registry first, then common defaults).
pub fn find_steam_root() -> Option<PathBuf> {
    if let Some(from_hkcu) = crate::registry::read_reg_string(
        HKEY_CURRENT_USER,
        r"Software\Valve\Steam",
        Some("SteamPath"),
    ) {
        let p = PathBuf::from(from_hkcu.replace('/', "\\"));
        if p.join("steam.exe").exists() {
            return Some(p);
        }
    }
    if let Some(from_hklm) = crate::registry::read_reg_string(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Valve\Steam",
        Some("InstallPath"),
    ) {
        let p = PathBuf::from(from_hklm);
        if p.join("steam.exe").exists() {
            return Some(p);
        }
    }
    for candidate in [
        r"C:\Program Files (x86)\Steam",
        r"C:\Program Files\Steam",
    ] {
        let p = PathBuf::from(candidate);
        if p.join("steam.exe").exists() {
            return Some(p);
        }
    }
    None
}

/// Parses `libraryfolders.vdf` to collect all Steam library roots.
pub fn parse_library_folders(vdf: &str) -> Vec<PathBuf> {
    let mut libs = Vec::new();
    for line in vdf.lines() {
        let pairs = extract_quoted_tokens(line);
        if pairs.len() == 2 && pairs[0].eq_ignore_ascii_case("path") {
            let unescaped = pairs[1].replace("\\\\", "\\");
            libs.push(PathBuf::from(unescaped));
        }
    }
    libs
}

/// Parses a single Steam `appmanifest_<id>.acf` file into `(appid, name, installdir)`.
pub fn parse_app_manifest(acf: &str) -> Option<(String, String, String)> {
    let mut appid = None;
    let mut name = None;
    let mut installdir = None;
    for line in acf.lines() {
        let pairs = extract_quoted_tokens(line);
        if pairs.len() == 2 {
            match pairs[0].as_str() {
                "appid" if appid.is_none() => appid = Some(pairs[1].clone()),
                "name" if name.is_none() => name = Some(pairs[1].clone()),
                "installdir" if installdir.is_none() => installdir = Some(pairs[1].clone()),
                _ => {}
            }
        }
    }
    Some((appid?, name?, installdir?))
}

fn extract_quoted_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut buf = String::new();
            while let Some(nc) = chars.next() {
                if nc == '\\' {
                    if let Some(esc) = chars.next() {
                        buf.push(esc);
                    }
                } else if nc == '"' {
                    break;
                } else {
                    buf.push(nc);
                }
            }
            tokens.push(buf);
        }
    }
    tokens
}

/// Scans all Steam libraries and classifies secondary launcher & anti-cheat dependencies.
pub fn scan_steam_games() -> Vec<DetectedGame> {
    let Some(root) = find_steam_root() else {
        return Vec::new();
    };
    let vdf_path = root.join("steamapps").join("libraryfolders.vdf");
    let mut libraries = vec![root.clone()];
    if let Ok(vdf) = fs::read_to_string(&vdf_path) {
        for lib in parse_library_folders(&vdf) {
            if !libraries
                .iter()
                .any(|existing| existing.to_string_lossy().eq_ignore_ascii_case(&lib.to_string_lossy()))
            {
                libraries.push(lib);
            }
        }
    }

    let mut games = Vec::new();
    for lib in libraries {
        let steamapps = lib.join("steamapps");
        let Ok(entries) = fs::read_dir(&steamapps) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !(fname.starts_with("appmanifest_") && fname.ends_with(".acf")) {
                continue;
            }
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let Some((appid, name, installdir)) = parse_app_manifest(&content) else {
                continue;
            };
            if appid == "228980" {
                continue; // Steamworks Common Redistributables
            }
            let full_dir = steamapps.join("common").join(&installdir);
            let (secondary, provider_app_id, anti_cheats, is_priority) =
                classify_steam_game(&appid, &name, &full_dir);

            games.push(DetectedGame {
                id: format!("steam:{appid}"),
                name,
                primary_platform: Platform::Steam,
                secondary_platform: secondary,
                steam_appid: Some(appid),
                provider_app_id,
                install_dir: full_dir,
                anti_cheats,
                is_priority,
            });
        }
    }
    games.sort_by(|a, b| a.name.cmp(&b.name));
    games
}

fn has_ubisoft_markers(install_dir: &Path) -> bool {
    let direct_markers = [
        "UbisoftConnectInstaller.exe",
        "UplayInstaller.exe",
        "uplay_install.state",
        "uplay_r1_loader64.dll",
        "uplay_r2_loader64.dll",
        "upc_r2_loader64.dll",
        "upc_r1_loader64.dll",
        "uplay_r1_loader.dll",
    ];
    if direct_markers.iter().any(|m| install_dir.join(m).exists()) {
        return true;
    }
    let nested_markers = [
        r"Support\GameLauncher\UbisoftConnectInstaller.exe",
        r"Support\GameLauncher\UplayInstaller.exe",
        r"bin\uplay_r1_loader64.dll",
        r"bin\upc_r2_loader64.dll",
    ];
    nested_markers.iter().any(|m| install_dir.join(m).exists())
}

fn has_ea_markers(install_dir: &Path) -> bool {
    install_dir.join("EAAntiCheat").exists()
        || install_dir.join("EAAntiCheat.GameServiceLauncher.exe").exists()
        || install_dir.join("Link2EA.exe").exists()
        || install_dir.join(r"__Installer\Origin").is_dir()
        || install_dir.join(r"__Installer\EADesktop").is_dir()
}

fn classify_steam_game(
    appid: &str,
    name: &str,
    install_dir: &Path,
) -> (Option<Platform>, Option<String>, Vec<String>, bool) {
    let lower = name.to_ascii_lowercase();
    let mut anti_cheats = Vec::new();
    let mut secondary = None;
    let mut provider_id = None;
    let mut priority = false;

    if appid == "359550" || lower.contains("rainbow six siege") {
        secondary = Some(Platform::Ubisoft);
        provider_id = Some("1843".to_string());
        anti_cheats.push("BattlEye".to_string());
        anti_cheats.push("Ubisoft Sentinel".to_string());
        priority = true;
    } else if lower.contains("battlefield 6") || lower.contains("battlefield™ 6") {
        secondary = Some(Platform::Ea);
        anti_cheats.push("EA Javelin".to_string());
        priority = true;
    } else if lower.contains("call of duty") {
        anti_cheats.push("Ricochet".to_string());
        priority = true;
    } else if has_ubisoft_markers(install_dir) {
        secondary = Some(Platform::Ubisoft);
    } else if has_ea_markers(install_dir) {
        secondary = Some(Platform::Ea);
        if install_dir.join("EAAntiCheat").exists()
            || install_dir.join("EAAntiCheat.GameServiceLauncher.exe").exists()
        {
            anti_cheats.push("EA Javelin".to_string());
        }
    }

    if install_dir.join("BattlEye").exists() && !anti_cheats.iter().any(|a| a == "BattlEye") {
        anti_cheats.push("BattlEye".to_string());
    }
    if install_dir.join("EasyAntiCheat").exists()
        && !anti_cheats.iter().any(|a| a == "EasyAntiCheat")
    {
        anti_cheats.push("EasyAntiCheat".to_string());
    }

    (secondary, provider_id, anti_cheats, priority)
}

/// Finds all Steam `userdata\<id>\config\localconfig.vdf` files.
pub fn find_localconfig_vdfs() -> Vec<PathBuf> {
    let Some(root) = find_steam_root() else {
        return Vec::new();
    };
    let userdata = root.join("userdata");
    let Ok(entries) = fs::read_dir(userdata) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let cfg = entry.path().join("config").join("localconfig.vdf");
        if cfg.is_file() {
            out.push(cfg);
        }
    }
    out.sort();
    out
}

/// Escapes backslashes and double quotes for Valve KeyValues/VDF string values.
pub fn escape_vdf_value(val: &str) -> String {
    let mut out = String::with_capacity(val.len() + 8);
    for c in val.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out
}

/// Returns true if a Steam `LaunchOptions` string was generated by GameAuth.
pub fn is_gameauth_launch_option(opt: &str) -> bool {
    let lower = opt.to_ascii_lowercase();
    (lower.contains("gameauthw.exe") || lower.contains("gameauth.exe"))
        && lower.contains("-- %command%")
}

/// If `existing` contains user flags before GameAuth was applied, preserves them after `%command%`.
/// If `existing` already wraps with GameAuth, preserves any trailing user flags after `-- %command%`.
fn merge_launch_option(desired_base: &str, existing: &str) -> String {
    let trimmed = existing.trim();
    if trimmed.is_empty() {
        return desired_base.to_string();
    }
    if is_gameauth_launch_option(trimmed) {
        if let Some((_, trailing)) = trimmed.split_once("-- %command%") {
            let extra = trailing.trim();
            if !extra.is_empty() {
                return format!("{desired_base} {extra}");
            }
        }
        return desired_base.to_string();
    }
    // Preserve custom user launch options (e.g., `-dx12 -novid`) cleanly after `%command%`.
    if trimmed.contains("%command%") {
        // User already uses another wrapper around %command%; don't double-wrap %command%.
        return desired_base.to_string();
    }
    format!("{desired_base} {trimmed}")
}

/// Strips a GameAuth wrapper prefix from a Steam `LaunchOptions` string, restoring any
/// original trailing user flags (or empty string if none).
pub fn strip_gameauth_wrapper_from_option(opt: &str) -> Option<String> {
    if !is_gameauth_launch_option(opt) {
        return None;
    }
    let (_, trailing) = opt.split_once("-- %command%")?;
    Some(trailing.trim().to_string())
}

/// Safely updates or inserts `"LaunchOptions"` inside `Software\Valve\Steam\apps\<appid>`
/// blocks ONLY (never touches `controller_config` or other sections).
/// Preserves existing user launch flags, CRLF/LF line endings, and indentation.
/// Returns `(updated_text, changes_count)`.
pub fn patch_localconfig_launch_options(
    vdf: &str,
    app_options: &[(String, String)],
) -> (String, usize) {
    let newline = if vdf.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_nl = vdf.ends_with('\n');

    let mut stack: Vec<String> = Vec::new();
    let mut pending_key: Option<String> = None;
    let mut out: Vec<String> = Vec::new();
    let mut changes: usize = 0;

    // Active target app state (only when inside Software/Valve/Steam/apps/<target_appid>)
    let mut active_target_raw: Option<String> = None;
    let mut active_target_depth: usize = 0;
    let mut active_has_launch_options = false;
    let mut active_child_indent = String::new();

    let is_apps_parent = |st: &[String]| -> bool {
        st.len() >= 4
            && st[st.len() - 4].eq_ignore_ascii_case("Software")
            && st[st.len() - 3].eq_ignore_ascii_case("Valve")
            && st[st.len() - 2].eq_ignore_ascii_case("Steam")
            && st[st.len() - 1].eq_ignore_ascii_case("apps")
    };

    for line in vdf.lines() {
        let trimmed = line.trim();

        if trimmed == "{" {
            let key = pending_key.take().unwrap_or_default();
            if active_target_raw.is_none() && is_apps_parent(&stack) {
                if let Some((_, opt)) = app_options.iter().find(|(id, _)| id == &key) {
                    active_target_raw = Some(opt.clone());
                    active_target_depth = stack.len() + 1;
                    active_has_launch_options = false;
                    let leading_ws = &line[..line.len() - line.trim_start().len()];
                    active_child_indent = format!("{leading_ws}\t");
                }
            }
            stack.push(key);
            out.push(line.to_string());
            continue;
        }

        if trimmed == "}" {
            if active_target_raw.is_some() && stack.len() == active_target_depth {
                if !active_has_launch_options {
                    if let Some(ref raw_opt) = active_target_raw {
                        let escaped = escape_vdf_value(raw_opt);
                        out.push(format!(
                            "{}\"LaunchOptions\"\t\t\"{escaped}\"",
                            active_child_indent
                        ));
                        changes += 1;
                    }
                }
                active_target_raw = None;
                active_target_depth = 0;
                active_has_launch_options = false;
            }
            stack.pop();
            pending_key = None;
            out.push(line.to_string());
            continue;
        }

        let tokens = extract_quoted_tokens(line);
        if tokens.len() == 1 {
            pending_key = Some(tokens[0].clone());
            out.push(line.to_string());
            continue;
        }

        if tokens.len() == 2
            && active_target_raw.is_some()
            && stack.len() == active_target_depth
            && tokens[0].eq_ignore_ascii_case("LaunchOptions")
        {
            active_has_launch_options = true;
            let leading_ws = &line[..line.len() - line.trim_start().len()];
            if let Some(ref desired_base) = active_target_raw {
                let merged = merge_launch_option(desired_base, &tokens[1]);
                if tokens[1] != merged {
                    let escaped = escape_vdf_value(&merged);
                    out.push(format!("{leading_ws}\"LaunchOptions\"\t\t\"{escaped}\""));
                    changes += 1;
                    continue;
                }
            }
        }

        out.push(line.to_string());
    }

    let mut result = out.join(newline);
    if trailing_nl {
        result.push_str(newline);
    }
    (result, changes)
}

/// Surgically removes GameAuth wrapper prefixes from any `LaunchOptions` inside
/// `Software\Valve\Steam\apps\*` (used as fallback during restore if `.gameauth.bak` is absent).
pub fn strip_gameauth_launch_options(vdf: &str) -> (String, usize) {
    let newline = if vdf.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_nl = vdf.ends_with('\n');

    let mut stack: Vec<String> = Vec::new();
    let mut pending_key: Option<String> = None;
    let mut out: Vec<String> = Vec::new();
    let mut changes: usize = 0;

    let is_inside_apps_entry = |st: &[String]| -> bool {
        st.len() >= 5
            && st[st.len() - 5].eq_ignore_ascii_case("Software")
            && st[st.len() - 4].eq_ignore_ascii_case("Valve")
            && st[st.len() - 3].eq_ignore_ascii_case("Steam")
            && st[st.len() - 2].eq_ignore_ascii_case("apps")
    };

    for line in vdf.lines() {
        let trimmed = line.trim();
        if trimmed == "{" {
            stack.push(pending_key.take().unwrap_or_default());
            out.push(line.to_string());
            continue;
        }
        if trimmed == "}" {
            stack.pop();
            pending_key = None;
            out.push(line.to_string());
            continue;
        }

        let tokens = extract_quoted_tokens(line);
        if tokens.len() == 1 {
            pending_key = Some(tokens[0].clone());
            out.push(line.to_string());
            continue;
        }

        if tokens.len() == 2
            && is_inside_apps_entry(&stack)
            && tokens[0].eq_ignore_ascii_case("LaunchOptions")
        {
            if let Some(restored) = strip_gameauth_wrapper_from_option(&tokens[1]) {
                changes += 1;
                if !restored.is_empty() {
                    let leading_ws = &line[..line.len() - line.trim_start().len()];
                    let escaped = escape_vdf_value(&restored);
                    out.push(format!("{leading_ws}\"LaunchOptions\"\t\t\"{escaped}\""));
                }
                continue;
            }
        }

        out.push(line.to_string());
    }

    let mut result = out.join(newline);
    if trailing_nl {
        result.push_str(newline);
    }
    (result, changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_only_steam_apps_launch_options_idempotently() {
        let sample = concat!(
            "\"UserLocalConfigStore\"\n",
            "{\n",
            "\t\"Software\"\n",
            "\t{\n",
            "\t\t\"Valve\"\n",
            "\t\t{\n",
            "\t\t\t\"Steam\"\n",
            "\t\t\t{\n",
            "\t\t\t\t\"apps\"\n",
            "\t\t\t\t{\n",
            "\t\t\t\t\t\"359550\"\n",
            "\t\t\t\t\t{\n",
            "\t\t\t\t\t\t\"LastPlayed\"\t\t\"123\"\n",
            "\t\t\t\t\t}\n",
            "\t\t\t\t}\n",
            "\t\t\t}\n",
            "\t\t}\n",
            "\t}\n",
            "\t\"controller_config\"\n",
            "\t{\n",
            "\t\t\"359550\"\n",
            "\t\t{\n",
            "\t\t\t\"usetime\"\t\t\"17.5\"\n",
            "\t\t}\n",
            "\t}\n",
            "}\n",
        );

        let desired = r#""C:\Tools\gameauthw.exe" launch 359550 --mode prune-cef -- %command%"#;
        let opts = vec![("359550".to_string(), desired.to_string())];

        let (patched, changed) = patch_localconfig_launch_options(sample, &opts);
        assert_eq!(changed, 1);
        assert!(patched.contains(
            "\"LaunchOptions\"\t\t\"\\\"C:\\\\Tools\\\\gameauthw.exe\\\" launch 359550 --mode prune-cef -- %command%\""
        ));
        let cc_idx = patched.find("\"controller_config\"").unwrap();
        assert!(!patched[cc_idx..].contains("LaunchOptions"));

        // Second pass must be strictly idempotent
        let (patched2, changed2) = patch_localconfig_launch_options(&patched, &opts);
        assert_eq!(changed2, 0);
        assert_eq!(patched, patched2);

        // Surgical strip restores original state cleanly
        let (stripped, strip_changes) = strip_gameauth_launch_options(&patched);
        assert_eq!(strip_changes, 1);
        assert!(!stripped.contains("gameauthw.exe"));
    }

    #[test]
    fn preserves_existing_user_launch_flags_and_restores_them() {
        let sample = concat!(
            "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n",
            "\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n\t\t\t\t\t\"359550\"\n",
            "\t\t\t\t\t{\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"-dx12 -novid\"\n\t\t\t\t\t}\n",
            "\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n"
        );
        let desired = r#""C:\Tools\gameauthw.exe" launch 359550 --mode prune-cef -- %command%"#;
        let opts = vec![("359550".to_string(), desired.to_string())];

        let (patched, changed) = patch_localconfig_launch_options(sample, &opts);
        assert_eq!(changed, 1);
        assert!(patched.contains("-- %command% -dx12 -novid"));

        // Idempotent second pass
        let (patched2, changed2) = patch_localconfig_launch_options(&patched, &opts);
        assert_eq!(changed2, 0);
        assert_eq!(patched, patched2);

        // Stripping restores `-dx12 -novid` intact!
        let (stripped, sc) = strip_gameauth_launch_options(&patched);
        assert_eq!(sc, 1);
        assert!(stripped.contains("\"LaunchOptions\"\t\t\"-dx12 -novid\""));
        assert!(!stripped.contains("gameauthw.exe"));
    }

    #[test]
    fn parses_vdf_and_acf() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path" "C:\\Program Files (x86)\\Steam"
    }
    "1"
    {
        "path" "D:\\SteamLibrary"
    }
}
"#;
        let libs = parse_library_folders(vdf);
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[1], PathBuf::from(r"D:\SteamLibrary"));

        let acf = r#"
"AppState"
{
    "appid" "359550"
    "name" "Tom Clancy's Rainbow Six Siege"
    "installdir" "Tom Clancy's Rainbow Six Siege"
}
"#;
        let (id, name, dir) = parse_app_manifest(acf).unwrap();
        assert_eq!(id, "359550");
        assert!(name.contains("Rainbow Six Siege"));
        assert!(dir.contains("Rainbow Six Siege"));
    }
}
