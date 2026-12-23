---
name: diagnostics
description: Configure, inspect, and extend GameAuth's structured JSONL diagnostics engine and secret redaction pipeline.
---
# Diagnostics Skill

## Rules
- Logs live in `%LOCALAPPDATA%\GameAuth\logs\gameauth.jsonl`.
- Every log field and error string must pass through `gameauth_core::diag::redact()`.
- Record state transitions, CompatibilityEngine decisions, spawned/closed PIDs, IPC probes, fallback reasons, and latencies.
- Use `--verbose` only for temporary troubleshooting; keep default production logging low-overhead.
