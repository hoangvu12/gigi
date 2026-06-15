//! The roster poller — event-driven, never on a timer.
//!
//! Runs on its own thread with a small Tokio runtime. It waits for a [`Trigger`]
//! from the engine (sent on match transitions), then fetches the roster once and
//! broadcasts a [`GameEvent::Roster`] if it changed. All network errors are
//! swallowed (e.g. Riot Client not running, not in a match yet) — the next
//! trigger retries.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use notify::Watcher;
use tokio::sync::broadcast;
use tokio::sync::mpsc;

use super::client::{self, ApiClient, Entitlements};
use super::lockfile;
use super::Trigger;
use crate::events::{GameEvent, RosterPlayer};
use crate::state::Snapshot;

/// Caches that persist across triggers (built lazily, reused).
#[derive(Default)]
struct Cache {
    client: Option<ApiClient>,
    port: u16,
    version: Option<String>,
    agents: Option<HashMap<String, String>>,
    /// Match id whose roster we last emitted (dedupe).
    last_match: Option<String>,
    /// External HTTP client for valorant-api.com lookups.
    web: Option<reqwest::Client>,
    /// Episode/act fetched once from the content service.
    content_fetched: bool,
}

/// Entry point: blocks on a small runtime until `stop` is set or all triggers drop.
pub fn run(
    snapshot: Arc<RwLock<Snapshot>>,
    tx: broadcast::Sender<GameEvent>,
    stop: Arc<AtomicBool>,
    mut trigger_rx: mpsc::UnboundedReceiver<Trigger>,
) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(_) => return,
    };

    rt.block_on(async move {
        let mut cache = Cache::default();
        while !stop.load(Ordering::Relaxed) {
            match tokio::time::timeout(Duration::from_millis(300), trigger_rx.recv()).await {
                Ok(Some(Trigger::Refresh)) => {
                    // Best-effort; ignore failures (Riot down / not in a match).
                    let _ = refresh(&mut cache, &snapshot, &tx).await;
                }
                Ok(Some(Trigger::Score)) => {
                    let _ = refresh_score(&mut cache, &snapshot, &tx).await;
                }
                Ok(None) => break, // all senders dropped
                Err(_) => continue, // timeout → re-check stop
            }
        }
    });
}

