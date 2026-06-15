//! Local Riot Client API — the clean source for the live **roster**
//! (players / agents / teams) that OCR can't give cleanly (Phase 2).
//!
//! Strictly read-only and event-driven (Performance Principle 1): the engine
//! fires a [`Trigger`] when the log signals a match/pregame transition, and the
//! poller fetches the roster **once** per match — never on a timer. gigi calls
//! no mutating endpoints (agent lock, dodge, party ops).
//!
//! Flow: read the lockfile → HTTP-Basic to `127.0.0.1:{port}` for entitlements →
//! GLZ `core-game`/`pregame` for the roster (region/shard discovered from the
//! log) → resolve agent names + player names → emit [`crate::events::GameEvent::Roster`].

pub mod client;
pub mod lockfile;
pub mod poller;

/// A request sent by the engine to the poller on relevant log events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// A match/pregame transition was detected; refresh roster + season.
    Refresh,
    /// A round ended; refresh the coarse presence-based score.
    Score,
}
