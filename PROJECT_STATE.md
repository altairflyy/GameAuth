# PROJECT_STATE.md — Verified Project State

Last updated: 2026-12-23

## Environment (Verified)
- OS: Windows (`x86_64`)
- Toolchain: `rustc 1.100.1`, `cargo 1.100.1` (`stable-x86_64-pc-windows-msvc`), VS 2022/2026 BuildTools
- Steam: Installed at `C:\Program Files (x86)\Steam` (libraries on `C:`, `D:`, `F:`) — 25 installed apps detected

## Installed Platforms (Verified)
| Platform | Version / Path | Tech Stack (Verified from disk) | Status |
| --- | --- | --- | --- |
| Ubisoft Connect | `175.4.13459` (`C:\Program Files (x86)\Ubisoft\Ubisoft Game Launcher`) | Custom C++ (`upc.exe`) + CEF (`UplayWebCore.exe`, `libcef.dll`) | Active & running (R6 Siege live snapshot captured) |
| Epic Games Launcher | `0.139.0` (`%LOCALAPPDATA%\Epic Games\Launcher`) | **Rust + Tauri + WebView2** (`libcef=False` in main exe) + CEF only in `Overlay\` | Installed; **Fortnite** & **Rocket League** installed in `C:\Program Files\Epic Games\` |
| Battle.net | `Battle.net.18141` (`C:\Program Files (x86)\Battle.net`) + `Agent.exe` (9886/9922) | Qt5 (C++) + CEF (`libcef.dll`) + `Agent.exe` local HTTP daemon | Installed, `Diablo IV` installed on `F:\Battle.net\Diablo IV` |
| EA Desktop | `13.827.0.6340-1794342572` (`C:\Program Files\Electronic Arts\EA Desktop`) | Qt5 (C++) + CEF (`libcef.dll`) + `EABackgroundService.exe` + `EALocalHostSvc.exe` | Binaries on disk, **no uninstall entry & `link2ea://` NOT registered** |

## Priority Games Local Presence
- **Rainbow Six Siege**: Installed (`D:\SteamLibrary\steamapps\common\Tom Clancy's Rainbow Six Siege`, Steam `359550`, Uplay `1843`). **Running during initial inspection.**
- **Fortnite**: **Installed** (`C:\Program Files\Epic Games\Fortnite`, `fn:4fe75bbc5a674f4f9b356b5c90567da5:Fortnite`, `EasyAntiCheat_EOS`).
- **Rocket League**: **Installed** (`C:\Program Files\Epic Games\rocketleague`, `9773aa1aa54f4f7b80e44bef04986cea:530145df28a24424923f5828cc9031a1:Sugar`, **`RocketLeague_EAC.exe` / EasyAntiCheat_EOS**).
- **Battlefield 6**: NOT installed on disk.
- **Call of Duty: Modern Warfare 4**: NOT installed on disk.
- *(Extra local test target)* **Diablo IV**: Installed (`F:\Battle.net\Diablo IV`).

## Live Baseline Snapshot (Read-Only, R6 Siege Running)
- `upc.exe` (1): `160.0 MB` Private, `260.4 MB` WS, `57` threads
- `UbisoftGameLauncher.exe` (1): `14.6 MB` Private, `43.6 MB` WS, `6` threads
- `UplayWebCore.exe` (10): `484.4 MB` Private, `791.2 MB` WS, `256` threads
- **Total Ubisoft Connect overhead (excl. game & BE)**: **`659.0 MB` Private / `1,095.2 MB` WS / `319` threads** (`73.5%` Private is CEF)

## Next Milestones
1. *(Done)* `.agents/skills/` definitions (7 skills).
2. *(Done)* Rust workspace (`gameauth-core`, `gameauth-ipc`, `gameauth-providers`, `gameauth-cli`) compiled cleanly (`gameauth.exe` + windowless `gameauthw.exe`, `1.2 MB` Private RAM, 23/23 tests passing, 0 forbidden APIs).
3. *(Done)* Native WinHTTP Epic OAuth (`gameauth auth epic` / `auth status`, DPAPI vault `epic_oauth_session`, auto-refresh, in-memory exchange code).
4. *(Done)* **Rocket League Strategy B verified live** (0 `EpicGamesLauncher.exe`, EAC `301`, `EOS_Success`, `LS_LoggedIn`, `PsyNet Error 'None'`, **-732.8 MB Private** vs EGL v0.139).
5. *(Done)* **Fortnite Strategy B bootstrap verified live** (0 `EpicGamesLauncher.exe`, `FortniteBootstrapper` -> `FortniteLauncher` -> `EAC_EOS` `301` -> `FortniteClient-Win64-Shipping.exe`).
6. *(Done)* **Ubisoft Connect Strategy C cold-start verified** (`settings.yaml` optimized w/ `.gameauth.bak`; `prune-cef` dropped overhead `644.9 MB -> 204.9 MB` Private / 8/8 IPC pipes intact / zero respawn storm).
7. *(Done)* Battle.net `GameLaunchWindowBehavior = "2"` applied w/ `.gameauth.bak` (idle baseline `388.0 MB` Private captured; Diablo IV test deferred by user).
8. *(Done)* **Epic universal HKCU URI hook active** (`gameauth hook epic --enable`, zero-admin, reversible via `uri_hooks.json`): original untouched `.url` Desktop icons work transparently for all current and future Epic games (`Rocket League` verified live via `.url` click!). **Ubisoft `uplay://` hook MUST stay disabled** (`UplayService.exe` validates `uplay://` in `RegistryUtils.cpp:214` and exits with code `1` if overridden).
9. *(Next)* User gameplay validation: R6 Siege active match/invites with `prune-cef`, Fortnite lobby/matchmaking, Rocket League prolonged online match.
