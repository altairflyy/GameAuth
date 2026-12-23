# RESEARCH.md — Technical Research & Open-Source Survey

Last updated: 2026-12-22

## Open-Source References Evaluated
| Repository | Language | License | Role / Relevance | Notes |
| --- | --- | --- | --- | --- |
| `legendary-gl/legendary` | Python | **GPLv3** | Epic Games CLI replacement (OAuth, manifests, `-AUTH_TYPE=exchangecode`) | Architectural reference only (do not copy GPLv3 code into permissive/standalone build without compliance). Active. |
| `Heroic-Games-Launcher/HeroicGamesLauncher` | TypeScript/Electron | **GPLv3** | Frontend wrapping `legendary` & `gogdl` | Confirms `legendary` remains primary Epic backend. Electron UI is what we want to avoid. |
| `HiDefCode/RocketLeagueLauncher` | Python | **The Unlicense** | Lightweight Epic Rocket League launcher without EGL UI | Public domain reference for minimal Epic exchange-code handoff & Steam integration. |
| `jun-eau/Slipstream` | — | Open source | Evolved Rocket League direct launcher inspired by RocketLeagueLauncher | Reference for non-Steam / Steam Deck handoff UX. |
| `JosefNemec/Playnite` | C# (.NET) | **MIT** | Universal game library manager | Reference for game detection & URI/process tracking (NOT used as runtime — Playnite is a UI aggregator). |
| `dafzor/bnetlauncher` (and forks) | C# / .NET | Open source | Battle.net Steam wrapper (`--exec="launch <code>"`) | Shows practical Steam overlay + Battle.net launch handoff pattern. |
| `barncastle/Battle.Net-Installer` | C# (.NET) | Open source | Direct Blizzard `Agent.exe` / TACT installer | Reference for `Agent.exe` local HTTP JSON API (`localhost:1119/1120`, `Agent.dat`). |

## Verified Platform Architecture Findings (2026)

### 1. Ubisoft Connect (`175.4.13459`)
- **Stack**: Native C++ core (`upc.exe`) + CEF (`UplayWebCore.exe`, `libcef.dll`, `chrome_elf.dll`). **Not Electron.**
- **CLI flags (documented/community)**: `-uplay_silent` (tray/minimal start), `-uplay_steam_mode` (Steam integration mode, strips store bloat).
- **URI**: `uplay://launch/<game_id>/0` (R6 Siege Steam/Uplay launch observed: `-upc_uplay_id 1843`, `-upc_arguments` base64-encoded `" -uplay_steam_mode"`).
- **IPC Named Pipes (verified live read-only)**:
  - `\\.\pipe\terminal_1_upc_api_process_ipc_pipe_standard`
  - `\\.\pipe\terminal_1_uplay_api_process_ipc_pipe_`
  - `\\.\pipe\terminal_1_uplay_aux_ipc_pipe_`
  - `\\.\pipe\terminal_1_uplay_crash_reporter_ipc_pipe_`
  - `\\.\pipe\terminal_1_uplay_ipc_pipe_`
  - `\\.\pipe\terminal_1_uplay_overlay_ipc_pipe_`
  - `\\.\pipe\terminal_1_uplay_protocol_ipc_pipe_`
  - `\\.\pipe\terminal_1_uplay_service_ipc_pipe_`
