# ARCHITECTURE.md — GameAuth Runtime Architecture

## Design Goals
- **Native Windows Rust (`x86_64-pc-windows-msvc`)**, zero Electron/CEF/WebView2.
- **Event-driven, zero aggressive polling** — Wait handles (`WaitForSingleObject`) and on-demand snapshots only.
- **No permanent elevated service** — runs in normal user context as a transparent Steam launch wrapper (`gameauth.exe launch <id> -- %command%`) or desktop shortcut target.
- **Zero-trust secret handling** — Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`) + automatic log redaction.

## Workspace Layout
```text
Cargo.toml
crates/
  gameauth-core/        # Types, Strategy A-D, CompatibilityEngine, Vault (DPAPI),
                        # Diagnostics (JSONL + redaction), ResourceMonitor,
                        # ProcessManager (tree, graceful close, anti-cheat guard)
  gameauth-ipc/         # Named pipe probe, Steam VDF/ACF parser, URI registry check,
                        # Windows Service status query, Agent.exe localhost probe
  gameauth-providers/   # ProviderAdapter trait + Ubisoft, Epic, Battle.net, EA adapters
  gameauth-cli/         # Native CLI & transparent Steam wrapper (`gameauth.exe`)
```

## Core Components Mapping
| Prompt Component | Implementation |
| --- | --- |
| Runtime Core | `gameauth-cli` orchestrator + `gameauth-core::runtime` |
| Authentication Manager | `gameauth-core::auth` + provider auth flows |
| Secure Credential Vault | `gameauth-core::vault` (Windows DPAPI, `LocalAppData\GameAuth\vault\`) |
| Entitlement Manager | Delegated to authentic provider APIs / official backends |
| Provider Adapters | `gameauth-providers::{ubisoft, epic, battlenet, ea}` |
| IPC Manager | `gameauth-ipc::{pipes, service, agent}` |
| Process Lifecycle Manager | `gameauth-core::process` (Toolhelp32 snapshot, `WM_CLOSE`, WaitHandle, anti-cheat blocklist) |
| Dependency Analyzer | `gameauth-core::deps` (parent-child tree + CEF/WebView/Qt classification) |
| Game Detection Engine | `gameauth-ipc::steam` + provider manifest scanners |
| Steam Integration | `gameauth.exe launch <appid> -- %command%` + non-Steam shortcut helper |
| Compatibility Engine | `gameauth-core::compat` (Strategy A/B/C/D selector + profiles) |
| Fallback Manager | `gameauth-core::fallback` (automatic restore to native launch on error) |
| Resource Monitor | `gameauth-core::metrics` (PrivateUsage, WorkingSet, threads, CPU time) |
| Diagnostics Engine | `gameauth-core::diag` (JSONL rotating log with regex secret redaction) |

## Lifecycle Flow (Steam Launch Wrapper)
1. Steam executes `gameauth.exe launch <appid|game> -- <original command>`.
2. `GameDetectionEngine` & `CompatibilityEngine` select Strategy (`A`, `B`, `C`, or `D`) and load profile.
3. Anti-cheat guard registers protected process/service names (never touched or killed).
4. Provider adapter prepares minimal backend session (e.g., `-uplay_silent -uplay_steam_mode`, Epic exchange code, Battle.net `--exec`, EA service check).
5. Original game command executes preserving Steam environment variables (`SteamAppId`, `SteamGameId`, handles).
6. Event-driven wait monitors the game process tree (no tight loop).
7. Optional Strategy C post-launch CEF pruning runs *only* when explicitly enabled and after verifying required IPC pipes exist.
8. On game exit, owned non-essential child processes spawned by GameAuth are closed gracefully; original Steam/anti-cheat services are untouched.
9. Structured metrics & session events are written to redacted JSONL logs.
10. On any adapter/launch failure, `FallbackManager` transparently executes the original native launch command and records the reason.

## Safety Invariants
- Protected anti-cheat processes/services are hardcoded in a read-only allowlist guard (`is_protected_process`).
- No `OpenProcess` with `PROCESS_VM_WRITE` or `CreateRemoteThread` anywhere in the codebase.
- `WorkingSet` of multiple processes is tracked separately; private bytes (`PrivateUsage`) is the primary non-double-counted metric.
- Backup files (`*.gameauth.bak`) are never overwritten once created until explicitly restored.
