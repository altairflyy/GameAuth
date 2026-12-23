# BENCHMARKS.md — Measured Resource Benchmarks

All numbers below are **real measurements** taken on this Windows machine. No fabricated or extrapolated metrics.
Shared memory (`WorkingSet`) is NEVER naively summed as exclusive RAM; `PrivateUsage` (`PrivatePageCount`) is the primary comparable metric.

## Baseline 1 — Rainbow Six Siege Running (Native Ubisoft Connect, Read-Only Snapshot)
Captured: 2026-12-22 via Win32_Process (`PrivatePageCount`, `WorkingSetSize`, `ThreadCount`, `KernelModeTime+UserModeTime`).

| Process | Count | Role | Private (MB) | Working Set (MB) | Threads | CPU (s) |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| `RainbowSix.exe` | 1 | Game | 6,639.5 | 3,770.6 | 103 | 939.4 |
| `RainbowSix_BE.exe` | 1 | Anti-cheat (BattlEye) | 7.2 | 40.1 | 8 | 0.1 |
| `upc.exe` | 1 | Ubisoft C++ Core | 160.0 | 260.4 | 57 | 24.7 |
| `UbisoftGameLauncher.exe` | 1 | Launch stub | 14.6 | 43.6 | 6 | 0.5 |
| `UplayWebCore.exe` (`gpu-process`) | 1 | CEF GPU | 140.7 | 208.7 | 55 | 16.1 |
| `UplayWebCore.exe` (`renderer`) | 5 | CEF Renderers | 304.1 | 479.1 | 147 | 18.7 |
| `UplayWebCore.exe` (`utility`) | 4 | CEF Utilities | 34.1 | 83.8 | 55 | 0.9 |
| **Subtotal: Ubisoft Connect (excl. game & BE)** | **12** | **Secondary Launcher** | **653.5** | **1,075.6** | **319** | **60.9** |
| **Subtotal: CEF only (`UplayWebCore.exe`)** | **10** | **Removable/Reducible UI** | **478.9** | **771.6** | **257** | **35.7** |

*(Note: slight 5.5 MB delta vs first snapshot due to live dynamic game session ~30s later; exact second-snapshot rows shown above.)*

Primary launcher (kept as required host):
- `steam.exe` (1): 228.1 MB Private, 232.0 MB WS, 46 threads
- `steamwebhelper.exe` (8): 1,125.4 MB Private, 1,091.2 MB WS, 181 threads

## GameAuth Runtime Benchmarks (Verified Release Build)
Binary: `target/release/gameauth.exe` — **`681.0 KB` (`0.67 MB`)**, LTO + stripped, native WinHTTP HTTPS + zero Electron/CEF/WebView2/async runtime.

### Runtime Self Footprint (`gameauth.exe benchmark self --samples 3`)
| Metric | Target | Measured (Avg) | Status |
| --- | ---: | ---: | --- |
| Private Bytes | `< 15.0 MB` | **`1.2 MB`** | PASS (12.5x under target) |
| Working Set | — | `6.8 MB` *(includes shared pages)* | INFO |
| Processes | `1` | `1.0` | PASS |
| Threads | Minimal | `1.0` | PASS |
| Idle CPU | `~0%` | `0%` *(no resident daemon / polling)* | PASS |

### Live Ubisoft Connect Audit (`gameauth.exe audit ubisoft`, R6 Siege Running)
| Role | Count | Private MB | WS MB *(shared)* | Threads | CPU (s) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Anti-Cheat (Protected) | 2 | 23.9 | 95.4 | 18 | 0.7 |
| Core Backend (`upc.exe` + stub) | 2 | 174.4 | 302.9 | 63 | 32.3 |
| Frontend CEF (`UplayWebCore.exe`) | 10 | **470.5** | 779.5 | **255** | 38.5 |
| Game (`RainbowSix.exe`) | 1 | 10,023.8 | 4,925.5 | 104 | 2,413.7 |

3-sample average secondary launcher overhead (`benchmark ubisoft --samples 3`, excl. Game & Anti-Cheat): **`644.9 MB` Private / `1,082.4 MB` WS / `12.0` procs / `318.0` threads**.

## Baseline 2 — Epic Games Launcher v0.139.0 (Rust + Tauri + WebView2, Idle Full Process Tree)
Captured: 2026-12-23 via `Win32_Process` parent-child tree traversal.

| Process | Count | Role | Private (MB) | WS (MB, *shared*) | Threads |
| --- | ---: | --- | ---: | ---: | ---: |
| `EpicGamesLauncher.exe` | 1 | Rust + Tauri Host | 51.5 | 126.6 | 62 |
| `msedgewebview2.exe` (child tree) | 8 | WebView2 UI Subprocesses | **682.4** | 805.0 | 247 |
| **Total Epic v0.139 Launcher** | **9** | **Eliminated by Strategy B** | **734.0** | **931.6** | **309** |

