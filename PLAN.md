# gigi — Valorant live game-state library

A high-performance, embeddable library that surfaces Valorant's live game state
(match lifecycle, round phase, agent, map, kills/deaths, and — optionally —
live score) **without Overwolf**.

Rust core + thin language bindings. Primary target: **JavaScript/Node.js**.
Designed so Python, C#, **Go**, C/C++ can bind the *same* core later with no logic rewrite.

> **Self-contained reference:** everything reverse-engineered from Overwolf's GEP
> and the community API docs is captured under [`reference/`](./reference/) so this
> repo is buildable from a cold start without Overwolf installed. Start with
> `reference/overwolf-source.md`, then `reference/log-events.md`. Performance rules
> live in `reference/performance.md` — read it before writing any loop.

---

## 1. Why this is feasible (what we learned from Overwolf's own source)

Overwolf's Valorant GEP is unobfuscated JS on disk. It uses exactly **two**
data sources — and **never reads game memory** (Vanguard would ban that;
their code literally has `testMemoryIntegrity() { return true }`):

1. **Log parsing** — it tails `%LocalAppData%\VALORANT\Saved\Logs\ShooterGame.log`
   and runs regexes. This yields ~70% of useful events: match start/end, agent,
   map, game mode, match id, round phase/number, player identity, server, and
   even own kills/deaths (via agent voice-line log lines).

2. **Screen capture + OCR** — a native plugin captures the window at **2 fps**,
   downscales to small tiles, and runs CV/OCR. This is the *only* source for
   live numeric score, scoreboard, killfeed, health, abilities — because that
   data isn't exposed by any API.

A third source they *don't* use but we will, for the roster:

3. **Local client API** (`127.0.0.1` lockfile auth → `glz .../core-game/...`) —
   gives the live player/agent/team roster cleanly.

**Implication:** the log tailer is trivial and zero-risk (reading a text file).
The lockfile API is medium effort. Only the live score needs OCR, which is the
single hard/heavy piece — so we isolate it behind a feature flag.

---

## 2. Architecture: one Rust core, many bindings

```
gigi/                         # Cargo workspace
├── Cargo.toml                # [workspace] members
├── crates/
│   ├── gigi-core/            # ❤️ pure Rust logic — NO ffi here
│   │   ├── events.rs         # GameEvent enum + serde (the public data model)
│   │   ├── state.rs          # InfoDB-equivalent: current snapshot + diffing
│   │   ├── logs/
│   │   │   ├── tailer.rs     # notify-based log follow (handles rotation)
│   │   │   └── parser.rs     # ported regexes from Overwolf log_parser.js
│   │   ├── localapi/
│   │   │   ├── lockfile.rs   # read %LocalAppData%\Riot Games\...\lockfile
│   │   │   └── client.rs     # reqwest (accept self-signed) → pregame/coregame
│   │   ├── vision/           # optional, feature = "ocr"
│   │   │   ├── capture.rs    # windows-capture (GPU ID3D11Texture2D)
│   │   │   ├── roi.rs        # crop fixed score/scoreboard rectangles
│   │   │   └── ocr.rs        # Windows.Media.Ocr first; ort backend later
│   │   └── engine.rs         # orchestrates sources → unified event stream
│   │
│   ├── gigi-node/            # napi-rs binding (PRIMARY)
│   │   ├── Cargo.toml        # crate-type = ["cdylib"]
│   │   ├── package.json      # @napi-rs/cli, prebuilt binaries per platform
│   │   └── src/lib.rs        # #[napi] surface → ThreadsafeFunction stream
│   │
│   ├── gigi-ffi/             # C ABI (cbindgen) — for C#, Go, C++, anything [later]
│   └── gigi-py/              # PyO3 / maturin                            [later]
│
├── examples/
│   ├── node-basic/           # const gigi = require('gigi'); gigi.on('event', …)
│   └── rust-cli/             # `cargo run` prints the event stream to stdout
└── PLAN.md
```

### Layering rule
`gigi-core` knows nothing about Node/Python/C. It exposes:
- a blocking/async **`Engine`** with `start()` / `stop()`,
- a **channel of `GameEvent`** (tokio `broadcast` or `mpsc`),
- a **`Snapshot`** getter for current state.

Each binding crate is a *thin* adapter: it owns the runtime and forwards the
event channel into that language's idiomatic primitive.

---

## 3. The public data model (language-agnostic)

One `GameEvent` enum, `serde`-serializable. Cross-language bindings ship it as
JSON (or a native object where cheap). Mirrors Overwolf's `supported_features`
so anyone familiar with GEP feels at home.

