# COMPATIBILITY.md — Compatibility Matrix

Legend:
- `HEADLESS_FULL` — Compatibilità completa senza frontend
- `OFFICIAL_BACKEND` — Compatibilità tramite backend originale (Strategy A)
- `TEMP_BOOTSTRAP` — Compatibilità tramite bootstrap temporaneo / pruning (Strategy C)
- `PARTIAL` — Compatibilità parziale
- `CLIENT_REQUIRED` — Necessità del client originale (Strategy D)
- `NOT_TESTED` — Test non ancora eseguito (gioco non installato o sessione interattiva richiesta)

## Priority Games Matrix

| Game | Platform (Store) | Anti-Cheat | Recommended Strategy | Current Verified Status | Notes |
| --- | --- | --- | --- | --- | --- |
| **Rainbow Six Siege** | Steam (`359550`) + Ubisoft Connect (`1843`) | BattlEye (`BEService`) + Ubisoft Sentinel (`sen_service`) + EAC binaries present | **C (`TEMP_BOOTSTRAP`)** — Steam launch wrapper `gameauthw.exe launch 359550 --mode prune-cef -- %command%` (NO `uplay://` registry hook!) | `TEMP_BOOTSTRAP` *(verified live in-game 2026-12-23: `RainbowSix.exe` running, `BEService=running`, `sen_service=running`, 8/8 pipes intact, Ubisoft overhead **`644.9 -> 216.0 MB` Private / `-66.5%`**, CEF `470.5 -> 57.2 MB` / **`-87.8%`**)* | Never override `HKCU\Software\Classes\uplay` (`UplayService.exe` checks it in `RegistryUtils.cpp:214`). Never pass `-uplay_steam_mode` standalone to `upc.exe`. Use `gameauthw.exe` to hide the console window. |
| **Fortnite** | Epic Games (`fn:4fe75bbc5a674f4f9b356b5c90567da5:Fortnite`) | Easy Anti-Cheat (`EasyAntiCheat_EOS`, `FortniteClient-Win64-Shipping_EAC_EOS.exe`) | **B** (Exchange code direct launch via `FortniteBootstrapper.exe`, EAC intact) → fallback **C/D** | `PARTIAL` *(Strategy B verified without `EpicGamesLauncher.exe`: `FortniteBootstrapper` -> `FortniteLauncher` -> `EAC_EOS` `301` -> `FortniteClient-Win64-Shipping.exe`; full lobby/matchmaking check pending)* | WinHTTP OAuth + DPAPI vault verified. Zero EGL/WebView2 launcher processes spawned. |
| **Rocket League** | Epic Games (`9773aa1aa54f4f7b80e44bef04986cea:530145df28a24424923f5828cc9031a1:Sugar`) | Easy Anti-Cheat (`EasyAntiCheat_EOS`, **`RocketLeague_EAC.exe`**) | **B** (Exchange code direct launch via `RocketLeague_EAC.exe`, EAC intact) → fallback **C/D** | `HEADLESS_FULL` *(Strategy B verified without `EpicGamesLauncher.exe`: EAC `301`, window in `4.5s`, `EOS_Success`, `LS_LoggedIn`, `PsyNet Error 'None'`; prolonged matchmaking pending)* | Saved **~732.8 MB Private** vs Epic Games Launcher v0.139 (`734.0 MB`). Note: `RocketLeague_EAC.exe` exits once game window opens (`wait_for_game_process_exit: false`). |
| **Battlefield 6** | Steam / EA App | EA Javelin Anti-Cheat (`EAAntiCheatService`, Secure Boot) | **C/D** (`EABackgroundService` + `EADesktop.exe` handshake fallback) | `NOT_TESTED` | Game not installed; EA Desktop binaries present (`13.827.0.6340`) but `link2ea://` not registered in HKCR. |
| **Call of Duty: Modern Warfare 4** (Steam) | Steam (Standalone) | Ricochet (TPM 2.0 + Secure Boot + Azure Attestation) | **A (`OFFICIAL_BACKEND`)** — Direct Steam, **zero Battle.net required** | `NOT_TESTED` | Game not installed. Verified: Steam edition does not require Battle.net. |
| **Call of Duty: Modern Warfare 4** (Battle.net) | Battle.net | Ricochet (TPM 2.0 + Secure Boot + Azure Attestation) | **C (`TEMP_BOOTSTRAP`)** — `--exec="launch codhq"` + exit on launch | `NOT_TESTED` | Game not installed. Requires Battle.net account auth handshake. |

## Additional Local Test Targets
| Game | Platform | Recommended Strategy | Current Verified Status | Notes |
| --- | --- | --- | --- | --- |
| **Diablo IV** | Battle.net (`F:\Battle.net\Diablo IV`) | **C (`TEMP_BOOTSTRAP`)** — `--exec="launch Fen"` + optional close-on-launch | `NOT_TESTED` | Detected on disk; ready for interactive login/launch test with user consent. |

## Test Checklist (Per Game)
- [ ] Cold start
- [ ] Subsequent starts
- [ ] Initial login / 2FA
- [ ] Session renewal
- [ ] Token expiration handling
- [ ] Multiplayer / matchmaking
- [ ] Prolonged session stability
- [ ] Close & reopen
- [ ] Game updates via original launcher
- [ ] Temporary network loss
- [ ] PC reboot
- [ ] Absence of superfluous GUI processes
- [ ] Clean restore / fallback to native launch
