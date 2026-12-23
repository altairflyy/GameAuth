use crate::{GameAuthError, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Returns `<path>.gameauth.bak`.
pub fn backup_path_for(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".gameauth.bak");
    target.with_file_name(name)
}

fn temp_path_for(target: &Path) -> PathBuf {
    let mut name = target
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(format!(".gameauth.{}.tmp", std::process::id()));
    target.with_file_name(name)
}

/// Creates a reversible backup once. Never overwrites an existing `.gameauth.bak`
/// so the user's true original file is always preserved.
pub fn ensure_backup(target: &Path) -> Result<PathBuf> {
    if !target.exists() {
        return Err(GameAuthError::NotFound(target.display().to_string()));
    }
    let bak = backup_path_for(target);
    if !bak.exists() {
        fs::copy(target, &bak)?;
    }
    Ok(bak)
}

/// Restores `<path>` from `<path>.gameauth.bak` if present (keeps backup file intact).
pub fn restore_backup(target: &Path) -> Result<bool> {
    let bak = backup_path_for(target);
    if !bak.exists() {
        return Ok(false);
    }
    fs::copy(&bak, target)?;
    Ok(true)
}

/// Restores `<path>` from `<path>.gameauth.bak` and removes the `.gameauth.bak` file
/// after verified copy (used during complete uninstall / environment cleanup).
pub fn restore_backup_and_remove(target: &Path) -> Result<bool> {
    let bak = backup_path_for(target);
    if !bak.exists() {
        return Ok(false);
    }
    fs::copy(&bak, target)?;
    let _ = fs::remove_file(&bak);
    Ok(true)
}

/// Atomic-ish write via PID-scoped temp file in the same directory + rename.
/// Cleans up temp file on failure so no orphan files are left behind.
pub fn write_text_safe(target: &Path, content: &str) -> Result<()> {
    let tmp = temp_path_for(target);
    if let Err(e) = fs::write(&tmp, content) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    if let Err(e) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_never_overwrites_original_and_restores() {
        let dir = std::env::temp_dir().join(format!("gameauth_bak_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.yaml");

        fs::write(&file, "overlay:\n  enabled: true\n").unwrap();
        let bak = ensure_backup(&file).unwrap();
        assert!(bak.exists());

        write_text_safe(&file, "overlay:\n  enabled: false\n").unwrap();
        // Second ensure_backup must preserve original backup content.
        ensure_backup(&file).unwrap();
        assert!(fs::read_to_string(&bak).unwrap().contains("enabled: true"));

        assert!(restore_backup(&file).unwrap());
        assert!(fs::read_to_string(&file).unwrap().contains("enabled: true"));
        assert!(bak.exists());

        write_text_safe(&file, "overlay:\n  enabled: false\n").unwrap();
        assert!(restore_backup_and_remove(&file).unwrap());
        assert!(fs::read_to_string(&file).unwrap().contains("enabled: true"));
        assert!(!bak.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
