//! The regex port of Overwolf `log_parser.js` (v306.0.13).
//!
//! Every matcher from `reference/log-events.md` lives here, including the three
//! VO-line kill/death/headshot parsers that are dormant in Overwolf 306.0.13 but
//! which gigi re-enables as a free, OCR-less kill/death signal.
//!
//! Performance (Principle 2):
//! * Regexes are compiled **once** via `once_cell::Lazy`.
//! * A single `RegexSet` pass cheaply finds *which* patterns hit; most log lines
//!   match nothing, so the negative path is one set scan and an early return.
//! * Capture-extracting regexes run only for the indices that matched.
//! * [`parse`] writes into a caller-owned buffer — no per-line allocation on the
//!   no-match path, and `String`s are only built when an item actually fires.
//!
//! Note: Rust's `regex` crate has no lookbehind, so the command-line
//! `-ares-deployment=` source (Overwolf's `(?<=-ares-deployment\=)\S*`) is
//! rewritten here as a capture group; see [`parse_ares_deployment`]. That source
//! is the process command line, not the log, so the engine doesn't call it on log
//! lines — it's provided for the CMD source path.

use once_cell::sync::Lazy;
use regex::{Regex, RegexSet};

/// A raw parsed item — one regex hit, before stateful interpretation. The engine
/// turns these into [`crate::events::GameEvent`]s and snapshot mutations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Raw {
    /// `Reconcile called with the current state: InGame`
    MatchStartSignal,
    /// `Reconcile called with the current state: MainMenu`
    MatchEndSignal,
    /// PUUID from `Logged in user changed`.
    PlayerId(String),
    /// `"Name#tag"` from `?Name=…#tag`.
    PlayerName(String),
    /// Region/shard from `/regions/<x>`.
    Server(String),
    /// Agent internal codename from `Current character: Default__<X>_PC_C`.
    Agent(String),
    /// Game-mode codename (lowercased) from `/Game/GameModes/<x>`.
    GameMode(String),
    /// Official Riot match UUID from `MatchId:`.
    MatchId(String),
    /// Raw `Map Name:` value, for the scene state machine.
    Scene(String),
    /// Raw `Map Name:` value, for the map field (filtered downstream).
    MapName(String),
    /// Buy phase began (`Gameplay started at local time 0.0…`).
    RoundPhaseShopping,
    /// Live round began (`Gameplay started at local time > 10`).
    RoundPhaseCombat,
    /// `OnRoundEnded for round 'N'` — carries the parsed round index `N`.
    RoundEnded(u32),
    /// `Replicated NetServerMaxTickRate: '128'` — round-number resync heartbeat.
    RoundNumberHeartbeat,
    ShopOpen,
    ShopClose,
    /// VO kill line — carries the captured agent codename (lowercased).
    Kill(String),
    /// VO death line — carries the captured agent codename (lowercased).
    Death(String),
    /// VO headshot line — carries the captured agent codename (lowercased).
    Headshot(String),
    /// Internal match state (`WaitingToStart`/`InProgress`/`WaitingToPostMatch`).
    State(String),
    /// GLZ endpoint URL → `(region, shard)`, for the local client API.
    GlzInfo { region: String, shard: String },
    /// PD endpoint URL → `shard`, for the local client API.
    PdShard(String),
}

// --- Pattern table -----------------------------------------------------------
// One source of truth: the RegexSet and the individual capture regexes are both
// built from these strings, so the set indices below can never drift.

const P_MATCH_START: usize = 0;
const P_MATCH_END: usize = 1;
const P_PLAYER_ID: usize = 2;
const P_PLAYER_NAME: usize = 3;
const P_SERVER: usize = 4;
const P_AGENT: usize = 5;
const P_GAME_MODE: usize = 6;
const P_MATCH_ID: usize = 7;
const P_MAP_NAME: usize = 8;
const P_ROUND_SHOPPING: usize = 9;
const P_ROUND_COMBAT: usize = 10;
const P_ROUND_ENDED: usize = 11;
const P_ROUND_HEARTBEAT: usize = 12;
const P_SHOP_OPEN: usize = 13;
const P_SHOP_CLOSE: usize = 14;
const P_STATE_WAITING: usize = 15;
const P_STATE_INPROGRESS: usize = 16;
const P_STATE_POSTMATCH: usize = 17;
const P_VO_KILL: usize = 18;
const P_VO_DEATH: usize = 19;
const P_VO_HEADSHOT: usize = 20;
const P_GLZ: usize = 21;
const P_PD: usize = 22;

