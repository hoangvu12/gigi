//! The public, language-agnostic data model.
//!
//! One [`GameEvent`] enum, `serde`-serializable as adjacently-tagged JSON
//! (`{"type": "...", "data": {...}}`). Mirrors Overwolf's `supported_features`
//! so anyone familiar with GEP feels at home. Unit variants serialize without a
//! `data` field, e.g. `{"type":"death"}`.

use serde::{Deserialize, Serialize};

/// One player in the live roster (from the local client API, Phase 2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RosterPlayer {
    /// PUUID (`Subject`).
    pub id: String,
    /// `"GameName#TagLine"` when resolvable via name-service (else `None`,
    /// e.g. when the player is incognito).
    pub name: Option<String>,
    /// Resolved agent display name (falls back to the raw `character_id`).
    pub character: Option<String>,
    /// Raw agent UUID (`CharacterID`); empty in pregame until locked in.
    pub character_id: Option<String>,
    /// `"Blue"` / `"Red"` (`TeamID`).
    pub team: Option<String>,
    /// Agent locked in (always true in core-game; reflects selection in pregame).
    pub locked: bool,
    /// This is the local player.
    pub local: bool,
    /// On the local player's team (excludes the local player).
    pub teammate: bool,
    /// Hides their name in-client (`PlayerIdentity.Incognito`).
    pub incognito: bool,
}

/// Phase of the current round.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoundPhase {
    /// Pre-round buy phase (`Gameplay started at local time 0.0…`).
    Shopping,
    /// Live round (`Gameplay started at local time > 10`).
    Combat,
    /// A round just ended (`OnRoundEnded for round 'N'`).
    End,
    /// The whole match ended (`Reconcile … MainMenu`).
    GameEnd,
}

/// Which side the local team is currently playing.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Team {
    Attack,
    Defense,
}

/// Match outcome for the local team (requires score; OCR-only in Phase 1 so
/// currently always `None` at match end).
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Victory,
    Defeat,
    Draw,
}

/// Pre-round shop screen open/close.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ShopAction {
    Open,
    Close,
}

/// A single live game-state event. Emitted only when the underlying state
/// actually changes (duplicates are coalesced against the [`Snapshot`]).
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum GameEvent {
    /// A match has begun. `pseudo_match_id` is a gigi-generated UUID (NOT Riot's).
    MatchStart { pseudo_match_id: String },
    /// The match has ended. `outcome` is derived from score (OCR-only → `None` here).
    MatchEnd { outcome: Option<Outcome> },
    /// Scene changed (a map codename, or `"MainMenu"`).
    SceneChange { scene: String },
    /// Round phase changed, with the current round number.
    RoundPhase { phase: RoundPhase, round: u32 },
    /// The current round number changed.
    RoundNumber { round: u32 },
    /// Selected agent changed (internal codename, e.g. `Clay` = Raze).
    Agent { agent: String },
    /// Map changed (internal codename, e.g. `Ascent`, `Port` = Icebox).
    Map { map: String },
    /// Game mode changed (lowercased codename, e.g. `bomb`, `quickbomb`).
    GameMode { mode: String, custom: bool },
    /// The official Riot match UUID became known.
    MatchId { match_id: String },
    /// Internal match state machine (`WaitingToStart`/`InProgress`/`WaitingToPostMatch`).
    MatchState { state: String },
    /// Local team switched side at the half / in overtime.
    Team { team: Team },
    /// Local player got a kill (from agent voice-line log; approximate).
    Kill { headshot: bool },
    /// Local player died (VO-line, only during `combat`).
    Death,
    /// Local player got a headshot kill (VO-line).
    Headshot,
    /// Pre-round shop screen opened/closed.
    Shop { action: ShopAction },
    /// Local-player identity update. Only the field(s) that changed are `Some`.
    Player {
        name: Option<String>,
        id: Option<String>,
        server: Option<String>,
    },
    /// Live roster (players/agents/teams) from the local client API (Phase 2).
    Roster { players: Vec<RosterPlayer> },
    /// Current episode/act from the content service (Phase 2).
    Season {
        episode: Option<String>,
        act: Option<String>,
    },
    /// Live round score for the local team. Coarse (presence blob, Phase 2) until
    /// OCR is enabled, then **precise** — the vision layer overrides the coarse
    /// value and this carries the screen-read score (Phase 3, `feature = "ocr"`).
    Score { allies: u32, enemies: u32 },
    /// Local player's current health (0–100), read from the HUD by OCR
    /// (Phase 3, `feature = "ocr"`). Emitted only on change, during `combat`.
    Health { value: u32 },
}
