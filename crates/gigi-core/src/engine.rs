//! The engine: wires tailer → parser → stateful interpretation → event channel,
//! and owns the current-state [`Snapshot`].
//!
//! Stateful logic (round/side switching, match start/end, scene state machine,
//! the +2 round-number convention, kill/death gating) is ported from Overwolf
//! `plugin.js` per `reference/log-events.md` "Derived/stateful logic".

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;

use tokio::sync::{broadcast, mpsc};

use crate::events::{GameEvent, Outcome, RoundPhase, ShopAction, Team};
use crate::localapi::{self, Trigger};
use crate::logs::parser::{self, Raw};
use crate::logs::tailer;
use crate::state::Snapshot;

/// Default Valorant log path: `%LocalAppData%\VALORANT\Saved\Logs\ShooterGame.log`.
pub fn default_log_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(base)
        .join("VALORANT")
        .join("Saved")
        .join("Logs")
        .join("ShooterGame.log")
}

/// Engine configuration.
#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// Path to `ShooterGame.log`.
    pub log_path: PathBuf,
    /// Read existing file content from the start before following (replay).
    /// Live consumers want `false` (only appended lines, like Overwolf).
    pub from_start: bool,
    /// Keep watching for appends. `false` = read once and stop (replay a file).
    pub watch: bool,
    /// Enable the local client API roster poller (Phase 2). No-ops gracefully
    /// when the Riot Client isn't running.
    pub local_api: bool,
    /// Enable the OCR vision layer (Phase 3). Only has an effect when gigi-core
    /// is built with `feature = "ocr"`; otherwise it's accepted and ignored.
    /// Off by default — the vision layer captures the screen at 1–2 fps.
    pub ocr: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            log_path: default_log_path(),
            from_start: false,
            watch: true,
            local_api: true,
            ocr: false,
        }
    }
}

/// The orchestrator. Tails the log on a background thread and broadcasts
/// [`GameEvent`]s; holds a live [`Snapshot`].
pub struct Engine {
    tx: broadcast::Sender<GameEvent>,
    snapshot: Arc<RwLock<Snapshot>>,
    stop: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle<()>>>,
    api_handle: Mutex<Option<JoinHandle<()>>>,
    lockfile_handle: Mutex<Option<JoinHandle<()>>>,
    #[cfg(feature = "ocr")]
    vision_handle: Mutex<Option<JoinHandle<()>>>,
    config: EngineConfig,
}

impl Engine {
    /// Create an engine (does not start tailing).
    pub fn new(config: EngineConfig) -> Self {
        let (tx, _rx) = broadcast::channel(8192);
        Engine {
            tx,
            snapshot: Arc::new(RwLock::new(Snapshot::default())),
            stop: Arc::new(AtomicBool::new(false)),
            handle: Mutex::new(None),
            api_handle: Mutex::new(None),
            lockfile_handle: Mutex::new(None),
            #[cfg(feature = "ocr")]
            vision_handle: Mutex::new(None),
            config,
        }
    }

    /// Subscribe to the event stream. Multiple subscribers are supported.
    pub fn subscribe(&self) -> broadcast::Receiver<GameEvent> {
        self.tx.subscribe()
    }

