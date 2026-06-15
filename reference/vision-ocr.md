# Vision / OCR — how live score & friends are obtained

The only data with **no** log or API source: live numeric `score`,
`match_score`, `scoreboard`, `kill_feed`, `health`, `abilities`, `round_report`,
and (in Overwolf 306.0.13) the kill/death/victory/defeat detections. Overwolf
reads these off the **screen**. gigi Phase 3 (`feature = "ocr"`, opt-in).

Source: `games/valorant/vgep/goop-config.json` + `plugin.js` post-processing +
`game_constants.js` (v306.0.13).

---

## Overwolf's capture config (`goop-config.json`)

```json
"goop": {
  "game_id": 21640,
  "fps": 2,            // sample TWICE per second — not the game framerate
  "use_gep_ai": 1,     // run the ML detector
  "downscale": true,   // shrink before inference
  "capture_mode": 1,   // GPU-side capture path (Graphics.Capture-class)
  "dataset": ""
}
```

Takeaways that gigi copies verbatim:
- **2 fps**, not 60. Score/round state changes slower than humans read.
- **Downscale** before any CV. Detection works on **640×640** tiles
  (`units:[640,640]` on every detection) and 256-px feature crops (`gep[].size`).
- **GPU capture** (`capture_mode:1`) — grab the already-rendered frame as a GPU
  texture; only copy the small ROI to CPU. Never a full-res CPU screenshot.

## Detection state machine (`goop-config.json` → `logic`)

States: `ingame`, `lobby`, `kill`, `spectating`, `victory`, `defeat`.
Each maps to one or more **detections** (`dt_*`). Each detection:

| field | meaning |
|---|---|
| `type:4` | detector type (image/template-ish classifier) |
| `event` | which info it feeds (`scene`/`kill`/`death`/`match_outcome`) |
| `gep_type` | 0 = state/info, 1 = transient event |
| `default_value` | value emitted on match (e.g. `"ingame"`, `"victory"`) |
| `min_detection` | confidence threshold (65–80) |
| `units:[640,640]` | working resolution |
| `state_cool_down_ms` / `duration_ms` | debounce (e.g. kill `1700ms`, lobby `1000ms`) |
| `priority` | resolve conflicts when several fire |

Concrete detections present:
- `dt_ingame` (min 70), `dt_lobby` (75, 1000ms), `dt_spectating` (65),
  `dt_kill` (75, cooldown 1700ms), `dt_death` (65),
  `dt_defeat` (75), `dt_victory` (80).

Note these are **scene/state classifiers**, not text OCR. They answer "are we
in-game / did I just get a kill / is this the victory screen?" by image
recognition. The actual **numbers** (score digits, scoreboard stats) are read by
the native engine's OCR over fixed HUD regions — the config exposes the state
detector tuning, not the digit-OCR regions (those live in the native `vgep.dll`).

➡️ gigi must define its **own** ROIs for the score/scoreboard/health digits
(they're at fixed, resolution-relative HUD positions). Plan: calibrate ROIs as
fractions of the client rect per UI scale; OCR only those crops.

---

## gigi's vision pipeline (recommended)

1. **Capture** — `windows-capture` crate → `Windows.Graphics.Capture`, target the
   Valorant HWND, receive `ID3D11Texture2D` frames. Throttle to **1–2 fps**.
2. **Gate** — only run OCR when log/state says it's worth it:
   - score digits: when `round_phase` transitions or `scoreboard_screen` open,
   - scoreboard: only while tab/scoreboard is open,
   - health: only during `combat` (and skip if spectating).
   This is the single biggest perf lever — most frames do nothing.
3. **Crop on GPU** — `CopySubresourceRegion` the small ROI rect(s) to a tiny
   staging texture; `Map` to CPU. Cost scales with ROI size, not frame size.
4. **OCR backend:**
   - **v1: `Windows.Media.Ocr`** (WinRT, via `windows` crate). Zero external
     deps, ships with the OS. Convert ROI → `SoftwareBitmap` →
     `OcrEngine.TryCreateFromLanguage()` (create once, reuse) → `RecognizeAsync`.
   - **v2 (if hot): `ort`** (ONNX Runtime) with a tiny digit classifier trained
     on Valorant's font. Per-digit argmax; sub-millisecond on CPU. Use fixed
     digit boxes so no segmentation needed.
5. **Scene/kill/victory detection** — small image classifier (ONNX via `ort`) or
   template match on downscaled 640-tiles, mirroring Overwolf's `dt_*` with
   confidence thresholds + cooldowns above.

---

## Map constants — bomb-site geometry (`game_constants.js`)

Used to turn a plant's world `(x,y)` into site `A`/`B`/`C`. Internal codenames.
`coord_index` picks which axis discriminates sites; `invert` flips sign meaning;
3-site maps use `sites_map` centers + `radius`.

| internal name | display (likely) | sites | rule |
|---|---|---|---|
| Ascent | Ascent | 2 | X: x>0→A, x<0→B |
| Infinity | Breeze | 2 | X |
| Duality | Bind | 2 | Y |
| Triad | Haven | 3 | X; centers `[6500, 2000, -2680]`, r=1000 |
| Bonsai | Split | 2 | invert 0 |
| Port | Icebox | 2 | invert 1 |
| Foxtrot | Fracture | 2 | Y |
| Canyon | Pearl | 2 | Y |
| Pitt | (Pearl variant?) | 2 | Y |
| Jam | Lotus | 3 | Y; centers `[5550, 500, -4500]`, r=1000 |
| Juliett | Sunset | 2 | Y |
| Rook | (Abyss?) | 2 | invert 0 |

2-site logic (`plugin.js#_bombSitesRound`): with `coord_index:"X"` →
`x>0?A:x<0?B:not_planted`; `invert:1` flips; `coord_index:"Y"` uses `y`.
3-site: nearest center within `radius` on the chosen axis → A/B/C.

> Display-name guesses should be verified against valorant-api.com; only the
> internal codenames + geometry are guaranteed from the source.

---

## Honest cost note

With OCR **off**, gigi is effectively free. With OCR **on**, expect a few %
CPU/GPU in bursts (matching Overwolf) — *if* you keep the discipline: 1–2 fps,
GPU capture, tight ROIs, and hard state-gating. `Windows.Media.Ocr` is heavier
per call than Overwolf's native model, so cropping tight and gating hard matters
more for us than it did for them. Benchmark before reaching for `ort`.
