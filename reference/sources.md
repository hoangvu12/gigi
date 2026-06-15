# Sources & external references

Captured 2026-06-15. All Valorant-internal facts are **unofficial /
reverse-engineered** and can break on any patch.

## Primary (what we reverse-engineered)
- **Overwolf Valorant GEP extension source** — local install, unobfuscated JS:
  `%LocalAppData%\Overwolf\Extensions\ggfmakpbllghoepnmfelddbminamnbmfelbahfdp\306.0.13\games\valorant\`
  (see `overwolf-source.md`). This is where `log-events.md`, `supported-features.md`,
  and `vision-ocr.md` come from.

## Official-ish docs
- Overwolf public Valorant GEP feature list (event/info schema, agent/rank/weapon
  tables, payload examples):
  https://dev.overwolf.com/ow-native/live-game-data-gep/supported-games/valorant/
- Overwolf GEP intro / `overwolf.games.events` API (confirms GEP only runs inside
  the Overwolf runtime — why we're replacing it):
  https://dev.overwolf.com/ow-native/live-game-data-gep/live-game-data-gep-intro/
- Riot official Valorant API (static content + post-game only; no live state):
  https://developer.riotgames.com/docs/valorant

## Community API docs (local 127.0.0.1 / glz / pd)
- techchrism Valorant API docs (lockfile, local-help, core-game, pregame,
  match-details, presence): https://valapidocs.techchrism.me/
  - current-game match (verified: roster only, no score):
    https://valapidocs.techchrism.me/endpoint/current-game-match
  - local help: https://valapidocs.techchrism.me/endpoint/local-help
- techchrism/valorant-log-endpoint-scraper (scrape glz/pd endpoints out of logs):
  https://github.com/techchrism/valorant-log-endpoint-scraper
- valclient.py (Python local API client, good endpoint reference):
  https://github.com/colinhartigan/valclient.py
- valorant-api.com (static assets + internal→display name maps + client version):
  https://valorant-api.com  (e.g. `/v1/version`, `/v1/agents`, `/v1/maps`)
- Henrik-3/unofficial-valorant-api (hosted stats/match-history, not live/local):
  https://github.com/Henrik-3/unofficial-valorant-api

## Rust / binding stack
- napi-rs (Node binding; ThreadsafeFunction streams events from a bg thread):
  https://napi.rs/  · docs id `/napi-rs/napi-rs`
  - ThreadsafeFunction concept: https://napi.rs/docs/concepts/threadsafe-function
- windows-capture (GPU Graphics.Capture, MIT, active, ~481★):
  https://github.com/NiiightmareXD/windows-capture
- windows crate (`Windows.Media.Ocr`, Win32 interop): https://github.com/microsoft/windows-rs
- notify (filesystem watch / log tail): https://github.com/notify-rs/notify
- ort (ONNX Runtime, optional fast digit OCR): https://github.com/pykeio/ort
- reqwest (local API HTTP, accept self-signed): https://github.com/seanmonstar/reqwest
- PyO3 / maturin (Python binding): https://github.com/PyO3/pyo3
- cbindgen (C ABI header gen for C#/C++/Go-cgo): https://github.com/mozilla/cbindgen
- csbindgen (optional, Rust→C# bindings): https://github.com/Cysharp/csbindgen

## Binding-per-language summary
| Language | Mechanism | Crate/tool |
|---|---|---|
| JavaScript/Node | Node-API native addon | napi-rs (primary) |
| Python | native extension | PyO3 + maturin |
| C# / .NET | C ABI + P/Invoke | cbindgen (+ csbindgen) |
| Go | C ABI + cgo | cbindgen → `import "C"` |
| C / C++ | C ABI directly | cbindgen |
