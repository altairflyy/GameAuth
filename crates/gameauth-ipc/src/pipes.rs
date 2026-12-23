use std::fs;

/// Lists live Windows named pipes matching any of the given case-insensitive substrings.
/// Strictly read-only directory enumeration of `\\.\pipe\`.
pub fn list_pipes_matching(patterns: &[&str]) -> Vec<String> {
    let Ok(entries) = fs::read_dir(r"\\.\pipe\") else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if patterns.iter().any(|p| lower.contains(&p.to_ascii_lowercase())) {
            matches.push(name);
        }
    }
    matches.sort();
    matches
}

pub fn ubisoft_ipc_pipes() -> Vec<String> {
    list_pipes_matching(&["uplay", "upc_api"])
}

pub fn anticheat_pipes() -> Vec<String> {
    list_pipes_matching(&["battleye", "easyanticheat", "eaanticheat", "sentinel"])
}