### Epic Strategy B Direct Launch Verification (2026-12-23, `EpicGamesLauncher.exe` = 0 processes)
- **Rocket League** (`RocketLeague_EAC.exe` + `EasyAntiCheat_EOS` intact):
  - `EpicGamesLauncher.exe`: **0 procs (`0.0 MB` Private)**
  - GameAuth runtime overhead: **`1.2 MB` Private** -> **~`732.8 MB` Private saved** vs native EGL v0.139 (`-99.8%` launcher overhead, `-308` threads).
  - EAC Bootstrapper: `Launcher finished with: 301, 'Easy Anti-Cheat caricato in gioco'`; game window visible in **`4.492 ms` (`4.5s`)**.
  - Verified EOS auth log: `EOS_Success`, `EOS_Connect_Login succeeded`, `LS_LoggedIn`, `PsyNet connection status changed. Error 'None'`, `Platform auth ticket completed with success 'True'`.
  - Note: in-game `EOSOverlayRenderer-Win64-Shipping.exe` (7 procs, `361.2 MB` Private, `502.0 MB` WS) is spawned by the game's own EOSSDK, not by the launcher.
  - Note: `RocketLeague_EAC.exe` exits with code `0` once game window appears (`wait_for_game_process_exit: false`).
- **Fortnite** (`FortniteBootstrapper.exe` -> `FortniteLauncher.exe` -> `FortniteClient-Win64-Shipping_EAC_EOS.exe` -> `FortniteClient-Win64-Shipping.exe`):
  - `EpicGamesLauncher.exe`: **0 procs (`0.0 MB` Private)**
  - EAC Bootstrapper: HTTP `200`, `Launcher finished with: 301, 'Easy Anti-Cheat caricato in gioco'`.
  - Verified at +35s: `FortniteBootstrapper.exe` (`1.4 MB` Private), `FortniteLauncher.exe` (`50.4 MB` Private), `FortniteClient-Win64-Shipping_EAC_EOS.exe` (`87.0 MB` Private), `EasyAntiCheat_EOS.exe` (`3.8 MB` Private), `FortniteClient-Win64-Shipping.exe` (`270.8 MB` Private loading); `gameauth.exe` actively monitoring `FortniteBootstrapper.exe`.

## Ubisoft Connect Before/After — Strategy C Cold-Start Tests (2026-12-23)
Config change (reversible via `.gameauth.bak`): `overlay.enabled=false`, `spotlight.enabled=false`, `user.closebehavior=CloseBehavior_Minimize`.

| State | Procs | `UplayWebCore.exe` | Core (`upc.exe` + stub) Private | CEF Private | **Total Private MB** | WS MB *(shared)* | Threads | IPC Pipes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline (R6 running, default config) | 12 | 10 | 174.4 | 470.5 | **644.9** | 1,082.4 | 318 | 8 |
| Idle baseline (default config) | 9 | 8 | 143.8 | 330.9 | **474.7** | 754.9 | 233 | 8 |
| Cold start (`-uplay_silent`, optimized config, +15s) | 8 | 7 | 141.2 | 275.1 | **416.3** | 627.8 | 244 | 8 |
| **`--mode prune-cef` (+4s after pruning)** | **4** | **3** | 135.6 | **51.8** | **187.4** | 291.7 | **124** | **8** |
| **`--mode prune-cef` (+16s respawn check, 3-sample avg)** | **4** | **3** | 155.2 | **52.1** | **204.9** | 313.5 | **125** | **8** |
| **Live R6 Siege running (`--mode prune-cef`, 2026-12-23)** | **5** | **3** | 158.8 | **57.2** | **216.0** | 447.6 | **129** | **8** |

- Delta **live R6 Siege** (`216.0 MB`) vs R6 active baseline (`644.9 MB`): **`-428.9 MB` Private (`-66.5%`)**, **`-189` threads (`-59.4%`)**, **CEF `-87.8%`** (`470.5 -> 57.2 MB`), `sen_service=running`, `BEService=running`, **8/8 IPC named pipes intact**, `gameauth.exe` exited cleanly.
- Delta `--mode prune-cef` idle (+16s avg) vs R6 active baseline: **`-440.0 MB` Private (`-68.2%`)**, **`-193` threads (`-60.7%`)**, **CEF `-88.9%`**, `upc.exe` alive, **all 8 IPC named pipes intact**, zero respawn storm.
- Important finding: `upc.exe -uplay_silent -uplay_steam_mode` creates all 8 IPC pipes in `~1.8s` (`1771 ms`) and exits on its own if no Steam game connects; `upc.exe -uplay_silent` remains resident.

## Baseline 3 — Battle.net (`Battle.net.18141`, Idle Snapshot 2026-12-23)
- `Battle.net.exe` (6): `357.6 MB` Private (`91.5 + 90.6 + 80.2 + 69.2 + 14.9 + 11.2`), `558.5 MB` WS
- `Agent.exe` (1): `30.4 MB` Private, `34.3 MB` WS, `22` threads
- **Total idle Battle.net**: **`388.0 MB` Private / `592.8 MB` WS** *(exit-on-launch `GameLaunchWindowBehavior="2"` active with `.gameauth.bak` backup; Diablo IV live launch test deferred by user).*
