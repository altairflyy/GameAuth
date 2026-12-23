# GameAuth — Universal Headless Gaming Runtime (Windows)

**GameAuth** is a tiny native Windows Rust runtime (`~1.2 MB` Private RAM, zero Electron/CEF/WebView2) that eliminates or drastically shrinks heavyweight third-party launcher frontends while preserving **100% genuine authentication, 2FA, licenses, DRM, cloud saves, multiplayer, Steam integration, and anti-cheat**.

> **Not another game launcher.** GameAuth adds no library UI and does not replace Steam. It stays invisible behind your normal Desktop shortcuts and Steam Play buttons.

---

## Verified Resource Savings

Measured on Windows 11 x64 using exclusive **Private Bytes** (`PrivatePageCount`, never double-counting shared Working Set — see [BENCHMARKS.md](BENCHMARKS.md)):

| Platform / Game | Official Launcher Overhead | With GameAuth | Delta | Anti-Cheat & Integrity |
| --- | ---: | ---: | ---: | --- |
| **Epic Games** (`Rocket League`, EGL v0.139 WebView2) | `734.0 MB` Private (`9` procs, `309` threads) | **`1.2 MB` Private** (`0` EGL procs) | **`-732.8 MB` (`-99.8%`)** | `EasyAntiCheat_EOS` intact (`301`), `EOS_Success`, `PsyNet` OK |
| **Epic Games** (`Fortnite`, EGL v0.139 WebView2) | `734.0 MB` Private (`9` procs, `309` threads) | **`1.2 MB` Private** (`0` EGL procs) | **`-732.8 MB` (`-99.8%`)** | `FortniteBootstrapper` -> `EasyAntiCheat_EOS` (`301`) intact |
| **Ubisoft Connect** (`Rainbow Six Siege` on Steam) | `644.9 MB` Private (`12` procs, `318` threads) | **`216.0 MB` Private** (`5` procs, `129` threads) | **`-428.9 MB` (`-66.5%`)**, CEF **`-87.8%`** | `BEService` + `sen_service` running, `8/8` IPC pipes intact |

---

## Quick Start (Download & Run — Zero Admin)

1. Download the latest `GameAuth-vX.Y.Z-windows-x64.zip` from **GitHub Releases** and extract it anywhere.
2. Double-click **`GameAuth-Setup.cmd`** (or double-click `gameauth.exe`).
3. Follow the guided prompts:
   - Installs `gameauth.exe` and windowless `gameauthw.exe` into `%LOCALAPPDATA%\GameAuth\bin\` (so deleting your Downloads folder will never break your shortcuts or Steam settings).
   - **Epic Games**: signs in via official Epic OAuth (stored encrypted in your Windows DPAPI vault) and enables a reversible per-user (`HKCU`) URI hook so your normal Epic Desktop `.url` icons launch directly without starting `EpicGamesLauncher.exe`.
   - **Ubisoft Connect**: optimizes `settings.yaml` (backed up to `.gameauth.bak`) and configures Steam `LaunchOptions` for detected Ubisoft-on-Steam games (preserving any existing user flags and backing up `localconfig.vdf.gameauth.bak`).
   - **Battle.net**: enables automatic UI exit on game launch (`GameLaunchWindowBehavior = "2"`, backed up to `.gameauth.bak`).
4. Play normally from your existing Desktop icons and Steam library.

> **Game Updates:** GameAuth does not download game patches. Whenever an Epic game needs an update, open the official Epic Games Launcher directly (or temporarily run `gameauth hook epic --disable`).

---

## 1-Click Full Restore & Uninstall

Want to revert everything back to the exact state before GameAuth?

Double-click **`GameAuth-Restore-Uninstall.cmd`** (included both inside the release ZIP and permanently saved in `%LOCALAPPDATA%\GameAuth\GameAuth-Restore-Uninstall.cmd`), or run:

```powershell
gameauth restore-all --purge
```

This deterministically reverts **every** change:
- Removes all `HKCU` URI protocol hooks and restores original handlers
- Restores Ubisoft `settings.yaml` from `.gameauth.bak` (and deletes the backup file)
- Restores Battle.net `Battle.net.config` from `.gameauth.bak` (and deletes the backup file)
- Restores Steam `localconfig.vdf` from `.gameauth.bak` (or surgically strips GameAuth wrappers while keeping your original flags)
- Logs out and wipes all DPAPI vault entries, logs, and `%LOCALAPPDATA%\GameAuth`

---

## Strategy Model (`A > B > C > D`)

GameAuth automatically picks the safest effective strategy per platform and falls back to the native launcher on any error:

| Platform | Strategy | Current Status | How It Works |
| --- | --- | --- | --- |
| **Steam** | **A** (Official Backend) | Supported | Preserves Steam host, overlay, cloud saves, and custom launch flags |
| **Epic Games** | **B** (Independent OAuth) | Verified (`Rocket League`, `Fortnite`) | Native WinHTTP OAuth + Windows DPAPI vault + short-lived exchange code + automatic `EasyAntiCheat/Settings.json` discovery for current and future Epic titles |
| **Ubisoft Connect** | **C** (Temp Bootstrap + CEF Pruning) | Verified (`Rainbow Six Siege` on Steam) | Runs minimal `upc.exe -uplay_silent`, waits for actual game process + IPC named pipes, then prunes excess `UplayWebCore.exe` CEF subprocesses. Never overrides `uplay://` registry (`UplayService.exe` requires it intact) |
| **Battle.net** | **C** (Config Optimization) | Experimental | Sets `GameLaunchWindowBehavior = "2"` (reversible `.gameauth.bak`) + generic Blizzard game discovery |
| **EA App** | **D** (Native Fallback) | Detection / Audit only | Safe detection & health inspection; uses native fallback for EA Javelin stability |