    /// Current state. Cheap clone of the snapshot.
    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.read().unwrap().clone()
    }

    /// Start tailing on a background thread. Idempotent.
    pub fn start(&self) -> std::io::Result<()> {
        let mut guard = self.handle.lock().unwrap();
        if guard.is_some() {
            return Ok(());
        }
        self.stop.store(false, Ordering::Relaxed);

        // Optional local-API roster poller: a trigger channel from the log
        // processor to a poller thread running its own Tokio runtime.
        let trigger = if self.config.local_api {
            let (trigger_tx, trigger_rx) = mpsc::unbounded_channel::<Trigger>();
            let snapshot = self.snapshot.clone();
            let tx = self.tx.clone();
            let stop = self.stop.clone();
            let api_handle = std::thread::Builder::new()
                .name("gigi-localapi".into())
                .spawn(move || localapi::poller::run(snapshot, tx, stop, trigger_rx))?;
            *self.api_handle.lock().unwrap() = Some(api_handle);

            // Watch for the lockfile (Riot Client launch) → refresh.
            let watch_stop = self.stop.clone();
            let watch_tx = trigger_tx.clone();
            let lockfile_handle = std::thread::Builder::new()
                .name("gigi-lockfile-watch".into())
                .spawn(move || localapi::poller::watch_lockfile(watch_stop, watch_tx))?;
            *self.lockfile_handle.lock().unwrap() = Some(lockfile_handle);

            // Kick an initial refresh so a consumer attaching mid-session (Riot
            // already running, possibly mid-match) gets roster/season/score now.
            let _ = trigger_tx.send(Trigger::Refresh);
            Some(trigger_tx)
        } else {
            None
        };

        // Optional OCR vision worker (Phase 3). Captures our own screen at 1–2 fps
        // and OCRs tight HUD ROIs, strictly gated on log state (it reads the same
        // Snapshot the log/api threads write). Only spawned when the `ocr` feature
        // is compiled in AND enabled in config.
        #[cfg(feature = "ocr")]
        if self.config.ocr {
            let snapshot = self.snapshot.clone();
            let tx = self.tx.clone();
            let stop = self.stop.clone();
            let vision_handle = std::thread::Builder::new()
                .name("gigi-vision".into())
                .spawn(move || crate::vision::run(snapshot, tx, stop))?;
            *self.vision_handle.lock().unwrap() = Some(vision_handle);
        }

        let processor = Processor {
            snapshot: self.snapshot.clone(),
            tx: self.tx.clone(),
            trigger,
        };
        let config = self.config.clone();
        let stop = self.stop.clone();

        let handle = std::thread::Builder::new()
            .name("gigi-log-tailer".into())
            .spawn(move || tailer::run(config, processor, stop))?;
        *guard = Some(handle);
        Ok(())
    }

    /// Stop tailing and join the background thread.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.lock().unwrap().take() {
            let _ = h.join();
        }
        if let Some(h) = self.api_handle.lock().unwrap().take() {
            let _ = h.join();
        }
        if let Some(h) = self.lockfile_handle.lock().unwrap().take() {
            let _ = h.join();
        }
        #[cfg(feature = "ocr")]
        if let Some(h) = self.vision_handle.lock().unwrap().take() {
            let _ = h.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Applies parsed [`Raw`] items to the snapshot and emits events. Used by the
/// tailer thread; also driven directly by unit tests.
pub struct Processor {
    snapshot: Arc<RwLock<Snapshot>>,
    tx: broadcast::Sender<GameEvent>,
    /// Optional roster-poller trigger (Phase 2). `None` when local API is off.
    trigger: Option<mpsc::UnboundedSender<Trigger>>,
}

impl Processor {
    /// Parse a line, apply state changes, and broadcast resulting events.
    ///
    /// `raw_buf` is a caller-owned scratch buffer reused across lines.
    pub fn process_line(&mut self, line: &str, raw_buf: &mut Vec<Raw>) {
        raw_buf.clear();
        parser::parse(line, raw_buf);
        if raw_buf.is_empty() {
            return;
        }

        let mut events: Vec<GameEvent> = Vec::new();
        {
            let mut s = self.snapshot.write().unwrap();
            for raw in raw_buf.iter() {
                apply(&mut s, raw, &mut events);
            }
        }

        // Nudge the poller on relevant events (event-driven, no timer; the
        // poller dedupes). Match transitions → roster/season; round ends → score.
        if let Some(trigger) = &self.trigger {
            let mut refresh = false;
            let mut score = false;
            for e in &events {
                match e {
                    GameEvent::MatchStart { .. } | GameEvent::MatchId { .. } => {
                        refresh = true;
                        score = true;
                    }
                    GameEvent::RoundNumber { .. } => score = true,
                    _ => {}
                }
            }
            if refresh {
                let _ = trigger.send(Trigger::Refresh);
            }
            if score {
                let _ = trigger.send(Trigger::Score);
            }
        }

        for e in events {
            // Ignore "no active receiver" — events are fire-and-forget.
            let _ = self.tx.send(e);
        }
    }
}

// --- Stateful interpretation -------------------------------------------------

/// Apply a single [`Raw`] to the snapshot, pushing any resulting events.
/// Free function (not a method) so unit tests can drive it without a channel.
pub(crate) fn apply(s: &mut Snapshot, raw: &Raw, events: &mut Vec<GameEvent>) {
    match raw {
        Raw::MatchStartSignal => do_match_start(s, events),
        Raw::MatchEndSignal => do_match_end(s, events),

        Raw::PlayerId(id) => {
            if s.player_id.as_deref() != Some(id) {
                s.player_id = Some(id.clone());
                events.push(GameEvent::Player {
                    name: None,
                    id: Some(id.clone()),
                    server: None,
                });
            }
        }
        Raw::PlayerName(name) => {
            if s.player_name.as_deref() != Some(name) {
                s.player_name = Some(name.clone());
                events.push(GameEvent::Player {
                    name: Some(name.clone()),
                    id: None,
                    server: None,
                });
            }
        }
        Raw::Server(server) => {
            if s.server.as_deref() != Some(server) {
                s.server = Some(server.clone());
                events.push(GameEvent::Player {
                    name: None,
                    id: None,
                    server: Some(server.clone()),
                });
            }
        }
        Raw::Agent(agent) => {
            if s.agent.as_deref() != Some(agent) {
                s.agent = Some(agent.clone());
                events.push(GameEvent::Agent {
                    agent: agent.clone(),
                });
            }
        }
        Raw::GameMode(mode) => {
            // Overwolf skips the `_development` modes.
            if mode.contains("development") {
                return;
            }
            let custom = mode.contains("custom");
            if s.game_mode.as_deref() != Some(mode) || s.game_mode_custom != custom {
                s.game_mode = Some(mode.clone());
                s.game_mode_custom = custom;
                events.push(GameEvent::GameMode {
                    mode: mode.clone(),
                    custom,
                });
            }
        }
        Raw::MatchId(id) => {
            if s.match_id.as_deref() != Some(id) {
                s.match_id = Some(id.clone());
                events.push(GameEvent::MatchId {
                    match_id: id.clone(),
                });
            }
        }
        Raw::Scene(raw_scene) => {
            let scene = if raw_scene.eq_ignore_ascii_case("MainMenuV2") {
                "MainMenu".to_string()
            } else {
                raw_scene.clone()
            };
            if s.scene.as_deref() != Some(&scene) {
                s.scene = Some(scene.clone());
                events.push(GameEvent::SceneChange {
                    scene: scene.clone(),
                });
            }
            // Scene state machine: returning to the main menu ends the match.
            if scene == "MainMenu" {
                do_match_end(s, events);
            }
        }
        Raw::MapName(raw_map) => {
            let low = raw_map.to_ascii_lowercase();
            // Overwolf skips these non-map scenes for the map field.
            if low == "init" || low == "mainmenuv2" || low == "characterselectpersistentlevel" {
                return;
            }
            if s.map.as_deref() != Some(raw_map) {
                s.map = Some(raw_map.clone());
                events.push(GameEvent::Map {
                    map: raw_map.clone(),
                });
            }
        }
        Raw::RoundPhaseShopping => {
            if s.round_phase != Some(RoundPhase::Shopping) {
                s.round_phase = Some(RoundPhase::Shopping);
                events.push(GameEvent::RoundPhase {
                    phase: RoundPhase::Shopping,
                    round: s.round_number,
                });
            }
        }
        Raw::RoundPhaseCombat => {
            if s.round_phase != Some(RoundPhase::Combat) {
                s.round_phase = Some(RoundPhase::Combat);
                events.push(GameEvent::RoundPhase {
                    phase: RoundPhase::Combat,
                    round: s.round_number,
                });
            }
        }
        Raw::RoundEnded(n) => {
            // Overwolf's +2 convention: round_number = ended index + 2.
            let new_round = n + 2;
            if s.round_number != new_round {
                s.round_number = new_round;
                events.push(GameEvent::RoundNumber { round: new_round });
            }
            s.round_phase = Some(RoundPhase::End);
            events.push(GameEvent::RoundPhase {
                phase: RoundPhase::End,
                round: new_round,
            });
            // Side switch at the half / overtime.
            let team = side_for_round(new_round, s.game_mode.as_deref());
            if s.team != Some(team) {
                s.team = Some(team);
                events.push(GameEvent::Team { team });
            }
        }
        // Heartbeat re-asserts the current round number; since gigi tracks it
        // authoritatively and diffs, this never produces a (duplicate) event.
        Raw::RoundNumberHeartbeat => {}
        Raw::ShopOpen => events.push(GameEvent::Shop {
            action: ShopAction::Open,
        }),
        Raw::ShopClose => events.push(GameEvent::Shop {
            action: ShopAction::Close,
        }),
        Raw::Kill(agent) => {
            if is_local_agent(s, agent) {
                s.kills += 1;
                events.push(GameEvent::Kill { headshot: false });
            }
        }
        Raw::Death(agent) => {
            // VO death gated to combat phase (Overwolf gates the OCR path similarly).
            if is_local_agent(s, agent) && s.round_phase == Some(RoundPhase::Combat) {
                s.deaths += 1;
                events.push(GameEvent::Death);
            }
        }
        Raw::Headshot(agent) => {
            if is_local_agent(s, agent) {
                s.headshots += 1;
                events.push(GameEvent::Headshot);
            }
        }
        Raw::State(state) => {
            if s.state.as_deref() != Some(state) {
                s.state = Some(state.clone());
                events.push(GameEvent::MatchState {
                    state: state.clone(),
                });
            }
            if state == "InProgress" {
                do_match_start(s, events);
            }
        }
        // Region/shard feed the local client API only — stored, no event emitted.
        Raw::GlzInfo { region, shard } => {
            s.region = Some(region.clone());
            s.shard = Some(shard.clone());
        }
        Raw::PdShard(shard) => {
            s.shard = Some(shard.clone());
        }
    }
}

fn is_local_agent(s: &Snapshot, captured: &str) -> bool {
    s.agent
        .as_deref()
        .map(|a| a.eq_ignore_ascii_case(captured))
        .unwrap_or(false)
}

fn do_match_start(s: &mut Snapshot, events: &mut Vec<GameEvent>) {
    if s.match_started {
        return;
    }
    s.match_started = true;
    s.pseudo_match_id = Some(uuid::Uuid::new_v4().to_string());
    s.round_number = 1;
    s.kills = 0;
    s.deaths = 0;
    s.headshots = 0;
    s.outcome = None;
    // Reset OCR-derived state so a new match starts clean: drop any stale precise
    // score (so the coarse presence poller covers early rounds until OCR catches
    // up) and the previous match's health.
    s.score_allies = None;
    s.score_enemies = None;
    s.score_precise = false;
    s.health = None;
    events.push(GameEvent::MatchStart {
        pseudo_match_id: s.pseudo_match_id.clone().unwrap(),
    });
}

fn do_match_end(s: &mut Snapshot, events: &mut Vec<GameEvent>) {
    if !s.match_started {
        return;
    }
    events.push(GameEvent::RoundPhase {
        phase: RoundPhase::GameEnd,
        round: s.round_number,
    });
    // Outcome derives from score, which is OCR-only — unavailable in Phase 1.
    let outcome: Option<Outcome> = None;
    events.push(GameEvent::MatchEnd { outcome });

    s.match_started = false;
    s.pseudo_match_id = None;
    s.round_number = 1;
    s.round_phase = None;
    s.team = None;
}

/// Which side the local team is on for `round`, given the mode.
///
/// Switch points (from `_handleSideSwitch`): half = 13 for `bomb` (standard),
/// 4 for `quick_bomb` (Spike Rush), else 5; flip again past round 24 (overtime).
/// gigi assumes the local team **starts on attack** — the log doesn't reveal the
/// real starting side, so this is a documented best-effort.
fn side_for_round(round: u32, mode: Option<&str>) -> Team {
    let half = match mode {
        Some(m) if m.contains("quick") => 4, // quickbomb / quick_bomb (check before "bomb")
        Some(m) if m.contains("bomb") => 13,
        _ => 5,
    };
    let mut attack = true;
    if round >= half {
        attack = !attack;
    }
    if round > 24 {
        attack = !attack;
    }
    if attack {
        Team::Attack
    } else {
        Team::Defense
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drive the parser + state machine over lines, returning emitted events.
    fn run(lines: &[&str]) -> Vec<GameEvent> {
        let mut s = Snapshot::default();
        let mut events = Vec::new();
        let mut buf = Vec::new();
        for l in lines {
            buf.clear();
            parser::parse(l, &mut buf);
            for r in &buf {
                apply(&mut s, r, &mut events);
            }
        }
        events
    }

    /// Same, but also return the final snapshot.
    fn run_with_snapshot(lines: &[&str]) -> (Vec<GameEvent>, Snapshot) {
        let mut s = Snapshot::default();
        let mut events = Vec::new();
        let mut buf = Vec::new();
        for l in lines {
            buf.clear();
            parser::parse(l, &mut buf);
            for r in &buf {
                apply(&mut s, r, &mut events);
            }
        }
        (events, s)
    }

    #[test]
    fn match_start_emits_once_with_pseudo_id() {
        let e = run(&[
            "Reconcile called with the current state: InGame.",
            "Reconcile called with the current state: InGame.", // guard: no dup
        ]);
        assert_eq!(e.len(), 1);
        match &e[0] {
            GameEvent::MatchStart { pseudo_match_id } => assert_eq!(pseudo_match_id.len(), 36),
            other => panic!("expected MatchStart, got {other:?}"),
        }
    }

    #[test]
    fn agent_map_mode_matchid_events() {
        let e = run(&[
            "Current character: Default__Grenadier_PC_C",
            "Map Name: Ascent |x",
            "/Game/GameModes/Bomb/foo",
            "MatchId: a1d1c677-1e17-47af-8959-1500e82bbca4",
        ]);
        assert!(e.contains(&GameEvent::Agent {
            agent: "Grenadier".into()
        }));
        assert!(e.contains(&GameEvent::SceneChange {
            scene: "Ascent".into()
        }));
        assert!(e.contains(&GameEvent::Map {
            map: "Ascent".into()
        }));
        assert!(e.contains(&GameEvent::GameMode {
            mode: "bomb".into(),
            custom: false
        }));
        assert!(e.contains(&GameEvent::MatchId {
            match_id: "a1d1c677-1e17-47af-8959-1500e82bbca4".into()
        }));
    }

    #[test]
    fn map_name_skips_non_map_scenes() {
        // Init / char-select set scene but never the map field.
        let e = run(&["Map Name: Init ", "Map Name: CharacterSelectPersistentLevel "]);
        assert!(e.iter().any(|x| matches!(x, GameEvent::SceneChange { .. })));
        assert!(!e.iter().any(|x| matches!(x, GameEvent::Map { .. })));
    }

    #[test]
    fn mainmenuv2_scene_normalizes_and_ends_match() {
        let (e, s) = run_with_snapshot(&[
            "Reconcile called with the current state: InGame.",
            "Map Name: MainMenuV2 ",
        ]);
        assert!(e.contains(&GameEvent::SceneChange {
            scene: "MainMenu".into()
        }));
        assert!(e.contains(&GameEvent::MatchEnd { outcome: None }));
        assert!(!s.match_started);
    }

    #[test]
    fn round_phases_and_number() {
        let (e, s) = run_with_snapshot(&[
            "Gameplay started at local time 0.085938 (server time 0.000000)",
            "Gameplay started at local time 20.062500 (server time 20.292187)",
            "OnRoundEnded for round '0'",
        ]);
        assert!(e.contains(&GameEvent::RoundPhase {
            phase: RoundPhase::Shopping,
            round: 1
        }));
        assert!(e.contains(&GameEvent::RoundPhase {
            phase: RoundPhase::Combat,
            round: 1
        }));
        // +2 convention: round 0 ended -> round_number 2.
        assert!(e.contains(&GameEvent::RoundNumber { round: 2 }));
        assert!(e.contains(&GameEvent::RoundPhase {
            phase: RoundPhase::End,
            round: 2
        }));
        assert_eq!(s.round_number, 2);
    }

    #[test]
    fn duplicate_info_is_coalesced() {
        // Same map twice, repeated heartbeats -> only one Map event, no spam.
        let e = run(&[
            "Map Name: Ascent |x",
            "Map Name: Ascent |x",
            "LogShooterGameState: Replicated NetServerMaxTickRate: '128'",
            "LogShooterGameState: Replicated NetServerMaxTickRate: '128'",
        ]);
        let maps = e
            .iter()
            .filter(|x| matches!(x, GameEvent::Map { .. }))
            .count();
        assert_eq!(maps, 1);
        assert_eq!(e.len(), 2); // Map + SceneChange, nothing from heartbeats
    }

    #[test]
    fn side_switch_bomb_at_round_13() {
        // bomb mode: attack until 13, defense from 13.
        assert_eq!(side_for_round(1, Some("bomb")), Team::Attack);
        assert_eq!(side_for_round(12, Some("bomb")), Team::Attack);
        assert_eq!(side_for_round(13, Some("bomb")), Team::Defense);
        // overtime flips again.
        assert_eq!(side_for_round(25, Some("bomb")), Team::Attack);
    }

    #[test]
    fn side_switch_spike_rush_at_round_4() {
        assert_eq!(side_for_round(3, Some("quickbomb")), Team::Attack);
        assert_eq!(side_for_round(4, Some("quickbomb")), Team::Defense);
    }

    #[test]
    fn vo_kill_death_headshot_for_local_agent() {
        let (e, s) = run_with_snapshot(&[
            "Current character: Default__Grenadier_PC_C",
            "Gameplay started at local time 20.0 (server time 20.0)", // combat (gate for death)
            "x Play_VO_Grenadier_E02_Kill_01 x",
            "x Play_VO_Grenadier_E05_HeadshotKill_02 x",
            "x Play_VO_Grenadier_DeathEffort x",
        ]);
        assert!(e.contains(&GameEvent::Kill { headshot: false }));
        assert!(e.contains(&GameEvent::Headshot));
        assert!(e.contains(&GameEvent::Death));
        assert_eq!(s.kills, 1);
        assert_eq!(s.headshots, 1);
        assert_eq!(s.deaths, 1);
    }

    #[test]
    fn vo_for_other_agent_is_ignored() {
        // Local agent is Grenadier; a Jett VO line must not count.
        let (e, s) = run_with_snapshot(&[
            "Current character: Default__Grenadier_PC_C",
            "x Play_VO_Wushu_E02_Kill_01 x",
        ]);
        assert!(!e.contains(&GameEvent::Kill { headshot: false }));
        assert_eq!(s.kills, 0);
    }

    #[test]
    fn death_outside_combat_is_ignored() {
        let (_e, s) = run_with_snapshot(&[
            "Current character: Default__Grenadier_PC_C",
            // no combat phase set
            "x Play_VO_Grenadier_DeathEffort x",
        ]);
        assert_eq!(s.deaths, 0);
    }

    #[test]
    fn shop_open_close() {
        let e = run(&[
            "Opening WBP_Screen_PreRoundShopContainer_C",
            "Closing WBP_Screen_PreRoundShopContainer_C",
        ]);
        assert_eq!(
            e,
            vec![
                GameEvent::Shop {
                    action: ShopAction::Open
                },
                GameEvent::Shop {
                    action: ShopAction::Close
                },
            ]
        );
    }

    #[test]
    fn identity_events() {
        let e = run(&[
            "Logged in user changed: 96f3b9fc-ee12-5f72-9f87-e33e616db9bb",
            "x/regions/ap/x",
        ]);
        assert!(e.contains(&GameEvent::Player {
            name: None,
            id: Some("96f3b9fc-ee12-5f72-9f87-e33e616db9bb".into()),
            server: None,
        }));
        assert!(e.contains(&GameEvent::Player {
            name: None,
            id: None,
            server: Some("ap".into()),
        }));
    }
}
