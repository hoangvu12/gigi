# gigi

Live **Valorant** game-state (match lifecycle, round phase, agent, map, mode,
match id, player identity, shop, and local-player kills/deaths) **without
Overwolf** — by tailing Valorant's own `ShooterGame.log`.

Strictly **read-only**: gigi only reads the log file Riot writes and the local
`127.0.0.1` client API (HTTP GETs). No memory reading, no injection, no input
automation, and no *mutating* API calls (Vanguard-safe — see
[`reference/overwolf-source.md`](reference/overwolf-source.md)).

This is **Phase 0 + Phase 1 + Phase 2 + Phase 3** — the log tailer + parser +
engine and the Node binding (Phase 1), the local client API for the live
**roster** and current **episode/act** (Phase 2), and an **opt-in OCR vision
layer** for precise live **score** and **health** (Phase 3, `feature = "ocr"`).
With OCR off (the default) gigi stays dependency-light and reads nothing but the
log + local API; with it on, gigi captures **its own screen** at ~2 fps.

```
gigi/
├── crates/
│   ├── gigi-core/      # pure Rust: events, snapshot, log tailer, parser, engine (NO ffi)
│   └── gigi-node/      # napi-rs binding (the headline JS API)
└── examples/
    ├── rust-cli/       # prints the event stream as JSON
    └── node-basic/     # const { Gigi } = require('gigi')
```

## What it emits

One `GameEvent` per state change (duplicates are coalesced against the
snapshot), serialized as adjacently-tagged JSON `{"type": "...", "data": {...}}`:

| event | when |
|---|---|
| `match_start` | entered a match (`Reconcile … InGame`); carries a generated `pseudo_match_id` |
| `match_end` | back to menu (`Reconcile … MainMenu`); `outcome` is OCR-only → `null` here |
| `scene_change` | `Map Name:` changed (map codename, or `MainMenu`) |
| `round_phase` | `shopping` / `combat` / `end` / `game_end`, with round number |
| `round_number` | round number changed (`OnRoundEnded` +2 convention) |
| `agent` | selected agent (internal codename, e.g. `Clay`=Raze) |
| `map` | map codename (e.g. `Port`=Icebox, `Bonsai`=Split) |
| `game_mode` | `{ mode, custom }` (e.g. `bomb`, `quickbomb`, `gungame`) |
| `match_id` | official Riot match UUID |
| `match_state` | `WaitingToStart` / `InProgress` / `WaitingToPostMatch` |
| `team` | `attack` / `defense` — flips at the half / overtime |
| `kill` / `death` / `headshot` | local player, from agent voice-line log lines (approximate) |
| `shop` | pre-round shop `{ action: open\|close }` |
| `player` | identity update `{ name, id, server }` (only changed field is set) |
| `roster` | **(Phase 2)** live `{ players: [...] }` from the local API — per-player `id`, `name`, `character` (agent), `team`, `locked`, `local`, `teammate`, `incognito` |
| `season` | **(Phase 2)** current `{ episode, act }` from the content service |
| `score` | **(Phase 2/3)** live `{ allies, enemies }` round score — coarse from the presence blob (zero-capture); **precise** and overriding the coarse value when OCR is on (Phase 3) |
| `health` | **(Phase 3, OCR)** local-player `{ value }` health 0–100, read from the HUD during `combat`; emitted on change |

`snapshot()` returns the current value of every field at once, so a consumer
attaching mid-match is immediately current.

## Build & test (Rust core)

```sh
cargo build           # builds gigi-core + the rust-cli example
cargo test            # 55 unit tests (parser, state machine, ROI math, OCR parsing)
```

Run the example against your live log (Ctrl-C to stop):

```sh
cargo run -p rust-cli                       # live-tail default log, appended lines only
cargo run -p rust-cli -- --from-start       # replay history, then follow live
cargo run -p rust-cli -- --replay --file "C:\Users\<you>\AppData\Local\VALORANT\Saved\Logs\ShooterGame.log"
```

`--replay` reads a file start→end once and exits — handy for verification.

### Phase 2 — local client API (roster + season)

While the Riot Client is running, gigi also reads the local API to emit `roster`
and `season`. It's **event-driven**: the poller fetches once per match
transition (triggered by the log), never on a timer.

```
gigi-cli --roster-probe     # one-shot: prints region/shard, auth, episode/act,
                            # and the roster if you're currently in a (pre)game
```

How it works: read the lockfile → HTTP-Basic to `127.0.0.1:{port}` for
entitlements → discover region/shard from glz/pd URLs in the log → GLZ
`core-game`/`pregame` for the roster, resolving agent names (valorant-api.com)
and player names (PD name-service) → `shared` content-service for episode/act →
local `chat/v4/presences` for the coarse `score`. All read-only; gigi calls no
mutating endpoints.