```rust
#[derive(Serialize, Clone)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum GameEvent {
    MatchStart { pseudo_match_id: String },
    MatchEnd   { outcome: Option<Outcome> },
    SceneChange { scene: String },                 // MainMenu | ingame | lobby | spectating
    RoundPhase { phase: RoundPhase, round: u32 },  // shopping | combat | end
    Agent      { agent: String },
    Map        { map: String },
    GameMode   { mode: String, custom: bool },
    MatchId    { match_id: String },
    Kill       { headshot: bool },                 // own, from logs (OCR refines later)
    Death,
    Player     { name: String, id: String, server: String },
    Roster     { players: Vec<RosterPlayer> },     // from local API
    Score      { allies: u32, enemies: u32 },      // OCR-only (feature = "ocr")
    Health     { value: u32 },                     // OCR-only
}
```

`Snapshot` = the latest value of every field (the "InfoDB" equivalent), so a
consumer that connects mid-match can read current state immediately.

---

## 4. JavaScript binding (napi-rs) — the headline API

napi-rs `ThreadsafeFunction` streams events from a background Rust thread into a
JS callback (confirmed pattern). Two JS-idiomatic surfaces over the same core:

```js
const { Gigi } = require('gigi');

const gigi = new Gigi({ ocr: false });           // ocr opt-in

// (a) EventEmitter-style
gigi.on('match_start', e => console.log('match', e.pseudoMatchId));
gigi.on('round_phase', e => console.log(e.phase, e.round));
gigi.on('kill', e => hud.bumpKills(e.headshot));

// (b) or async iterator
for await (const ev of gigi.events()) { ... }

// snapshot of current state at any time
const snap = gigi.snapshot();   // { agent, map, mode, round, score?, ... }

await gigi.start();              // begins tailing logs / polling local API
// ...
await gigi.stop();
```

Build/dist: `@napi-rs/cli` produces a `.node` per platform; publish prebuilt
binaries so `npm i gigi` needs no Rust toolchain on the user's machine.
This drops straight into the **aqua** stack — a small Node side-process emits
events your Worker/phone UI consumes.

---

## 4.1 Other languages (Python, C#, Go, C++) — same core, no rewrite

`gigi-core` has zero FFI, so every language binds the identical logic. Two
delivery shapes:

- **Native bindings** where a first-class path exists: **napi-rs** (Node),
  **PyO3/maturin** (Python). Fastest + most idiomatic.
- **One C ABI** (`gigi-ffi` via `cbindgen`) covers **Go, C#, C, C++** and
  anything else with an FFI. Generated `gigi.h` + a `cdylib`/`staticlib`.

### Go specifically — yes, via cgo
Go calls the C ABI through **cgo**:
```go
/*
#cgo LDFLAGS: -lgigi
#include "gigi.h"
*/
import "C"

h := C.gigi_start(C.CString(`{"ocr":false}`))
for {
    // pull-based: block until next event, get a JSON string
    cstr := C.gigi_next_event(h)      // returns char* (owned by gigi)
    ev := C.GoString(cstr)
    C.gigi_free(cstr)
    dispatch(ev)                       // unmarshal JSON in Go
}
```

### C ABI design = **pull-based**, not C function-pointer callbacks
Calling back *into* a managed runtime (Go scheduler, .NET GC) from a foreign
Rust thread is the painful part of cross-language streaming. Avoid it: expose a
**blocking `next_event`** the consumer drains from its own goroutine/thread.

```c
GigiHandle* gigi_start(const char* config_json);   // begin
char*       gigi_next_event(GigiHandle*);          // block→next event as JSON (NULL on stop)
char*       gigi_snapshot(GigiHandle*);            // current state as JSON
void        gigi_stop(GigiHandle*);                // end
void        gigi_free(char*);                      // free returned strings
```
Internally `next_event` just receives from the same `GameEvent` channel. This is
Go/C#/Python-friendly and keeps the ABI tiny and stable (semver it). napi-rs
keeps its richer push API (`ThreadsafeFunction`) since Node handles foreign-thread
callbacks well; the C ABI is the lowest-common-denominator pull interface.
Events crossing the C ABI are **JSON strings** (one `serde_json` encode at the
boundary) — universal and version-tolerant.

## 5. Performance plan (the whole point)