const PATTERNS: [&str; 23] = [
    // 0  match start
    r"Reconcile called with the current state: InGame",
    // 1  match end
    r"Reconcile called with the current state: MainMenu",
    // 2  player id (PUUID)
    r"(?i)Logged in user changed:\s*([a-f0-9-]{36})",
    // 3  player name#tag
    r"\?Name=([^?\s]+).*#(\d+)",
    // 4  server / region
    r"(?i)/regions/([a-zA-Z0-9_-]+)",
    // 5  agent
    r"(?i)Current character:\s+Default__([A-Za-z0-9]+)_PC_C",
    // 6  game mode
    r"(?i)/Game/GameModes/([^/\s]+)",
    // 7  match id
    r"(?i)MatchId:\s*([a-f0-9-]{36})",
    // 8  map name (drives both scene + map)
    r"(?i)Map Name:\s*([^|\]]+)",
    // 9  round phase: shopping (server time exactly 0)
    r"(?i)Gameplay started at local time\s+([\d.]+)\s+\(server time 0\.000000\)",
    // 10 round phase: combat (any gameplay-started; value checked downstream)
    r"(?i)Gameplay started at local time\s+([\d.]+)\s+\(server time",
    // 11 round ended
    r"(?i)OnRoundEnded for round\s+'(\d+)'",
    // 12 round-number heartbeat
    r"LogShooterGameState:\s+Replicated NetServerMaxTickRate:\s*'128'",
    // 13 shop open
    r"(?i)Opening\s+WBP_Screen_PreRoundShopContainer_C",
    // 14 shop close
    r"(?i)Closing\s+WBP_Screen_PreRoundShopContainer_C",
    // 15 state -> WaitingToStart
    r"current state: TransitionToInGame.*No action taken",
    // 16 state -> InProgress
    r"current state: TransitionToInGame and new state: InGame",
    // 17 state -> WaitingToPostMatch
    r"current state: InGame.*Scheduling a reconcile",
    // 18 VO kill
    r"(?i)Play_VO_([A-Za-z0-9]+)_E02_Kill",
    // 19 VO death
    r"(?i)Play_VO_([A-Za-z0-9]+)_DeathEffort",
    // 20 VO headshot
    r"(?i)Play_VO_([A-Za-z0-9]+)(?:_E\d+)?_HeadshotKill(?:_\d+)?",
    // 21 GLZ endpoint -> region, shard
    r"(?i)glz-([a-z0-9-]+)-1\.([a-z0-9]+)\.a\.pvp\.net",
    // 22 PD endpoint -> shard
    r"(?i)\bpd\.([a-z0-9]+)\.a\.pvp\.net",
];

static SET: Lazy<RegexSet> = Lazy::new(|| RegexSet::new(PATTERNS).expect("valid regex set"));

macro_rules! re {
    ($name:ident, $idx:expr) => {
        static $name: Lazy<Regex> = Lazy::new(|| Regex::new(PATTERNS[$idx]).expect("valid regex"));
    };
}

re!(RE_PLAYER_ID, P_PLAYER_ID);
re!(RE_PLAYER_NAME, P_PLAYER_NAME);
re!(RE_SERVER, P_SERVER);
re!(RE_AGENT, P_AGENT);
re!(RE_GAME_MODE, P_GAME_MODE);
re!(RE_MATCH_ID, P_MATCH_ID);
re!(RE_MAP_NAME, P_MAP_NAME);
re!(RE_ROUND_SHOPPING, P_ROUND_SHOPPING);
re!(RE_ROUND_COMBAT, P_ROUND_COMBAT);
re!(RE_ROUND_ENDED, P_ROUND_ENDED);
re!(RE_VO_KILL, P_VO_KILL);
re!(RE_VO_DEATH, P_VO_DEATH);
re!(RE_VO_HEADSHOT, P_VO_HEADSHOT);
re!(RE_GLZ, P_GLZ);
re!(RE_PD, P_PD);

