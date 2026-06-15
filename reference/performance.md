# Performance — the engineering bible for gigi

gigi's reason to exist over "just use Overwolf" is **footprint**: it should be
near-free when OCR is off, and only-pay-for-what-you-use when on. Read this
before writing any loop. Numbers are targets/budgets, not guarantees.

## North-star budget

| Mode | CPU (avg) | GPU | Memory | Notes |
|---|---|---|---|---|
| Logs + local API only (Phases 1–2) | < 0.3% of one core | ~0 | a few MB | one file watcher + event-driven HTTP |
| + OCR idle (no scoreboard up) | < 0.5% | negligible | + capture buffers | capture throttled, OCR gated off |
| + OCR active burst (scoreboard open) | a few % | a few % | + ROI staging | matches Overwolf; short bursts only |

If any number drifts above this, something is polling that should be
event-driven, or OCR isn't gated.

## Principle 1 — Event-driven, never poll

- **Log:** `notify` (ReadDirectoryChangesW) → wake only on append. Keep a byte
  offset; read just the new bytes; never re-scan the file. Handle rotation
  (size shrinks / new newest `.log`) by resetting the offset.
- **Local API:** fire on triggers (lockfile appears, `MatchId:` line seen, local
  websocket message), not a timer. One fetch per match/pregame transition.
- **Match start detection:** prefer the local websocket
  (`…/core-game/v1/matches/`) or the log line over any poll loop.
- The only thing allowed to run on a fixed clock is OCR capture — and only at
  1–2 fps, and only while gated on.

## Principle 2 — Compile regexes once, match on slices

- All log regexes in a `once_cell::sync::Lazy<Regex>` (or a `RegexSet` to test
  many patterns in one pass over a line). Never compile per line.
- Consider `RegexSet` first to find *which* patterns hit, then run only those
  capture-extracting regexes. Most log lines match nothing — make the negative
  path cheap.
- Operate on `&str` slices of the read buffer; avoid per-line `String` allocs.
  Reuse one line buffer; avoid `.to_owned()` until an event actually fires.

## Principle 3 — OCR is the only expensive thing; cage it

In priority order (each multiplies savings):
1. **Gate on state.** Only OCR when it can possibly change:
   - score digits → on `round_phase` change or `scoreboard_screen` open,
   - scoreboard table → only while scoreboard/tab is open,
   - health → only during `combat`, not spectating.
   Most frames → no OCR at all.
2. **Throttle capture to 1–2 fps.** Decouple capture rate from game fps; drop
   frames you won't process.
3. **GPU-side crop.** `windows-capture` gives `ID3D11Texture2D`. Use
   `CopySubresourceRegion` to copy only the ROI to a small staging texture, then
   `Map`. Cost ∝ ROI pixels, not screen pixels. Never read back the full frame.
4. **Downscale before inference** (Overwolf does; `units:[640,640]`).
5. **Reuse buffers.** One staging texture + one CPU buffer per ROI, reused every
   frame. No per-frame allocation.
6. **Backend choice by measurement:** start `Windows.Media.Ocr` (no deps);
   only move to `ort` + tiny digit model if profiling shows OCR is hot. Create
   the OCR engine / ONNX session **once**, reuse.
7. **Off the event-loop thread.** OCR runs on its own worker; results post back
   as events. Capture thread only copies crops into a queue.

## Principle 4 — Cheap signals before expensive ones

- Re-enable the **dormant VO-line kill/death** log parsers (`log-events.md`).
  They give a free "I got a kill / I died" signal with zero capture. Use OCR only
  for *exact counts / scoreboard*, layering precision on top of the free signal.
- Read **server/region from the process command line** (`-ares-deployment=`)
  rather than waiting for the log line — earlier and one-shot.

## Principle 5 — Threading & the binding boundary

- One **tokio** multi-thread runtime owned by the binding crate; `gigi-core`
  exposes async tasks + a channel. Internal fan-in: log task, api task, vision
  task → a single `tokio::sync::broadcast`/`mpsc` of `GameEvent`.
- **Coalesce** rapid duplicate info updates (e.g. repeated `round_number`
  heartbeats) in `state.rs` — only emit on actual change (diff against snapshot).
  Saves cross-FFI traffic.
- **Cross-FFI is not free.** Each `ThreadsafeFunction`/callback hop into JS/Go
  costs. Don't emit per-frame OCR samples; emit only on *change*. Bound the
  TSFN queue (`max_queue_size`) and use non-blocking mode so a slow consumer
  can't stall capture.
- Serialize events to JSON **once** at the boundary if the target is a
  string-based FFI (Go/C#); for napi-rs prefer native objects (no JSON) on the
  hot path.

## Principle 6 — Snapshot, so late consumers don't replay

`state.rs` holds the current value of every field. A consumer that attaches
mid-match calls `snapshot()` once and is current — no need to replay history or
re-OCR. Snapshot reads are lock-cheap (`arc-swap` or `RwLock` over a small POD).

## Anti-patterns (don't)

- ❌ Re-reading the whole log file on every change.
- ❌ A `setInterval`/`sleep` poll on the local API.
- ❌ Full-frame CPU screenshots (GDI `BitBlt`) or reading back the whole texture.
- ❌ OCR every frame "just in case."
- ❌ Compiling regexes per line; allocating a `String` per log line.
- ❌ Emitting an event for every unchanged info update across the FFI boundary.
- ❌ Any memory reading / injection / input automation (ban + perf + ethics).

## Measure

- Bench harness in `examples/rust-cli`: replay a recorded `ShooterGame.log` at
  speed, count events, assert allocation/time budgets.
- Profile OCR separately with a synthetic scoreboard frame; record ms/ROI for
  `Windows.Media.Ocr` vs `ort` before committing to a backend.
