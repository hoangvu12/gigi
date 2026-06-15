//! The current-state snapshot — gigi's "InfoDB" equivalent.
//!
//! Holds the latest value of every field so a consumer that attaches mid-match
//! can read current state immediately, and so the engine can diff against it and
//! coalesce duplicate info updates (Performance Principle 6).

use serde::Serialize;

use crate::events::{Outcome, RosterPlayer, RoundPhase, Team};

/// The latest value of every tracked field. Cheap to clone (small POD + a few
/// short strings). Serializes to a flat JSON object with snake_case keys.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Snapshot {
    // --- me ---
    pub player_name: Option<String>,
    pub player_id: Option<String>,
    pub server: Option<String>,
    /// GLZ region (e.g. `ap`) discovered from glz URLs in the log.
    pub region: Option<String>,
    /// Shard (e.g. `ap`) discovered from glz/pd URLs in the log.
    pub shard: Option<String>,
    /// Selected agent, stored as the raw internal codename (compared
    /// case-insensitively for VO kill/death matching).
    pub agent: Option<String>,

    // --- game_info ---
    pub scene: Option<String>,
    pub state: Option<String>,

    // --- match_info ---
    pub pseudo_match_id: Option<String>,
    pub match_id: Option<String>,
    pub map: Option<String>,
    pub game_mode: Option<String>,
    pub game_mode_custom: bool,
    pub round_number: u32,
    pub round_phase: Option<RoundPhase>,
    pub team: Option<Team>,
    pub match_started: bool,
    pub outcome: Option<Outcome>,

    // --- kill/death (local, from VO lines) ---
    pub kills: u32,
    pub deaths: u32,
    pub headshots: u32,

    // --- roster (local client API, Phase 2) ---
    pub roster: Vec<RosterPlayer>,
    /// Current episode name (e.g. `V26`) from the content service.
    pub episode: Option<String>,
    /// Current act name (e.g. `ACT III`) from the content service.
    pub act: Option<String>,
    /// Local-team round score. Coarse from presence (Phase 2) until OCR sets a
    /// precise value (Phase 3); see `score_precise`.
    pub score_allies: Option<u32>,
    pub score_enemies: Option<u32>,
    /// `true` once the OCR vision layer has written a precise score; the coarse
    /// presence poller then stops overwriting it (Phase 3).
    pub score_precise: bool,

    // --- vision / OCR (Phase 3, feature = "ocr") ---
    /// Local player's current health (0–100), read from the HUD by OCR.
    pub health: Option<u32>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            player_name: None,
            player_id: None,
            server: None,
            region: None,
            shard: None,
            agent: None,
            scene: None,
            state: None,
            pseudo_match_id: None,
            match_id: None,
            map: None,
            game_mode: None,
            game_mode_custom: false,
            // Riot/Overwolf treat the opening round as 1.
            round_number: 1,
            round_phase: None,
            team: None,
            match_started: false,
            outcome: None,
            kills: 0,
            deaths: 0,
            headshots: 0,
            roster: Vec::new(),
            episode: None,
            act: None,
            score_allies: None,
            score_enemies: None,
            score_precise: false,
            health: None,
        }
    }
}
