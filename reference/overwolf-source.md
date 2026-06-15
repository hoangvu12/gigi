# Overwolf Valorant GEP — source map & findings

Captured 2026-06-15 from a local Overwolf install on Windows 11.

## Where it lives

```
%LocalAppData%\Overwolf\Extensions\<extId>\<version>\games\valorant\
```

On the captured machine:
- `<extId>` = `ggfmakpbllghoepnmfelddbminamnbmfelbahfdp`  (the "General Game Events Provider" app)
- `<version>` = `306.0.13`

⚠️ Both segments are **volatile**: the version folder changes on every GEP
update, and the extension ID can differ per install. Do not hardcode this path
in gigi — it is only the place we *read the knowledge from*. gigi reads Valorant's
own files instead (see `log-events.md`, `local-api.md`), not Overwolf's.

The native side (capture + OCR + provider host) lives in the Overwolf runtime,
not the extension:
- `%ProgramFiles(x86)%\Overwolf\<ver>\OWGameEventsConsumer.dll`
- `%ProgramFiles(x86)%\Overwolf\<ver>\plugins\{GEPPlugin.dll, GEPPlugin64.dll, vgep.dll, OwDota2GameEvents.dll, simple-io-plugin.dll}`
These are compiled C++ and are NOT the source of our knowledge — they're the
OCR/capture engine. We replace them with Rust (`windows-capture` + OCR).

## File inventory (the extension's `games/valorant/` — all plain JS)

| File | Role | Captured in |
|---|---|---|
| `main.js` | Wires the game service; decides log-mode vs GOOP(OCR)-mode via `useGoop()` | this file |
| `logs/log_listener.js` | Tails `ShooterGame.log` via the io-plugin file listener; feeds lines to the parser | `log-events.md` |
| `logs/log_parser.js` | **All the regexes.** Turns log lines into events/info updates | `log-events.md` |
| `plugin.js` | The stateful handler: round/side switching, match start/end, OCR event post-processing, kill/death counting, bomb-site math | `log-events.md`, `vision-ocr.md` |
| `supported_features.js` | The data model: features, events, info keys | `supported-features.md` |
| `plugin_whitelist.js` | Maps internal event/info names → features (event routing table) | `supported-features.md` |
| `game_constants.js` | Per-map bomb-site coordinate constants | `vision-ocr.md` |
| `vgep/goop-config.json` | OCR/capture config: fps, downscale, detection states | `vision-ocr.md` |
| `eligibility-tester.js` | Geo/Tencent gating via an Overwolf experiments endpoint | below |
| `crash_dmp_monitor.js` | Unrelated: BSOD/crash-dump telemetry upload | (not relevant to gigi) |

## The three data sources (and which Overwolf actually uses)

1. **Log parsing** — `log_listener.js` tails
   `%LocalAppData%\VALORANT\Saved\Logs\ShooterGame.log` and runs `log_parser.js`
   regexes. Gated behind `goopEnabled` in this version (see note below). This is
   the cheap, safe ~70%. → `log-events.md`

2. **Screen capture + OCR ("GOOP"/"vgep")** — `goop-config.json` drives a native
   engine that captures the window at 2 fps and classifies/reads regions. The
   only source for live numeric **score**, **scoreboard**, **killfeed**,
   **health**, **abilities**, and (in this version) **kill/death** detection.
   → `vision-ocr.md`

3. **Local client API** — Overwolf does NOT use it here, but it's the clean
   source for the live **roster** (players/agents/teams). gigi adds it. →
   `local-api.md`

## Proof: it never reads game memory

`plugin.js` line ~92:
```js
testMemoryIntegrity() { return true; }
```
There is no memory-read path anywhere in the provider. This is deliberate —
Riot Vanguard (kernel anti-cheat) bans memory tampering. Everything is either
reading a log file Riot writes, calling the local HTTP API, or reading pixels
off our own screen. **gigi must hold the same line: read-only, no injection, no
input automation.**

## Important version nuance — kills/deaths are OCR here, but log paths exist

In `log_parser.js`, `parse()` only calls a subset of the parsers (the
`_goopEnabled` block). The methods `_kill`, `_death`, `_headshot`, `_state`,
and `_onRoundEnded` are **fully implemented but NOT called** in 306.0.13 —
Overwolf gets kills/deaths from OCR instead.

Those dormant methods match agent **voice-line** log lines:
- kill  → `Play_VO_<agent>_E02_Kill`
- death → `Play_VO_<agent>_DeathEffort`
- headshot → `Play_VO_<agent>(_E\d+)?_HeadshotKill(_\d+)?`

➡️ **Opportunity for gigi:** we can re-enable these log-based kill/death signals
(free, no OCR) for the local player. They're VO-driven so they're approximate
(tied to the agent's voice barks), but they cost nothing. Treat OCR as the
precise upgrade, not the only option. See `performance.md`.

## `useGoop()` / eligibility (context, not needed by gigi)

- `main.js#useGoop()` reads `localStorage.lastPluginDecision`; if the Valorant
  entry has `is_vgep === true`, OCR mode is on and `goop-config.json` is loaded.
- `eligibility-tester.js` blocks Tencent (China) builds and checks
  `https://features.overwolf.com/experiments/valo-eligable` for a geo gate.
  Pure Overwolf business logic — gigi ignores it.
