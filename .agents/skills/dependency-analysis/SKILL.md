---
name: dependency-analysis
description: Map runtime process trees, IPC named pipes, anti-cheat services, and update-only components for a gaming platform without disrupting active sessions.
---
# Dependency Analysis Skill

## Rules
- Always start read-only (`gameauth.exe audit <platform>` or `Win32_Process`).
- Never mark a process superfluous just because CPU is idle during a short sample.
- Identify anti-cheat processes/services first and confirm they are protected in `gameauth_core::process::is_protected_process`.
- Enumerate `\\.\pipe\` matches for IPC channels required during game runtime.
- Classify every child process as: `CoreBackend`, `AntiCheat`, `FrontendCEF`, `FrontendWebView`, `Overlay`, `CrashReporter`, or `UpdateOnly`.
