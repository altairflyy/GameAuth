---
name: compatibility-regression
description: Validate game compatibility scenarios and update COMPATIBILITY.md with strictly evidence-backed statuses.
---
# Compatibility & Regression Skill

## Rules
- Never mark a game `HEADLESS_FULL` or `OFFICIAL_BACKEND` just because it reaches the main menu.
- Verify cold start, relaunch, auth renewal, multiplayer/matchmaking, anti-cheat integrity, shutdown cleanup, and native fallback.
- Record unexecuted or uninstalled game tests honestly as `NOT_TESTED`.
- Update `COMPATIBILITY.md` and `PROJECT_STATE.md` together when verified status changes.
