# TASKS.md — Incremental Backlog

## Completed
- [x] Inspect Windows toolchain (`rustc 1.100.1`, MSVC BuildTools)
- [x] Inventory installed platforms, versions, services, URI handlers, and games across `C:`, `D:`, `F:`
- [x] Verify actual tech stacks from installed binaries (zero Electron — Ubisoft=C++ + CEF, Epic v0.139=Rust+Tauri+WebView2, Battle.net=Qt5+CEF+Agent, EA=Qt5+CEF+Services)
- [x] Capture live read-only Ubisoft Connect + Rainbow Six Siege memory/thread/pipe baseline
- [x] Evaluate open-source references and licenses (`legendary`, `Heroic`, `RocketLeagueLauncher`, `Slipstream`, `Playnite`, `bnetlauncher`, `Battle.Net-Installer`)
- [x] Create root documentation (`AGENTS.md`, `ARCHITECTURE.md`, `PROJECT_STATE.md`, `COMPATIBILITY.md`, `BENCHMARKS.md`, `RESEARCH.md`, `TASKS.md`)

## In Progress
*(None — core implementation, tests, release build, live read-only audits, and security audit complete.)*

## Completed (Implementation & Live Validation)
- [x] Create 7 project skills under `.agents/skills/`
- [x] Implement Rust workspace (`gameauth-core`, `gameauth-ipc`, `gameauth-providers`, `gameauth-cli`)
- [x] Implement native WinHTTP Epic OAuth (`epic_auth.rs`), `auth status` / `auth epic`, dynamic `EasyAntiCheat/Settings.json` parsing, and Strategy B direct launch with automatic fallback
- [x] Unit tests (19/19 passing: backup/restore, redaction, DPAPI roundtrip, VDF/ACF parsing, Strategy A-D selection, anti-cheat guard, YAML/JSON config optimizers, Epic arg/auth/base64/URL/EAC tests)
- [x] Release build (`681.0 KB`, `1.2 MB` Private RAM), static security audit (`0` forbidden APIs), redacted JSONL log audit (`0` secret hits)
- [x] Live Epic Games Launcher v0.139 baseline (`9 procs / 734.0 MB Private / 309 threads`) & Strategy B verification: **Rocket League** (`EOS_Success`, `LS_LoggedIn`, `PsyNet Error 'None'`, EAC `301`, 0 EGL) & **Fortnite** (`FortniteBootstrapper` -> `EAC_EOS` `301` -> `Shipping`, 0 EGL)
- [x] Live Ubisoft Connect Strategy C cold-start (`optimize ubisoft --apply` w/ `.gameauth.bak`, `-uplay_silent` `416.3 MB` Private, `--mode prune-cef` `204.9 MB` Private / 8/8 IPC pipes / zero respawn storm) & Steam launch options dry-run
- [x] Implement universal per-user HKCU URI hooks (`gameauth hook`, `gameauth handle-uri`, windowless `gameauthw.exe`, generic recursive `EasyAntiCheat/Settings.json` discovery for future Epic games, reversible `uri_hooks.json` backup)
- [x] Implement 1-click `gameauth sync-steam [--apply|--restore]` (`steam.rs` section-aware VDF patcher + `steam_sync.rs` graceful `-shutdown` / backup / restart + Desktop `GameAuth Sync Steam.lnk`)
- [x] Unit tests (23/23 passing) and release build (`gameauth.exe`, `gameauthw.exe`)
- [x] Battle.net `optimize battlenet --apply` w/ `.gameauth.bak` & idle baseline (`388.0 MB` Private)
- [x] Generalize install & game discovery across arbitrary drives/registries/OneDrive Desktops (Steam, Ubisoft, Epic, Battle.net, EA)
- [x] Harden `gameauthw.exe` (wait & exit code propagation), `backup.rs` (PID-scoped atomic temp writes + backup purge), `hooks.rs` (hard-block unsafe `uplay://` hook by default), and `steam.rs` (preserve user `LaunchOptions` + surgical strip fallback)
- [x] Implement 1-click `gameauth setup`, `gameauth restore-all --purge`, interactive Explorer menu (`GetConsoleProcessList`), `GameAuth-Setup.cmd`, `GameAuth-Restore-Uninstall.cmd`, `scripts/package-release.ps1`, GitHub CI/Release workflows, `README.md`, `LICENSE`, `.gitignore`

## Pending (Gameplay Validation / Future Installs)
- [ ] Active gameplay/matchmaking/invites verification: R6 Siege (`--mode prune-cef`), Rocket League prolonged online match, Fortnite lobby/matchmaking
- [ ] Optional: follow real game child executable (`Settings.json:executable`) in `gameauth-cli` when `wait_for_game_process_exit` is `false` (Rocket League)
- [ ] Optional: restore or validate Battle.net `Diablo IV` live launch (`--exec="launch Fen"`)
- [ ] Install & validate `Battlefield 6` and `Call of Duty: Modern Warfare 4` when available
