# Using gigi in a Tauri app (Rust)

A Tauri app has a **Rust backend** (`src-tauri`) and a **webview frontend**
(WebView2 on Windows — a browser, *not* Node.js). So:

- ❌ The npm package `@hoangvu12/gigi` will **not** work in the Tauri frontend —
  it's a Node.js native (`.node`) addon and the webview has no Node runtime.
- ✅ Depend on the **`gigi-core` Rust crate** in `src-tauri`, run the `Engine` on
  the backend, and forward `GameEvent`s to the frontend with Tauri's event
  system. This is also faster (no Node bridge) and gives you OCR for free.

This is Tauri v2. For v1 the only differences are `app.emit_all(...)` instead of
`app.emit(...)` and the slightly different builder API.

## 1. Add the dependency

In `src-tauri/Cargo.toml`. Pick whichever source you use for gigi:

```toml
[dependencies]
tauri = { version = "2", features = [] }
tokio = { version = "1", features = ["rt-multi-thread", "macros", "sync"] }
serde_json = "1"

# From crates.io (recommended):
gigi-core = { version = "0.1", features = ["ocr"] }

# …or a local checkout:
# gigi-core = { path = "../../gigi/crates/gigi-core", features = ["ocr"] }

# …or git:
# gigi-core = { git = "https://github.com/hoangvu12/gigi", features = ["ocr"] }
```

Drop `features = ["ocr"]` if you don't want the screen-capture vision layer
(then `score` stays coarse and `health` is unavailable, but the crate has zero
native deps). OCR is Windows-only.

## 2. Backend glue (`src-tauri/src/lib.rs`)

Hold the `Engine` in Tauri-managed state, pump its broadcast stream onto the
frontend as a `gigi://event`, and expose `snapshot` / `start` / `stop` commands.
`GameEvent` already serializes to `{ type, data }`, so the frontend gets the same
shape the JS library emits.

```rust
use std::sync::Arc;
use gigi_core::{Engine, EngineConfig, GameEvent};
use tauri::{AppHandle, Emitter, Manager, State};

struct GigiState(Arc<Engine>);

#[tauri::command]
fn gigi_start(state: State<GigiState>) -> Result<(), String> {
    state.0.start().map_err(|e| e.to_string())
}

#[tauri::command]
fn gigi_stop(state: State<GigiState>) {
    state.0.stop();
}

#[tauri::command]
fn gigi_snapshot(state: State<GigiState>) -> serde_json::Value {
    serde_json::to_value(state.0.snapshot()).unwrap()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let engine = Arc::new(Engine::new(EngineConfig {
                ocr: true,          // precise score + health (Windows only)
                ..Default::default()
            }));

            // Subscribe BEFORE start() so no early events are missed.
            let mut rx = engine.subscribe();
            let handle: AppHandle = app.handle().clone();

            // Pump engine events -> frontend. The Engine tails on its own
            // thread; this task just forwards from the broadcast channel.
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            // ev is { type, data }; emit the typed event…
                            let _ = handle.emit("gigi://event", &ev);
                            // …and optionally a snapshot refresh signal:
                            if matches!(ev, GameEvent::Score { .. } | GameEvent::Health { .. }) {
                                // frontend can re-pull snapshot if it wants
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break, // channel closed
                    }
                }
            });

            app.manage(GigiState(engine));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![gigi_start, gigi_stop, gigi_snapshot])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
```

> The `GameEvent::Score { .. }` match arms above are illustrative — see
> `crates/gigi-core/src/events.rs` for the full enum, or just forward every
> event blindly and let the frontend filter by `ev.type`.

## 3. Frontend (any framework)

```js
import { listen } from '@tauri-apps/api/event';
import { invoke } from '@tauri-apps/api/core';

await listen('gigi://event', ({ payload }) => {
  // payload is { type, data } — same shape as the npm library
  console.log(payload.type, payload.data);
  if (payload.type === 'health') updateHp(payload.data.value);
  if (payload.type === 'score')  updateScore(payload.data.allies, payload.data.enemies);
});

await invoke('gigi_start');
const snapshot = await invoke('gigi_snapshot');
// later: await invoke('gigi_stop');
```

## Notes

- **OCR is opt-in and Windows-only.** Build without `features = ["ocr"]` for a
  dependency-free backend (log + local-API only). With it on, gigi captures its
  own window at ~2 fps, gated on match/round state.
- **Threading**: the `Engine` owns its own OS threads for tailing / local-API /
  vision; you only need one async task to drain `subscribe()`. `subscribe()`
  returns a fresh receiver each call, so you can have several consumers.
- **`from_start: true`** in `EngineConfig` replays existing log history before
  going live — handy if the app launches mid-match.
```