/// Watch the lockfile directory; when the lockfile appears/changes (Riot Client
/// launched), nudge the poller to refresh. Blocks until `stop` is set.
pub fn watch_lockfile(stop: Arc<AtomicBool>, tx: mpsc::UnboundedSender<Trigger>) {
    let path = lockfile::lockfile_path();
    let dir = match path.parent() {
        Some(d) => d.to_path_buf(),
        None => return,
    };
    let (fs_tx, fs_rx) = std::sync::mpsc::channel();
    let mut watcher = match notify::recommended_watcher(move |res| {
        let _ = fs_tx.send(res);
    }) {
        Ok(w) => w,
        Err(_) => return,
    };
    if watcher
        .watch(&dir, notify::RecursiveMode::NonRecursive)
        .is_err()
    {
        return; // Config dir missing (Riot never installed) — nothing to watch.
    }
    while !stop.load(Ordering::Relaxed) {
        match fs_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(Ok(ev)) => {
                if ev.paths.is_empty() || ev.paths.iter().any(|p| p == &path) {
                    let _ = tx.send(Trigger::Refresh);
                }
            }
            Ok(Err(_)) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// Diagnostics from a one-shot local-API probe (for the CLI / verification).
#[derive(Debug, Clone)]
pub struct Probe {
    pub puuid: String,
    pub region: String,
    pub shard: String,
    pub client_version: String,
    pub agents_loaded: usize,
    pub episode: Option<String>,
    pub act: Option<String>,
    /// Coarse `(allies, enemies)` round score from presence, if in-game.
    pub score: Option<(u32, u32)>,
    /// `Some` if currently in a (pre)game; `None` if not in a match.
    pub roster: Option<Vec<RosterPlayer>>,
    /// `true` if the roster came from core-game (vs pregame agent select).
    pub in_coregame: bool,
}

/// Run the full local-API flow once and return diagnostics + roster (if any).
/// Returns `Err` with a human-readable stage on failure (Riot not running, etc.).
pub async fn probe(region: String, shard: String) -> Result<Probe, String> {
    let lf = lockfile::read(&lockfile::lockfile_path())
        .map_err(|e| format!("lockfile ({e}) — is the Riot Client running?"))?;
    let api = ApiClient::new(&lf).map_err(|e| format!("client build: {e}"))?;
    let ent: Entitlements = api
        .entitlements()
        .await
        .map_err(|e| format!("entitlements: {e}"))?;
    let puuid = ent.subject.clone();

    let glz = format!("https://glz-{region}-1.{shard}.a.pvp.net");
    let pd = format!("https://pd.{shard}.a.pvp.net");

    let web = reqwest::Client::new();
    let version = client::fetch_client_version(&web)
        .await
        .map_err(|e| format!("client version: {e}"))?;
    let agents = client::fetch_agents(&web).await.unwrap_or_default();

    let shared = format!("https://shared.{shard}.a.pvp.net");
    let (episode, act) = match api.content(&shared, &ent, &version).await {
        Ok(content) => client::active_episode_act(&content),
        Err(_) => (None, None),
    };

    let score = match api.presences().await {
        Ok(ps) => client::local_valorant_blob(&ps, &puuid)
            .filter(|b| b.session_loop_state.eq_ignore_ascii_case("INGAME"))
            .map(|b| (b.ally_score, b.enemy_score)),
        Err(_) => None,
    };

    let (players, coregame) = if let Some(mid) = api
        .coregame_match_id(&glz, &puuid, &ent, &version)
        .await
        .map_err(|e| format!("coregame players: {e}"))?
    {
        (
            api.coregame_match(&glz, &mid, &ent, &version)
                .await
                .map_err(|e| format!("coregame match: {e}"))?
                .players,
            true,
        )
    } else if let Some(mid) = api
        .pregame_match_id(&glz, &puuid, &ent, &version)
        .await
        .map_err(|e| format!("pregame players: {e}"))?
    {
        let m = api
            .pregame_match(&glz, &mid, &ent, &version)
            .await
            .map_err(|e| format!("pregame match: {e}"))?;
        (m.all_players(), false)
    } else {
        return Ok(Probe {
            puuid,
            region,
            shard,
            client_version: version,
            agents_loaded: agents.len(),
            episode,
            act,
            score,
            roster: None,
            in_coregame: false,
        });
    };

    let mut roster = client::build_roster(&players, &agents, &puuid, coregame);
    let puuids: Vec<String> = roster.iter().map(|p| p.id.clone()).collect();
    if let Ok(names) = api.names(&pd, &ent, &version, &puuids).await {
        for p in roster.iter_mut() {
            if let Some(n) = names.get(&p.id) {
                p.name = Some(n.clone());
            }
        }
    }

    Ok(Probe {
        puuid,
        region,
        shard,
        client_version: version,
        agents_loaded: agents.len(),
        episode,
        act,
        score,
        roster: Some(roster),
        in_coregame: coregame,
    })
}

/// Fetch the coarse presence-based score and emit `Score` if it changed.
/// Local-only (no region/shard needed). Best-effort.
async fn refresh_score(
    cache: &mut Cache,
    snapshot: &Arc<RwLock<Snapshot>>,
    tx: &broadcast::Sender<GameEvent>,
) -> Result<(), ()> {
    let lf = lockfile::read(&lockfile::lockfile_path()).map_err(|_| ())?;
    if cache.client.is_none() || cache.port != lf.port {
        cache.client = Some(ApiClient::new(&lf).map_err(|_| ())?);
        cache.port = lf.port;
    }
    let api = cache.client.as_ref().unwrap();
    let ent = api.entitlements().await.map_err(|_| ())?;

    let presences = api.presences().await.map_err(|_| ())?;
    let blob = client::local_valorant_blob(&presences, &ent.subject).ok_or(())?;
    // Score is only meaningful while in a game.
    if !blob.session_loop_state.eq_ignore_ascii_case("INGAME") {
        return Err(());
    }
    let (allies, enemies) = (blob.ally_score, blob.enemy_score);

    let changed = {
        let mut s = snapshot.write().unwrap();
        // Once OCR has a precise read, the coarse presence value defers to it.
        if s.score_precise {
            return Ok(());
        }
        if s.score_allies != Some(allies) || s.score_enemies != Some(enemies) {
            s.score_allies = Some(allies);
            s.score_enemies = Some(enemies);
            true
        } else {
            false
        }
    };
    if changed {
        let _ = tx.send(GameEvent::Score { allies, enemies });
    }
    Ok(())
}

async fn refresh(
    cache: &mut Cache,
    snapshot: &Arc<RwLock<Snapshot>>,
    tx: &broadcast::Sender<GameEvent>,
) -> Result<(), ()> {
    // 1. Lockfile (present only while the Riot Client runs).
    let lf = lockfile::read(&lockfile::lockfile_path()).map_err(|_| ())?;

    // (Re)build the local client if the session changed.
    if cache.client.is_none() || cache.port != lf.port {
        cache.client = Some(ApiClient::new(&lf).map_err(|_| ())?);
        cache.port = lf.port;
    }
    let api = cache.client.as_ref().unwrap();

    // 2. Entitlements + PUUID.
    let ent: Entitlements = api.entitlements().await.map_err(|_| ())?;
    let puuid = ent.subject.clone();

    // 3. Region/shard (from the log). Without them we can't build pvp.net URLs.
    let (region, shard) = {
        let s = snapshot.read().unwrap();
        (s.region.clone(), s.shard.clone())
    };
    let (region, shard) = match (region, shard) {
        (Some(r), Some(s)) => (r, s),
        _ => return Err(()),
    };
    let glz = format!("https://glz-{region}-1.{shard}.a.pvp.net");
    let pd = format!("https://pd.{shard}.a.pvp.net");

    // 4. Cached external lookups (client version + agent table).
    let web = cache
        .web
        .get_or_insert_with(|| reqwest::Client::new())
        .clone();
    if cache.version.is_none() {
        cache.version = client::fetch_client_version(&web).await.ok();
    }
    let version = cache.version.clone().ok_or(())?;
    if cache.agents.is_none() {
        cache.agents = client::fetch_agents(&web).await.ok();
    }
    let agents = cache.agents.clone().unwrap_or_default();

    // 4b. Episode/act from the content service — fetch once per session.
    if !cache.content_fetched {
        let shared = format!("https://shared.{shard}.a.pvp.net");
        if let Ok(content) = api.content(&shared, &ent, &version).await {
            let (ep, act) = client::active_episode_act(&content);
            let changed = {
                let mut s = snapshot.write().unwrap();
                if s.episode != ep || s.act != act {
                    s.episode = ep.clone();
                    s.act = act.clone();
                    true
                } else {
                    false
                }
            };
            cache.content_fetched = true;
            if changed {
                let _ = tx.send(GameEvent::Season {
                    episode: ep,
                    act,
                });
            }
        }
    }

    // 5. Find the active match: core-game first, then pregame.
    let (match_id, players, coregame) = if let Some(mid) = api
        .coregame_match_id(&glz, &puuid, &ent, &version)
        .await
        .map_err(|_| ())?
    {
        let m = api.coregame_match(&glz, &mid, &ent, &version).await.map_err(|_| ())?;
        (mid, m.players, true)
    } else if let Some(mid) = api
        .pregame_match_id(&glz, &puuid, &ent, &version)
        .await
        .map_err(|_| ())?
    {
        let m = api.pregame_match(&glz, &mid, &ent, &version).await.map_err(|_| ())?;
        (mid, m.all_players(), false)
    } else {
        return Err(()); // not in a match
    };

    // 6. Build roster + resolve names.
    let mut roster = client::build_roster(&players, &agents, &puuid, coregame);
    let puuids: Vec<String> = roster.iter().map(|p| p.id.clone()).collect();
    if let Ok(names) = api.names(&pd, &ent, &version, &puuids).await {
        for p in roster.iter_mut() {
            if let Some(n) = names.get(&p.id) {
                p.name = Some(n.clone());
            }
        }
    }

    // 7. Diff against the snapshot; emit only on change.
    let changed = {
        let mut s = snapshot.write().unwrap();
        if s.roster != roster {
            s.roster = roster.clone();
            true
        } else {
            false
        }
    };
    if changed || cache.last_match.as_deref() != Some(match_id.as_str()) {
        cache.last_match = Some(match_id);
        if changed {
            let _ = tx.send(GameEvent::Roster { players: roster });
        }
    }
    Ok(())
}