/// Parse one log line, appending any [`Raw`] items to `out`.
///
/// `out` is caller-owned and is **not** cleared here (the engine clears it once
/// per line), so the no-match path performs zero allocation.
pub fn parse(line: &str, out: &mut Vec<Raw>) {
    let matches = SET.matches(line);
    if !matches.matched_any() {
        return;
    }

    for idx in matches.iter() {
        match idx {
            P_MATCH_START => out.push(Raw::MatchStartSignal),
            P_MATCH_END => out.push(Raw::MatchEndSignal),
            P_PLAYER_ID => {
                if let Some(c) = RE_PLAYER_ID.captures(line) {
                    out.push(Raw::PlayerId(c[1].to_string()));
                }
            }
            P_PLAYER_NAME => {
                if let Some(c) = RE_PLAYER_NAME.captures(line) {
                    out.push(Raw::PlayerName(format!("{}#{}", &c[1], &c[2])));
                }
            }
            P_SERVER => {
                if let Some(c) = RE_SERVER.captures(line) {
                    out.push(Raw::Server(c[1].to_string()));
                }
            }
            P_AGENT => {
                if let Some(c) = RE_AGENT.captures(line) {
                    out.push(Raw::Agent(c[1].to_string()));
                }
            }
            P_GAME_MODE => {
                if let Some(c) = RE_GAME_MODE.captures(line) {
                    out.push(Raw::GameMode(c[1].to_lowercase()));
                }
            }
            P_MATCH_ID => {
                if let Some(c) = RE_MATCH_ID.captures(line) {
                    out.push(Raw::MatchId(c[1].to_string()));
                }
            }
            P_MAP_NAME => {
                if let Some(c) = RE_MAP_NAME.captures(line) {
                    let v = c[1].trim().to_string();
                    out.push(Raw::Scene(v.clone()));
                    out.push(Raw::MapName(v));
                }
            }
            P_ROUND_SHOPPING => {
                if let Some(c) = RE_ROUND_SHOPPING.captures(line) {
                    // Overwolf: shopping iff the local time starts with "0.0".
                    if c[1].starts_with("0.0") {
                        out.push(Raw::RoundPhaseShopping);
                    }
                }
            }
            P_ROUND_COMBAT => {
                if let Some(c) = RE_ROUND_COMBAT.captures(line) {
                    // Overwolf: combat iff local time > 10.
                    if c[1].parse::<f64>().map(|t| t > 10.0).unwrap_or(false) {
                        out.push(Raw::RoundPhaseCombat);
                    }
                }
            }
            P_ROUND_ENDED => {
                if let Some(c) = RE_ROUND_ENDED.captures(line) {
                    if let Ok(n) = c[1].parse::<u32>() {
                        out.push(Raw::RoundEnded(n));
                    }
                }
            }
            P_ROUND_HEARTBEAT => out.push(Raw::RoundNumberHeartbeat),
            P_SHOP_OPEN => out.push(Raw::ShopOpen),
            P_SHOP_CLOSE => out.push(Raw::ShopClose),
            P_STATE_WAITING => out.push(Raw::State("WaitingToStart".to_string())),
            P_STATE_INPROGRESS => out.push(Raw::State("InProgress".to_string())),
            P_STATE_POSTMATCH => out.push(Raw::State("WaitingToPostMatch".to_string())),
            P_VO_KILL => {
                if let Some(c) = RE_VO_KILL.captures(line) {
                    out.push(Raw::Kill(c[1].to_lowercase()));
                }
            }
            P_VO_DEATH => {
                if let Some(c) = RE_VO_DEATH.captures(line) {
                    out.push(Raw::Death(c[1].to_lowercase()));
                }
            }
            P_VO_HEADSHOT => {
                if let Some(c) = RE_VO_HEADSHOT.captures(line) {
                    out.push(Raw::Headshot(c[1].to_lowercase()));
                }
            }
            P_GLZ => {
                if let Some(c) = RE_GLZ.captures(line) {
                    out.push(Raw::GlzInfo {
                        region: c[1].to_lowercase(),
                        shard: c[2].to_lowercase(),
                    });
                }
            }
            P_PD => {
                if let Some(c) = RE_PD.captures(line) {
                    out.push(Raw::PdShard(c[1].to_lowercase()));
                }
            }
            _ => {}
        }
    }
}