Triggers (no timer): an **initial refresh** on `start()` (so attaching
mid-session works), a **lockfile watcher** (so launching Riot later refreshes),
match transitions (roster/season), and round ends (score).

### Phase 3 — OCR vision (live score + health), opt-in

The only data Valorant exposes **nowhere** else — the precise live score and your
health — is read off your **own screen** by OCR. It's behind the `ocr` Cargo
feature (off by default) so the normal build stays dependency-free and the
existing tests keep passing.

```sh
# Build / test with the vision layer compiled in (Windows only):
cargo build --features ocr
cargo test  --features ocr           # 55 tests, incl. ROI math + digit parsing

# Run the engine live with OCR on (start Valorant, then):
cargo run -p rust-cli --features ocr -- --ocr        # prints score/health events

# Benchmark Windows.Media.Ocr latency per ROI (no live game needed):
cargo run -p rust-cli --features ocr -- --ocr-bench
```

How it works (mirrors Overwolf's GOOP pipeline without their native plugin, see
[`reference/vision-ocr.md`](reference/vision-ocr.md) and
[`reference/performance.md`](reference/performance.md) Principle 3):

- **Capture** — `windows-capture` (`Windows.Graphics.Capture`) grabs the Valorant
  window as a GPU `ID3D11Texture2D`, throttled to **~2 fps** (not the game fps).
  If the window target proves uncapturable (no frames or all-black — i.e. *true*
  exclusive fullscreen), gigi automatically **falls back to capturing the monitor**
  Valorant is on (where the game fills the screen, so the same ROIs apply) and
  flips back if the display mode changes. So no specific display mode is required.
- **Gate hard** — OCR runs *only when a value can have changed*: score on a
  round-phase / round-number transition, health only during `combat`. The whole
  capture session is started only **while a match is live**, so gigi is free in
  menus. Most frames do no OCR at all.
- **GPU crop** — `Frame::buffer_crop` copies just the small HUD ROI to a staging
  texture and maps it; cost scales with the ROI, not the frame. ROIs are
  resolution-relative fractions of the client rect (`vision/roi.rs`).
- **OCR off-thread** — cropped BGRA bytes go over a bounded channel to a worker
  thread that owns a single, reused `Windows.Media.Ocr.OcrEngine`; it parses the
  digits, diffs against the snapshot, and emits `score` / `health` **only on
  change**. A seam is left to swap in an `ort` digit model later (`vision/ocr.rs`).
- **Score preprocessing** (`vision/roi.rs`) — the score is two *single* digits, and
  `Windows.Media.Ocr` drops lone glyphs. So the two ROIs are binarized (the white
  digit is isolated from the bright team-coloured plate by a high luma threshold),
  noise-trimmed to the dense digit region, and composed into one `"a/b"` image with
  a drawn slash — which OCR reads as a single multi-glyph token. The composite is
  normalized to a target digit height (OCR has a size sweet-spot of ~50–75 px and
  fails when glyphs are too small *or* too large) and tried at a few sizes; the
  recognized text is split on the separator back into the two scores.

**Node:** rebuild the addon with the feature and pass `{ ocr: true }`:

```sh
cd crates/gigi-node && npx napi build --platform --release --js binding.js --dts binding.d.ts -- --features ocr
```
```js
const gigi = new Gigi({ ocr: true });
gigi.on('score',  s => console.log('score', s.allies, s.enemies)); // precise
gigi.on('health', h => console.log('hp', h.value));
```

**Caveats / judgment calls (read before trusting the numbers):**

- **ROI coordinates are resolution-relative.** Overwolf keeps the real digit-OCR
  rectangles in its native `vgep.dll`, not in any readable config, so gigi defines
  its own in `vision/roi.rs` as fractions of the captured client rect, **calibrated
  live against a real 16:9 client** (measured on a 2560×1440 capture; fractions map
  to 1080p etc.). Score digits flank the top-centre timer symmetrically about
  x=0.5; health is the large HP number on the bottom HUD. Note WGC captures the
  game's *back-buffer* resolution, which is the monitor resolution × display-scale
  (e.g. a 1707×960 window at 150 % scaling is captured as 2560×1440) — the
  fractions handle this since they're relative. Non-16:9 aspect ratios would need
  re-tuning.
- **Any display mode works.** Window capture handles windowed / borderless /
  (Win11) FSO-fullscreen; true exclusive fullscreen auto-falls-back to monitor
  capture (see above). Borderless is still the lowest-latency, most-reliable mode
  if you get to choose.
