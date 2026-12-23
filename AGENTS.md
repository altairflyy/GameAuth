# AGENTS.md — GameAuth Operating Guide

Token-friendly rules for any AI agent working on **GameAuth (Universal Headless Gaming Runtime)**.

## Mission
Build a minimal native Windows Rust runtime that eliminates unnecessary launcher frontends (CEF/WebView2/Qt UI) while preserving 100% genuine auth, 2FA, licenses, DRM, anti-cheat, saves, multiplayer, and Steam compatibility.

**NOT** a universal launcher, game library UI, or Playnite clone.

## Read First (Targeted)
1. [PROJECT_STATE.md](PROJECT_STATE.md) — Current verified status & next actions.
2. [TASKS.md](TASKS.md) — Active backlog.
3. [COMPATIBILITY.md](COMPATIBILITY.md) — Live compatibility matrix (never fabricate test results).
4. [ARCHITECTURE.md](ARCHITECTURE.md) — Crate/module boundaries & invariants.

## Hard Safety & Integrity Rules
- NEVER terminate unrelated processes or anti-cheat services (`BEService`, `sen_service`, `EasyAntiCheat_EOS`, `EAAntiCheatService`, `vgc`).
- NEVER use DLL injection, memory patching, license emulation, session spoofing, or anti-cheat bypass.
- NEVER write tokens, passwords, exchange codes, cookies, or emails into logs or docs.
- ALL modifications to launcher configs MUST create a reversible `.gameauth.bak` backup first and support `--restore`.
- Prefer **Strategy A > B > C > D** automatically. Never risk game stability for marginal RAM savings.

## Build & Verify
```powershell
cargo test --workspace
cargo build --release
.\target\release\gameauth.exe status
.\target\release\gameauth.exe detect
```

## Available Project Skills (`.agents/skills/`)
- `platform-analysis` — Inspect launcher tech stack, services, processes, URI handlers.
- `dependency-analysis` — Identify IPC pipes, anti-cheat chains, runtime vs update-only components.
- `adapter-implementation` — Implement or extend a `ProviderAdapter`.
- `benchmarking` — Repeatable memory/CPU/thread/startup benchmarks (never double-count shared RAM).
- `diagnostics` — Structured JSONL diagnostics & secret redaction checks.
- `compatibility-regression` — Update `COMPATIBILITY.md` with verified evidence only.
- `security-audit` — Audit DPAPI vault, process handling, redaction, and anti-cheat boundaries.
