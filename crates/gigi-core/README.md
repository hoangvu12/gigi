# gigi-core

Pure-Rust live **Valorant** game-state — match lifecycle, round phase, agent,
map, mode, match id, player identity, shop, local-player kills/deaths, live
**roster** + **episode/act**, and (opt-in OCR) precise **score** + **health** —
**without Overwolf**, by tailing Valorant's own `ShooterGame.log` and the local
`127.0.0.1` client API.

Strictly **read-only**: no memory reading, no injection, no input automation, no
*mutating* API calls. **No FFI** — language bindings are thin adapters over
[`Engine`].

This is the Rust core. For Node.js use the
[`@hoangvu12/gigi`](https://www.npmjs.com/package/@hoangvu12/gigi) napi binding.
For a Tauri app, depend on this crate directly in `src-tauri` (the npm addon
can't load in a webview).

## Usage

```toml
[dependencies]
gigi-core = "0.1"
# with the screen-capture OCR vision layer (Windows only):
# gigi-core = { version = "0.1", features = ["ocr"] }
```

```rust
use gigi_core::{Engine, EngineConfig};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let engine = Engine::new(EngineConfig {
        ocr: false, // set true for precise score + health (Windows, needs `ocr` feature)
        ..Default::default()
    });

    let mut rx = engine.subscribe();   // tokio broadcast::Receiver<GameEvent>
    engine.start()?;

    while let Ok(ev) = rx.recv().await {
        println!("{ev:?}");            // GameEvent serializes to { type, data }
    }
    Ok(())
}
```

`engine.snapshot()` returns the current `Snapshot` of every field at once, so a
consumer attaching mid-match is immediately current.

## Features

- **`ocr`** (off by default, **Windows-only**) — live `score` + `health` read off
  your own screen via `windows-capture` at ~2 fps, gated on match/round state.
  Bundles a pure-Rust ONNX digit classifier (`tract`, no native runtime → still
  FFI-free) with `Windows.Media.Ocr` as a runtime-selectable fallback.

The bare crate (default) has no native/FFI dependencies.

## Caveats

`kill`/`death`/`headshot` are approximate (from agent voice-line log lines);
`team` side is best-effort; without OCR `score` is coarse, `health` is
unavailable, and `outcome` is `null`. Identity values (`agent`, `map`) are Riot
internal codenames — resolve via valorant-api.com.

## License

MIT.
