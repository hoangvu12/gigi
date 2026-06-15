//! gigi-core — pure-Rust live game-state for Valorant.
//!
//! This crate tails `%LocalAppData%\VALORANT\Saved\Logs\ShooterGame.log`, ports
//! every regex Overwolf's GEP runs on that file, replicates its stateful
//! round/match logic, and emits a unified stream of [`GameEvent`]s plus a
//! current-state [`Snapshot`]. It contains **no FFI** — language bindings
//! (`gigi-node`, etc.) are thin adapters over [`Engine`].
//!
//! It is strictly **read-only**: it only reads a text file Riot writes. No memory
//! reading, no injection, no input automation (see `reference/overwolf-source.md`).

pub mod engine;
pub mod events;
pub mod localapi;
pub mod logs;
pub mod state;
/// Vision / OCR (Phase 3). The pure geometry + digit-parsing helpers always
/// compile (and are unit-tested in the default build); the screen-capture and
/// `Windows.Media.Ocr` machinery is gated behind `feature = "ocr"`.
pub mod vision;

pub use engine::{default_log_path, Engine, EngineConfig};
pub use events::{GameEvent, Outcome, RosterPlayer, RoundPhase, ShopAction, Team};
pub use state::Snapshot;
