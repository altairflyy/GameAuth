---
name: platform-analysis
description: Inspect a Windows gaming launcher's actual tech stack, binaries, Windows services, URI handlers, config files, and process layout before designing or modifying a GameAuth provider adapter.
---
# Platform Analysis Skill

## Steps
1. Locate install root, version folder, and uninstall registry entry (read-only).
2. Check actual rendering/backend markers (`libcef.dll`, `Qt5*/Qt6*`, `WebView2`, `tauri`, `rustc`, `app.asar`, `EOSSDK`). Never assume Electron.
3. List related Windows services (`Get-Service`) and URI handlers (`HKCR\<proto>\shell\open\command`).
4. Inspect non-secret config keys (never log tokens/emails/passwords).
5. Record verified findings in `RESEARCH.md` and `PROJECT_STATE.md`, distinguishing verified facts from assumptions.
