---
name: adapter-implementation
description: Implement or extend a GameAuth ProviderAdapter in crates/gameauth-providers following Strategy A > B > C > D priority and strict safety invariants.
---
# Adapter Implementation Skill

## Checklist
1. Implement `ProviderAdapter` trait (`platform`, `detect_install`, `detect_games`, `check_health`, `prepare_launch`, `post_launch`, `post_exit`).
2. Follow priority: **A (Official backend)** > **B (Independent auth)** > **C (Temp bootstrap)** > **D (Native fallback)**.
3. Always provide a reversible backup (`.gameauth.bak`) before touching any user config file, plus restore support.
4. Never use `PROCESS_VM_WRITE`, DLL injection, or anti-cheat interaction.
5. Pass errors cleanly so `FallbackManager` falls back to native launch transparently.
6. Add focused unit tests covering detection, strategy selection, and config round-trip.
