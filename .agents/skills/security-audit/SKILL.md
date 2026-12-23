---
name: security-audit
description: Perform a focused security audit of GameAuth covering DPAPI vault, log redaction, process termination guards, anti-cheat boundaries, and config backups.
---
# Security Audit Skill

## Checklist
1. Grep codebase for forbidden APIs: `WriteProcessMemory`, `CreateRemoteThread`, `SetWindowsHookEx`, `VirtualAllocEx`, `OpenProcess.*PROCESS_ALL_ACCESS`.
2. Confirm `gameauth_core::vault` uses Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`) with `CRYPTPROTECT_UI_FORBIDDEN`.
3. Confirm `is_protected_process` guards all anti-cheat and critical system/Steam processes before any terminate call.
4. Confirm secret redaction masks Bearer tokens, `-AUTH_PASSWORD=...`, `exchangeCode`, `password`, `token`, `cookie`, and hex/base64 credentials.
5. Confirm all launcher config edits write `.gameauth.bak` once and never overwrite existing backups.
