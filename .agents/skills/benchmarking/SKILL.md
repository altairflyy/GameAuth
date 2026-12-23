---
name: benchmarking
description: Run repeatable resource benchmarks comparing native launcher overhead vs GameAuth without double-counting shared memory.
---
# Benchmarking Skill

## Rules
- Always separate metrics into: (1) GameAuth runtime, (2) Official required backend, (3) Removable UI processes, (4) Game process, (5) Anti-cheat.
- Primary RAM metric is `PrivateUsage` (`PrivatePageCount`). Report `WorkingSet` separately and never sum shared memory naively as exclusive RAM.
- Capture `idle`, `launch`, and `in-game` phases separately.
- Use `.\target\release\gameauth.exe benchmark --game <name> --samples 5 --save` and record verified outputs in `BENCHMARKS.md`.