- **Config (`%LOCALAPPDATA%\Ubisoft Game Launcher\settings.yaml`)**: `overlay.enabled`, `spotlight.enabled`, `user.closebehavior`, `notifications.*`, `autoPatching.enabled`.
- **Services**: `UpcElevationService` (Stopped/Manual), `sen_service` (Running/Manual — Ubisoft Sentinel Anti-Cheat), `BEService` (Running/Manual — BattlEye).
- **Key insight**: `upc.exe` is genuinely separable from `UplayWebCore.exe` CEF subprocesses; disabling overlay/spotlight cuts baseline CEF, and opt-in post-launch pruning of `UplayWebCore.exe` targets the remaining ~479 MB Private (must be tested interactively to verify `upc.exe` doesn't respawn or drop multiplayer invites).

### 2. Epic Games Launcher (`0.139.0` Preview, Dec 2026)
- **Stack (VERIFIED from installed binary!)**: **Rust + Tauri + Microsoft Edge WebView2** (`EpicGamesLauncher.exe` contains `tauri`, `rustc`, `WebView2`, `EOSSDK`, and **`libcef=False`**). CEF (`libcef.dll`) is now shipped ONLY inside `Overlay\EOSOverlayRenderer-Win64-Shipping.exe` for the EOS in-game overlay.
- **Launch auth mechanism**: Standard EOS/Epic launch args `-AUTH_LOGIN=unused -AUTH_PASSWORD=<exchange_code> -AUTH_TYPE=exchangecode -epicapp=<AppName> -epicenv=Prod -EpicPortal`.
- **Anti-cheat**: Fortnite requires `EasyAntiCheat_EOS` intact (kernel driver + service). Direct launch without authentic EOS/EAC bootstrap fails.
- **Data paths**: Legacy manifests at `C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests\*.item` are **not created by v0.139.0**. Verified local games live in `C:\Program Files\Epic Games\{Fortnite,rocketleague}` with `.egstore\*.manifest` and full `namespace:catalogItemId:appName` launch IDs present in Desktop `*.url` shortcuts.
- **Anti-cheat (VERIFIED on disk)**: BOTH `Fortnite` (`FortniteClient-Win64-Shipping_EAC_EOS.exe`) and `Rocket League` (`RocketLeague_EAC.exe`) now ship `EasyAntiCheat` binaries. Direct launch must preserve EAC completely; otherwise auto-fallback to `EpicGamesLauncher.exe`.

### 3. Battle.net (`Battle.net.18141` + `Agent.exe` 9886/9922)
- **Stack**: **Qt5 (C++)** (`Qt5Core/Gui/Quick/Widgets/Qml`) + **CEF** (`libcef.dll`) + standalone **`Agent.exe`** (local HTTP JSON API on `127.0.0.1:1119`/`1120`, auth via local session / `Agent.dat`). **Not Electron.**
- **URI / CLI**: `battlenet://`, `Battle.net.exe --uri="..."`, `Battle.net.exe --exec="launch <code>"` (e.g. `codhq`, `Fen`).
- **Config (`%APPDATA%\Battle.net\Battle.net.config`)**: `Client.GameLaunchWindowBehavior` controls exit-on-launch behavior (`2` = exit Battle.net completely in standard Battle.net config; always verify against active build & back up before editing).
- **Services**: `battlenet_helpersvc` (Stopped/Manual).
- **Call of Duty: Modern Warfare 4 (2026) — CRITICAL**: Steam edition is **standalone** (Activision account + Ricochet TPM 2.0/Secure Boot/Azure Attestation). **Battle.net is NOT required at all** for the Steam edition!

### 4. EA App / EA Desktop (`13.827.0.6340-1794342572`)
- **Stack**: **Qt5 (C++)** (`Qt5Core/Quick/WebChannel/WebSockets`, `quantum_qt5.rcc`) + **CEF** (`libcef.dll`) + native services/helpers: `EABackgroundService.exe`, `EALocalHostSvc.exe`, `EASteamAuthHelper.exe`, `EASteamLauncher.exe`, `EASteamProxy.exe`, `EAEgsLauncher.exe`, `Link2EA.exe`, `GetGameToken.exe`. **Not Electron.**
- **URI**: `link2ea://` (NOT currently registered on this PC — EA App appears partially present/unregistered).
- **Anti-cheat**: **EA Javelin Anti-Cheat** (`EAAntiCheatService`, Stopped/Manual; kernel-level, requires Secure Boot).
- **Battlefield 6**: Steam edition requires EA App handshake + Javelin. No documented official headless auth path without `EADesktop.exe` -> Strategy **C/D** with automatic fallback.