- **Lone single digits are handled by compositing** (see "Score preprocessing"
  above): `Windows.Media.Ocr` drops an isolated single glyph, so gigi never asks it
  to — the two score digits are always OCR'd together as one `"a/b"` token. The
  `ort` digit-classifier seam (`vision/ocr.rs`) remains for if you want per-digit
  classification, but it is **not** needed for correctness or performance.
- **Benchmark (this machine, debug build, `Windows.Media.Ocr`):** ~0.5 ms (1-digit,
  when read), ~1.0 ms (2-digit), ~2.2 ms (3-digit) per ROI. Even the worst case —
  3 ROIs in one frame — is ~5 ms at 2 fps, well under a few % of one core. **`ort`
  is not needed for performance;** only consider it for single-digit reliability.

## Build & use (Node binding)

```sh
cd crates/gigi-node
npm install
npm run build         # @napi-rs/cli -> binding.<triple>.node + binding.js
node test.js          # smoke test: replays your real log, tallies events
```

```js
const { Gigi } = require('gigi'); // or require('../../crates/gigi-node')

const gigi = new Gigi({ ocr: false });           // ocr opt-in (Phase 3; needs --features ocr build)

// (a) EventEmitter-style
gigi.on('match_start', e => console.log('match', e.pseudo_match_id));
gigi.on('round_phase', e => console.log(e.phase, e.round));
gigi.on('kill',        e => console.log('kill', e.headshot));
gigi.on('event',       ev => console.log(ev.type, ev.data)); // every event

// (b) or async iterator
for await (const ev of gigi.events()) { console.log(ev.type, ev.data); }

const snap = gigi.snapshot();   // { agent, map, game_mode, round_number, ... }

gigi.start();
// ...
gigi.stop();
```

Options: `{ ocr?: boolean, logPath?: string, fromStart?: boolean }`.

## Performance notes

- **Event-driven**: `notify` (ReadDirectoryChangesW) wakes only on append; a byte
  offset means only new bytes are read — the file is never re-scanned. Log
  rotation (file shrinks / new `ShooterGame.log`) resets the offset.
- **Regexes compiled once** (`once_cell`); a single `RegexSet` pass skips
  non-matching lines (most of them) before any capture work. Lines are matched on
  `&str` slices with no per-line `String` allocation.
- **Coalesced**: events fire only on real change (diffed against the snapshot),
  so repeated heartbeats and unchanged info don't cross the FFI boundary.
- **Bounded TSFN** (NonBlocking) into Node — a slow consumer can't stall the
  Rust tailer thread.

## Notes, caveats & judgment calls

These are decisions made where the reference docs were ambiguous or where the
real log diverged from the spec — see the build report / commit message for the
full list. Highlights:

- **VO kill/death/headshot are approximate.** They fire on the agent's voice
  bark (not every kill), gated to the local agent. None appeared in the captured
  logs, so they're verified by unit test against the documented patterns.
- **`team` side is best-effort.** The log doesn't reveal which side a team starts
  on; gigi assumes **attack** first and flips at the half (13 `bomb` / 4
  `quick_bomb` / 5 otherwise) and again past round 24.
- **`outcome` is always `null`** in Phase 1 (it derives from score, which is
  OCR-only — Phase 3).
- **`game_mode.custom`** is inferred from the mode codename (`custom` substring);
  the log has no explicit custom flag.
- **Identity is internal codenames.** Agent/map values are Riot internal names
  (e.g. `Clay`=Raze, `Port`=Icebox). Resolve to display names via
  valorant-api.com (see `reference/sources.md`); gigi deliberately doesn't
  hardcode those tables.

Phase 2:

- **Region/shard from the log.** Discovered by scraping glz/pd URLs
  (`glz-<region>-1.<shard>.a.pvp.net`); without them the poller skips (the local
  client-region endpoint is an alternative source, not wired).
- **Roster needs the Riot Client running** (lockfile present); the poller no-ops
  gracefully otherwise. `RosterPlayer.rank` is `null` — rank needs the MMR
  endpoint (out of scope; `CompetitiveTier` is also present in the pregame
  payload as a future free source).
- **Wire types verified against** the techchrism API docs response schemas:
  core-game excludes coaches (`IsCoach`); pregame reads `AllyTeam`/`EnemyTeam`
  and falls back to the `Teams` array; `CharacterSelectionState` drives `locked`
  in pregame. Verified live against a real core-game match (agent + name
  resolution) and the content service (`episode`/`act`).
- **`score` is coarse and best-effort.** It's the local team's round score from
  the presence `private` blob (`partyOwnerMatchScore{Ally,Enemy}Team`), only
  emitted while `sessionLoopState == INGAME`. The blob parser is fixture-tested;
  the live values weren't captured (needs an active Valorant match). OCR (Phase 3)
  is the precise source.

## License

MIT.
