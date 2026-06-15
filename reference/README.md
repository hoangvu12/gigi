# gigi/reference — captured reverse-engineering notes

This folder makes gigi **self-contained**. Everything gigi needs to know about
how Valorant exposes live state — extracted from Overwolf's own (unobfuscated)
GEP source and from community API docs — is written out here as plain text, so
the project is buildable from a cold start even if Overwolf is uninstalled and
this folder is the only thing that survives.

> Source of truth was Overwolf's Valorant Game-Events Provider, read on
> 2026-06-15 from a local install. See `overwolf-source.md` for exact paths and
> versions. These are **community/reverse-engineered** facts, not official Riot
> documentation, and can break on any Valorant patch.

| File | What's in it |
|---|---|
| `overwolf-source.md` | Where Overwolf's provider lives, version, file inventory, the architecture, and the "no memory read" proof. The map of what we reverse-engineered. |
| `log-events.md` | **The crown jewels.** Every regex Overwolf runs against `ShooterGame.log`, the event each produces, plus the derived round/side/outcome logic. This is what Phase 1 ports. |
| `supported-features.md` | The full event + info-field schema (Overwolf `supported_features.js` + `plugin_whitelist.js`). gigi's `GameEvent` model mirrors this. |
| `vision-ocr.md` | How Overwolf gets live score/kills/scoreboard via screen capture + OCR: the `goop-config.json` params, the detection states, and the map coordinate constants. Phase 3. |
| `local-api.md` | The `127.0.0.1` lockfile local API: lockfile format, auth, glz/pd endpoints for the live roster. Phase 2. |
| `performance.md` | The performance engineering bible for gigi — every hot path, the budget, and the rationale. Read before writing any loop. |
| `sources.md` | External references (techchrism docs, crates, napi-rs patterns) with URLs. |

Start with `overwolf-source.md`, then `log-events.md`.