See [COMPATIBILITY.md](COMPATIBILITY.md) for the live evidence-backed compatibility matrix.

---

## Safety & Integrity Guarantees

- **Zero DLL injection / memory patching**: static CI audit verifies zero calls to `PROCESS_VM_WRITE`, `WriteProcessMemory`, `CreateRemoteThread`, `VirtualAllocEx`, or `LoadLibrary`.
- **Anti-cheat protection allowlist**: GameAuth refuses to touch or terminate anti-cheat processes and services (`BEService`, `sen_service`, `EasyAntiCheat_EOS`, `EAAntiCheatService`, `vgc`, `Ricochet`) as well as Steam host processes.
- **Encrypted local credentials**: OAuth sessions are encrypted with Windows **DPAPI** (`CryptProtectData` bound to your Windows user profile) and all structured JSONL logs pass through automatic secret redaction.
- **No elevated service required**: runs strictly in normal user context (`HKCU` + `%LOCALAPPDATA%`).
- **Transparent Epic OAuth client**: uses the standard public `launcherAppClient2` OAuth client identifier (same flow used by open-source tools like Legendary/Heroic); can be overridden via `GAMEAUTH_EPIC_CLIENT_ID` / `GAMEAUTH_EPIC_CLIENT_SECRET`.

---

## CLI Reference

```powershell
gameauth setup [--yes]                                  # Interactive install & configuration
gameauth restore-all [--purge] [--no-restart]           # Revert all changes & uninstall
gameauth status [--json]                                # Platform health, pipes, services, vault
gameauth detect [--all] [--json]                        # Detect games & selected strategy
gameauth audit <ubisoft|epic|battlenet|ea> [--json]     # Live read-only process breakdown
gameauth benchmark <platform|self> [--samples N]        # Private RAM / thread benchmark
gameauth auth status [--json]                           # Check DPAPI vault session TTL
gameauth auth epic [--device] [--logout]                # Official Epic OAuth login / logout
gameauth hook <status|epic> [--enable|--disable]        # Manage HKCU Epic URI hook
gameauth optimize <ubisoft|battlenet> [--apply|--restore]
gameauth sync-steam [--apply|--restore] [--mode minimal|prune-cef]
gameauth launch <appid|name> [--mode auto|minimal|prune-cef|fallback] [--dry-run] [-- <cmd...>]
gameauth diag [--tail N]                                # Inspect redacted JSONL diagnostics
```

---

## Build From Source (Windows x64)

Requirements: Rust stable (`x86_64-pc-windows-msvc`) + Visual Studio Build Tools.

```powershell
cargo test --workspace
cargo build --release
.\scripts\package-release.ps1 -Version 0.1.0
```

Outputs `dist\GameAuth-v0.1.0-windows-x64.zip` and `dist\SHA256SUMS.txt`.

---

## Disclaimer

GameAuth is an independent open-source project and is **not** affiliated with, endorsed by, or sponsored by Valve, Epic Games, Ubisoft, Blizzard Entertainment, or Electronic Arts. It does **not** bypass DRM, emulate licenses, crack games, or interfere with anti-cheat systems — you must own every game legitimately on its respective store.

## License

Licensed under the [MIT License](LICENSE).