/// Extract the server/shard from a Valorant process command line.
///
/// Overwolf reads `(?<=-ares-deployment\=)\S*`; Rust's `regex` has no lookbehind,
/// so we use a capture group instead. This is the **CMD** source (faster/earlier
/// than the `/regions/` log line) — the engine doesn't run it on log lines.
pub fn parse_ares_deployment(command_line: &str) -> Option<String> {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"-ares-deployment=(\S+)").unwrap());
    RE.captures(command_line).map(|c| c[1].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_one(line: &str) -> Vec<Raw> {
        let mut out = Vec::new();
        parse(line, &mut out);
        out
    }

    #[test]
    fn no_match_is_empty() {
        assert!(parse_one("LogTemp: some unrelated line").is_empty());
    }

    #[test]
    fn match_lifecycle() {
        assert_eq!(
            parse_one("[..] Reconcile called with the current state: InGame."),
            vec![Raw::MatchStartSignal]
        );
        assert_eq!(
            parse_one("[..] Reconcile called with the current state: MainMenu"),
            vec![Raw::MatchEndSignal]
        );
    }

    #[test]
    fn identity() {
        assert_eq!(
            parse_one("Logged in user changed: 96f3b9fc-ee12-5f72-9f87-e33e616db9bb"),
            vec![Raw::PlayerId("96f3b9fc-ee12-5f72-9f87-e33e616db9bb".into())]
        );
        assert_eq!(
            parse_one("…?Name=Phantom.tag.gg?foo bar #1234 baz"),
            vec![Raw::PlayerName("Phantom.tag.gg#1234".into())]
        );
        assert_eq!(parse_one("…/regions/ap/…"), vec![Raw::Server("ap".into())]);
    }

    #[test]
    fn agent_map_mode_matchid() {
        assert_eq!(
            parse_one("Current character: Default__Grenadier_PC_C"),
            vec![Raw::Agent("Grenadier".into())]
        );
        // One "Map Name:" line yields both a Scene and a MapName raw.
        assert_eq!(
            parse_one("LogMapLoad: Map Name: Ascent |Something"),
            vec![Raw::Scene("Ascent".into()), Raw::MapName("Ascent".into())]
        );
        assert_eq!(
            parse_one("…/Game/GameModes/QuickBomb/…"),
            vec![Raw::GameMode("quickbomb".into())]
        );
        assert_eq!(
            parse_one("MatchId: a1d1c677-1e17-47af-8959-1500e82bbca4"),
            vec![Raw::MatchId("a1d1c677-1e17-47af-8959-1500e82bbca4".into())]
        );
    }

    #[test]
    fn round_phases() {
        // Shopping line also matches the combat regex; only Shopping should fire.
        assert_eq!(
            parse_one("Gameplay started at local time 0.085938 (server time 0.000000)"),
            vec![Raw::RoundPhaseShopping]
        );
        assert_eq!(
            parse_one("Gameplay started at local time 20.062500 (server time 20.292187)"),
            vec![Raw::RoundPhaseCombat]
        );
        assert_eq!(
            parse_one("OnRoundEnded for round '0'"),
            vec![Raw::RoundEnded(0)]
        );
        assert_eq!(
            parse_one("LogShooterGameState: Replicated NetServerMaxTickRate: '128'"),
            vec![Raw::RoundNumberHeartbeat]
        );
    }

    #[test]
    fn shop() {
        assert_eq!(
            parse_one("Opening WBP_Screen_PreRoundShopContainer_C"),
            vec![Raw::ShopOpen]
        );
        assert_eq!(
            parse_one("Closing WBP_Screen_PreRoundShopContainer_C"),
            vec![Raw::ShopClose]
        );
    }

    #[test]
    fn vo_kill_death_headshot() {
        assert_eq!(
            parse_one("…Play_VO_Grenadier_E02_Kill_01…"),
            vec![Raw::Kill("grenadier".into())]
        );
        assert_eq!(
            parse_one("…Play_VO_Grenadier_DeathEffort…"),
            vec![Raw::Death("grenadier".into())]
        );
        assert_eq!(
            parse_one("…Play_VO_Grenadier_E05_HeadshotKill_02…"),
            vec![Raw::Headshot("grenadier".into())]
        );
    }

    #[test]
    fn glz_and_pd_region_shard() {
        assert_eq!(
            parse_one("…https://glz-ap-1.ap.a.pvp.net/core-game/…"),
            vec![Raw::GlzInfo {
                region: "ap".into(),
                shard: "ap".into()
            }]
        );
        assert_eq!(
            parse_one("…https://pd.eu.a.pvp.net/match-details/…"),
            vec![Raw::PdShard("eu".into())]
        );
        // region with hyphen (e.g. latam routed to na shard)
        assert_eq!(
            parse_one("https://glz-latam-1.na.a.pvp.net/"),
            vec![Raw::GlzInfo {
                region: "latam".into(),
                shard: "na".into()
            }]
        );
    }

    #[test]
    fn ares_deployment_no_lookbehind() {
        assert_eq!(
            parse_ares_deployment("VALORANT.exe -ares-deployment=eu -other"),
            Some("eu".into())
        );
    }
}