| Concern | Decision | Rationale |
|---|---|---|
| Log following | `notify` (ReadDirectoryChangesW), tail from byte offset | event-driven, ~0 CPU idle; handles rotation |
| Parsing | precompiled regexes (`once_cell`), only run on appended bytes | never rescans the file |
| Async runtime | single `tokio` multi-thread runtime in the binding crate | shared by log + localapi + vision |
| Local API | poll only on state transitions (match found / pregame) | avoid hammering `127.0.0.1` |
| Capture (OCR) | `windows-capture` → GPU `ID3D11Texture2D`, **2 fps**, downscale | same trick as Overwolf; capture stays GPU-side |
| OCR cost | **gate behind log state** — only OCR when scoreboard/tab is up; crop tight ROIs | OCR runs in short bursts, not continuously |
| OCR backend | start `Windows.Media.Ocr` (no deps, ships with OS); upgrade to `ort` + tiny digit model if it's a bottleneck | fastest path first, optimize on measurement |
| Cross-thread → JS | `ThreadsafeFunction` non-blocking + bounded queue | back-pressure, won't stall the event loop |
| Allocation | events are small POD; reuse buffers for ROI readback | avoid per-frame churn |

Target footprint with OCR **off**: effectively free (one file watcher + occasional
localhost GET). With OCR **on**: a few % CPU/GPU in bursts, matching Overwolf.

---

## 6. Build phases (milestones)

**Phase 0 — Workspace & CI**
- Cargo workspace, `gigi-core` + `gigi-node` skeletons.
- napi-rs `package.json`, GitHub Actions matrix for prebuilt `.node` (win x64/arm64).
- `examples/rust-cli` prints the event stream.

**Phase 1 — Log tailer + parser (the free 70%)**  ← biggest value, lowest risk
- `logs/tailer.rs` (notify + offset + rotation).
- `logs/parser.rs`: port every regex from Overwolf `log_parser.js`
  (match start/end, agent, map, mode, match id, round phase/number, player,
  server, shop, own kill/death VO lines).
- `engine.rs` wires tailer→parser→event channel + `Snapshot`.
- `gigi-node`: `Gigi` class, `on()` / `events()` / `snapshot()` / `start()` / `stop()`.
- **Deliverable:** `npm i` → live match/agent/map/round/K-D events. No Overwolf.

**Phase 2 — Local client API (roster)**
- `localapi/lockfile.rs` + `localapi/client.rs` (reqwest, accept invalid cert,
  entitlements + region, `pre-game` / `core-game` roster).
- Emit `Roster` events with players/agents/teams.
- Reference prior art: `techchrism/valorant-log-endpoint-scraper`, `valclient.py`.

**Phase 3 — Vision (live score) — feature = "ocr", opt-in**
- `vision/capture.rs` (`windows-capture`), `roi.rs` (per-map score rectangles),
  `ocr.rs` (`Windows.Media.Ocr`).
- Gate strictly behind Phase-1 log state (only when scoreboard/tab open).
- Emit `Score` / `Health`. Benchmark; if hot, add `ort` digit-classifier backend.

**Phase 4 — More bindings & packaging**
- `gigi-ffi` (cbindgen C ABI) → C#/P-Invoke, C++.
- `gigi-py` (PyO3/maturin) wheels.
- Docs, versioned event schema, semver the C ABI.

---

## 7. Key dependencies (all current/healthy)

- **napi-rs** (`napi`, `napi-derive`, `@napi-rs/cli`) — Node binding, ThreadsafeFunction.
- **windows-capture** (MIT, ~481★, active) — GPU Graphics.Capture; OCR phase only.
- **windows** crate — `Windows.Media.Ocr`, Win32 interop.
- **notify** — log file watching.
- **reqwest** + **rustls** (or native-tls) with invalid-cert accept — local API.
- **tokio**, **serde/serde_json**, **regex**, **once_cell**.
- Optional: **ort** (ONNX Runtime) — fast digit OCR backend.

---

## 8. Risk / legality notes

- Log tailing + reading the local `127.0.0.1` API are read-only and historically
  ban-safe (community consensus; same surface Overwolf and trackers use).
- **No memory reading, no injection, no input automation** — keep it read-only.
- Do **not** turn live data into real-time tactical assistance (Riot bans that
  class of tool). Scoreboard/HUD mirroring for overlays/companions is the
  accepted use.
- OCR reads our *own* screen — no game-process interaction.

---

## 9. Open questions for the build

1. Node-only first, or stand up the `gigi-ffi` C ABI early for a Go / C# consumer too?
2. Live score (OCR) in scope now, or ship Phases 1–2 and treat OCR as v2?
3. Event delivery preference in JS: EventEmitter, async iterator, or both?
4. Distribute as a public npm package or vendor it inside the aqua repo?
