//! HTTP client for the local Riot Client API + the in-game GLZ/PD endpoints.
//!
//! All requests are read-only. The localhost cert is self-signed, so the client
//! accepts invalid certs (localhost-only). Remote pvp.net calls carry the
//! entitlement headers obtained from the local `/entitlements/v1/token`.

use std::collections::HashMap;

use serde::Deserialize;

use super::lockfile::Lockfile;
use crate::events::RosterPlayer;

/// Standard `X-Riot-ClientPlatform` header (base64 of the canonical platform
/// JSON). Stable across clients; verified accepted by the live GLZ API.
pub const CLIENT_PLATFORM: &str = "ewogICAgInBsYXRmb3JtVHlwZSI6ICJQQyIsCiAgICAicGxhdGZvcm1PUyI6ICJXaW5kb3dzIiwKICAgICJwbGF0Zm9ybU9TVmVyc2lvbiI6ICIxMC4wLjE5MDQyLjEuMjU2LjY0Yml0IiwKICAgICJwbGF0Zm9ybUNoaXBzZXQiOiAiVW5rbm93biIKfQ==";

/// Result alias for local API calls.
pub type ApiResult<T> = Result<T, reqwest::Error>;

/// Entitlement tokens from the local client; authenticate the pvp.net calls.
#[derive(Debug, Clone, Deserialize)]
pub struct Entitlements {
    #[serde(rename = "accessToken")]
    pub access_token: String,
    /// The entitlements JWT (`X-Riot-Entitlements-JWT`).
    pub token: String,
    /// The local player's PUUID.
    pub subject: String,
}

/// Wraps a `reqwest::Client` bound to one lockfile session.
pub struct ApiClient {
    http: reqwest::Client,
    port: u16,
    password: String,
}

impl ApiClient {
    /// Build a client for the given lockfile (accepts the self-signed cert).
    pub fn new(lockfile: &Lockfile) -> ApiResult<Self> {
        let http = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .build()?;
        Ok(ApiClient {
            http,
            port: lockfile.port,
            password: lockfile.password.clone(),
        })
    }

    /// `GET /entitlements/v1/token` (HTTP Basic `riot:{password}`).
    pub async fn entitlements(&self) -> ApiResult<Entitlements> {
        let url = format!("https://127.0.0.1:{}/entitlements/v1/token", self.port);
        self.http
            .get(url)
            .basic_auth("riot", Some(&self.password))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    }

    /// `GET /chat/v4/presences` (local) — all friends' presences, incl. our own.
    pub async fn presences(&self) -> ApiResult<Vec<Presence>> {
        let url = format!("https://127.0.0.1:{}/chat/v4/presences", self.port);
        let body: PresencesResp = self
            .http
            .get(url)
            .basic_auth("riot", Some(&self.password))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(body.presences)
    }

    fn authed_get(&self, url: String, ent: &Entitlements, version: &str) -> reqwest::RequestBuilder {
        self.http
            .get(url)
            .header("Authorization", format!("Bearer {}", ent.access_token))
            .header("X-Riot-Entitlements-JWT", &ent.token)
            .header("X-Riot-ClientPlatform", CLIENT_PLATFORM)
            .header("X-Riot-ClientVersion", version)
    }

    /// Current core-game match id for the local player, or `None` if not in one.
    pub async fn coregame_match_id(
        &self,
        glz: &str,
        puuid: &str,
        ent: &Entitlements,
        version: &str,
    ) -> ApiResult<Option<String>> {
        let url = format!("{glz}/core-game/v1/players/{puuid}");
        let resp = self.authed_get(url, ent, version).send().await?;
        if !resp.status().is_success() {
            return Ok(None); // 404 = not in a core game
        }
        let body: PlayerMatch = resp.json().await?;
        Ok(Some(body.match_id))
    }

    /// Current pregame (agent select) match id, or `None`.
    pub async fn pregame_match_id(
        &self,
        glz: &str,
        puuid: &str,
        ent: &Entitlements,
        version: &str,
    ) -> ApiResult<Option<String>> {
        let url = format!("{glz}/pregame/v1/players/{puuid}");
        let resp = self.authed_get(url, ent, version).send().await?;
        if !resp.status().is_success() {
            return Ok(None);
        }
        let body: PlayerMatch = resp.json().await?;
        Ok(Some(body.match_id))
    }

    /// Fetch the raw core-game match (roster).
    pub async fn coregame_match(
        &self,
        glz: &str,
        match_id: &str,
        ent: &Entitlements,
        version: &str,
    ) -> ApiResult<CoregameMatch> {
        let url = format!("{glz}/core-game/v1/matches/{match_id}");
        self.authed_get(url, ent, version)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    }

    /// Fetch the raw pregame match (your team's agent select).
    pub async fn pregame_match(
        &self,
        glz: &str,
        match_id: &str,
        ent: &Entitlements,
        version: &str,
    ) -> ApiResult<PregameMatch> {
        let url = format!("{glz}/pregame/v1/matches/{match_id}");
        self.authed_get(url, ent, version)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    }

    /// Fetch the content service (seasons/acts/events) from the `shared` cluster.
    pub async fn content(
        &self,
        shared: &str,
        ent: &Entitlements,
        version: &str,
    ) -> ApiResult<Content> {
        let url = format!("{shared}/content-service/v3/content");
        self.authed_get(url, ent, version)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    }

    /// Resolve `puuid -> "GameName#TagLine"` via the PD name-service.
    pub async fn names(
        &self,
        pd: &str,
        ent: &Entitlements,
        version: &str,
        puuids: &[String],
    ) -> ApiResult<HashMap<String, String>> {
        let url = format!("{pd}/name-service/v2/players");
        let resp = self
            .http
            .put(url)
            .header("Authorization", format!("Bearer {}", ent.access_token))
            .header("X-Riot-Entitlements-JWT", &ent.token)
            .header("X-Riot-ClientPlatform", CLIENT_PLATFORM)
            .header("X-Riot-ClientVersion", version)
            .json(puuids)
            .send()
            .await?
            .error_for_status()?;
        let entries: Vec<NameEntry> = resp.json().await?;
        Ok(entries
            .into_iter()
            .filter(|e| !e.game_name.is_empty())
            .map(|e| (e.subject, format!("{}#{}", e.game_name, e.tag_line)))
            .collect())
    }
}

/// Fetch the current Riot client version string from valorant-api.com (cached
/// by the caller). Required as `X-Riot-ClientVersion`.
pub async fn fetch_client_version(http: &reqwest::Client) -> ApiResult<String> {
    #[derive(Deserialize)]
    struct VersionResp {
        data: VersionData,
    }
    #[derive(Deserialize)]
    struct VersionData {
        #[serde(rename = "riotClientVersion")]
        riot_client_version: String,
    }
    let r: VersionResp = http
        .get("https://valorant-api.com/v1/version")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(r.data.riot_client_version)
}

/// Fetch the agent `uuid (lowercased) -> displayName` map from valorant-api.com
/// (cached by the caller). Keeps gigi patch-proof — no hardcoded agent table.
pub async fn fetch_agents(http: &reqwest::Client) -> ApiResult<HashMap<String, String>> {
    #[derive(Deserialize)]
    struct AgentsResp {
        data: Vec<Agent>,
    }
    #[derive(Deserialize)]
    struct Agent {
        uuid: String,
        #[serde(rename = "displayName")]
        display_name: String,
        #[serde(rename = "isPlayableCharacter")]
        is_playable: bool,
    }
    let r: AgentsResp = http
        .get("https://valorant-api.com/v1/agents?isPlayableCharacter=true")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(r.data
        .into_iter()
        .filter(|a| a.is_playable)
        .map(|a| (a.uuid.to_lowercase(), a.display_name))
        .collect())
}

// --- Wire types --------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct PlayerMatch {
    #[serde(rename = "MatchID")]
    match_id: String,
}

/// Raw core-game match payload (only the fields gigi needs).
#[derive(Debug, Deserialize)]
pub struct CoregameMatch {
    #[serde(rename = "MatchID", default)]
    pub match_id: String,
    #[serde(rename = "Players", default)]
    pub players: Vec<ApiPlayer>,
}

/// Raw pregame match payload. The schema exposes both `AllyTeam`/`EnemyTeam`
/// objects and a `Teams` array; we read all and merge (see [`PregameMatch::all_players`]).
#[derive(Debug, Deserialize)]
pub struct PregameMatch {
    #[serde(rename = "ID", default)]
    pub id: String,
    #[serde(rename = "AllyTeam")]
    pub ally_team: Option<PregameTeam>,
    #[serde(rename = "EnemyTeam")]
    pub enemy_team: Option<PregameTeam>,
    #[serde(rename = "Teams", default)]
    pub teams: Vec<PregameTeam>,
}

impl PregameMatch {
    /// All players across ally/enemy teams, falling back to the `Teams` array if
    /// the ally/enemy objects are absent (some client builds populate only one).
    pub fn all_players(self) -> Vec<ApiPlayer> {
        let mut players = Vec::new();
        let mut had_team = false;
        if let Some(t) = self.ally_team {
            players.extend(t.players);
            had_team = true;
        }
        if let Some(t) = self.enemy_team {
            players.extend(t.players);
            had_team = true;
        }
        if !had_team {
            for t in self.teams {
                players.extend(t.players);
            }
        }
        players
    }
}

#[derive(Debug, Deserialize)]
pub struct PregameTeam {
    #[serde(rename = "TeamID", default)]
    pub team_id: String,
    #[serde(rename = "Players", default)]
    pub players: Vec<ApiPlayer>,
}

/// A player as returned by core-game / pregame (shared shape).
#[derive(Debug, Deserialize)]
pub struct ApiPlayer {
    #[serde(rename = "Subject", default)]
    pub subject: String,
    #[serde(rename = "CharacterID", default)]
    pub character_id: String,
    #[serde(rename = "TeamID", default)]
    pub team_id: String,
    /// Pregame only: `"selected"` / `"locked"` / `""`.
    #[serde(rename = "CharacterSelectionState", default)]
    pub selection_state: String,
    /// Core-game: a coach occupies a `Players[]` slot but isn't a real player.
    #[serde(rename = "IsCoach", default)]
    pub is_coach: bool,
    #[serde(rename = "PlayerIdentity", default)]
    pub identity: Option<PlayerIdentity>,
}

#[derive(Debug, Deserialize, Default)]
pub struct PlayerIdentity {
    #[serde(rename = "Incognito", default)]
    pub incognito: bool,
}

/// Content service payload (seasons/acts). We only need seasons.
#[derive(Debug, Deserialize)]
pub struct Content {
    #[serde(rename = "Seasons", default)]
    pub seasons: Vec<Season>,
}

/// An episode or act entry.
#[derive(Debug, Deserialize)]
pub struct Season {
    #[serde(rename = "ID", default)]
    pub id: String,
    /// Display-ish name, e.g. `"V26"` (episode) / `"ACT III"` (act).
    #[serde(rename = "Name", default)]
    pub name: String,
    /// `"episode"` or `"act"`.
    #[serde(rename = "Type", default)]
    pub kind: String,
    #[serde(rename = "IsActive", default)]
    pub is_active: bool,
}

/// Return `(active_episode_name, active_act_name)` from the content payload.
pub fn active_episode_act(content: &Content) -> (Option<String>, Option<String>) {
    let mut episode = None;
    let mut act = None;
    for s in &content.seasons {
        if !s.is_active {
            continue;
        }
        match s.kind.as_str() {
            "episode" => episode = Some(s.name.clone()),
            "act" => act = Some(s.name.clone()),
            _ => {}
        }
    }
    (episode, act)
}

// --- Presence (coarse live score) --------------------------------------------

#[derive(Debug, Deserialize)]
struct PresencesResp {
    #[serde(default)]
    presences: Vec<Presence>,
}

/// One friend's presence entry (incl. the local player).
#[derive(Debug, Deserialize)]
pub struct Presence {
    #[serde(default)]
    pub puuid: String,
    /// `"valorant"` / `"league_of_legends"` / `"bacon"` (LoR) …
    #[serde(default)]
    pub product: String,
    /// Base64 of a JSON-encoded JSON string (Valorant game state).
    #[serde(default)]
    pub private: String,
}

/// Decoded Valorant presence `private` blob (only the score-relevant fields).
#[derive(Debug, Deserialize, Default)]
pub struct PrivateBlob {
    #[serde(rename = "partyOwnerMatchScoreAllyTeam", default)]
    pub ally_score: u32,
    #[serde(rename = "partyOwnerMatchScoreEnemyTeam", default)]
    pub enemy_score: u32,
    #[serde(rename = "sessionLoopState", default)]
    pub session_loop_state: String,
}

/// Find the local player's Valorant presence and decode its `private` blob.
/// Returns `None` if there's no valorant presence for `my_puuid` or it can't decode.
pub fn local_valorant_blob(presences: &[Presence], my_puuid: &str) -> Option<PrivateBlob> {
    let p = presences
        .iter()
        .find(|p| p.product == "valorant" && p.puuid.eq_ignore_ascii_case(my_puuid))?;
    decode_private(&p.private)
}

/// Decode the doubly-encoded `private` field: base64 → a JSON string → JSON object.
pub fn decode_private(private: &str) -> Option<PrivateBlob> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(private)
        .ok()?;
    // The decoded bytes are a JSON *string* literal that contains the JSON object.
    let inner: String = serde_json::from_slice(&bytes).ok()?;
    serde_json::from_str(&inner).ok()
}

#[derive(Debug, Deserialize)]
struct NameEntry {
    #[serde(rename = "Subject")]
    subject: String,
    #[serde(rename = "GameName", default)]
    game_name: String,
    #[serde(rename = "TagLine", default)]
    tag_line: String,
}

// --- Roster building (pure, testable) ----------------------------------------

/// Build the roster from API players, resolving agents and marking the local
/// player + teammates. `coregame` controls the `locked` semantics (always true
/// in core-game; selection-state driven in pregame).
pub fn build_roster(
    players: &[ApiPlayer],
    agents: &HashMap<String, String>,
    my_puuid: &str,
    coregame: bool,
) -> Vec<RosterPlayer> {
    // Coaches sit in Players[] but aren't on the playing roster.
    let my_team = players
        .iter()
        .find(|p| !p.is_coach && p.subject.eq_ignore_ascii_case(my_puuid))
        .map(|p| p.team_id.clone());

    players
        .iter()
        .filter(|p| !p.is_coach)
        .map(|p| {
            let character_id = if p.character_id.is_empty() {
                None
            } else {
                Some(p.character_id.clone())
            };
            let character = character_id
                .as_ref()
                .map(|id| agents.get(&id.to_lowercase()).cloned().unwrap_or_else(|| id.clone()));
            let locked = if coregame {
                character_id.is_some()
            } else {
                p.selection_state.eq_ignore_ascii_case("locked")
            };
            let local = p.subject.eq_ignore_ascii_case(my_puuid);
            let teammate = !local
                && my_team
                    .as_deref()
                    .map(|t| t.eq_ignore_ascii_case(&p.team_id))
                    .unwrap_or(false);
            RosterPlayer {
                id: p.subject.clone(),
                name: None, // filled by name-service later
                character,
                character_id,
                team: (!p.team_id.is_empty()).then(|| p.team_id.clone()),
                locked,
                local,
                teammate,
                incognito: p.identity.as_ref().map(|i| i.incognito).unwrap_or(false),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agents() -> HashMap<String, String> {
        let mut m = HashMap::new();
        m.insert(
            "add6443a-41bd-e414-f6ad-e58d267f4e95".into(),
            "Raze".into(),
        );
        m.insert(
            "eb93336a-449b-9c1b-0a54-a891f7921d69".into(),
            "Phoenix".into(),
        );
        m
    }

    fn coregame_fixture() -> CoregameMatch {
        serde_json::from_str(
            r#"{
                "MatchID": "m-123",
                "Players": [
                    {"Subject":"me","CharacterID":"add6443a-41bd-e414-f6ad-e58d267f4e95","TeamID":"Blue","PlayerIdentity":{"Incognito":false}},
                    {"Subject":"mate","CharacterID":"eb93336a-449b-9c1b-0a54-a891f7921d69","TeamID":"Blue","PlayerIdentity":{"Incognito":false}},
                    {"Subject":"foe","CharacterID":"00000000-0000-0000-0000-000000000000","TeamID":"Red","PlayerIdentity":{"Incognito":true}}
                ]
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn deserializes_coregame() {
        let m = coregame_fixture();
        assert_eq!(m.match_id, "m-123");
        assert_eq!(m.players.len(), 3);
    }

    #[test]
    fn builds_roster_with_local_team_and_agents() {
        let m = coregame_fixture();
        let roster = build_roster(&m.players, &agents(), "me", true);

        let me = &roster[0];
        assert!(me.local);
        assert!(!me.teammate);
        assert_eq!(me.character.as_deref(), Some("Raze"));
        assert_eq!(me.team.as_deref(), Some("Blue"));
        assert!(me.locked);

        let mate = &roster[1];
        assert!(!mate.local);
        assert!(mate.teammate);
        assert_eq!(mate.character.as_deref(), Some("Phoenix"));

        let foe = &roster[2];
        assert!(!foe.local);
        assert!(!foe.teammate);
        assert!(foe.incognito);
        // Unknown agent uuid falls back to the raw id.
        assert_eq!(
            foe.character.as_deref(),
            Some("00000000-0000-0000-0000-000000000000")
        );
    }

    #[test]
    fn decodes_presence_private_blob_score() {
        use base64::Engine;
        // The private field is base64 of a JSON *string* containing the JSON object.
        let object = r#"{"partyOwnerMatchScoreAllyTeam":7,"partyOwnerMatchScoreEnemyTeam":5,"sessionLoopState":"INGAME"}"#;
        let json_string = serde_json::to_string(object).unwrap(); // wrap as JSON string literal
        let private = base64::engine::general_purpose::STANDARD.encode(json_string.as_bytes());

        let blob = decode_private(&private).expect("decodes");
        assert_eq!(blob.ally_score, 7);
        assert_eq!(blob.enemy_score, 5);
        assert_eq!(blob.session_loop_state, "INGAME");
    }

    #[test]
    fn local_valorant_blob_ignores_other_games() {
        use base64::Engine;
        let object = r#"{"partyOwnerMatchScoreAllyTeam":2,"partyOwnerMatchScoreEnemyTeam":1,"sessionLoopState":"INGAME"}"#;
        let private =
            base64::engine::general_purpose::STANDARD.encode(serde_json::to_string(object).unwrap());
        let presences = vec![
            Presence { puuid: "me".into(), product: "league_of_legends".into(), private: "garbage".into() },
            Presence { puuid: "me".into(), product: "valorant".into(), private },
        ];
        let blob = local_valorant_blob(&presences, "me").expect("finds valorant blob");
        assert_eq!(blob.ally_score, 2);
        assert_eq!(blob.enemy_score, 1);
        assert!(local_valorant_blob(&presences, "someone-else").is_none());
    }

    #[test]
    fn picks_active_episode_and_act() {
        let content: Content = serde_json::from_str(
            r#"{"Seasons":[
                {"ID":"e1","Name":"V25","Type":"episode","IsActive":false},
                {"ID":"e2","Name":"V26","Type":"episode","IsActive":true},
                {"ID":"a1","Name":"ACT II","Type":"act","IsActive":false},
                {"ID":"a2","Name":"ACT III","Type":"act","IsActive":true}
            ]}"#,
        )
        .unwrap();
        let (ep, act) = active_episode_act(&content);
        assert_eq!(ep.as_deref(), Some("V26"));
        assert_eq!(act.as_deref(), Some("ACT III"));
    }

    #[test]
    fn coaches_are_excluded_from_roster() {
        let players: Vec<ApiPlayer> = serde_json::from_str(
            r#"[
                {"Subject":"me","CharacterID":"add6443a-41bd-e414-f6ad-e58d267f4e95","TeamID":"Blue","IsCoach":false,"PlayerIdentity":{"Incognito":false}},
                {"Subject":"coach","CharacterID":"","TeamID":"Blue","IsCoach":true,"PlayerIdentity":{"Incognito":false}}
            ]"#,
        )
        .unwrap();
        let roster = build_roster(&players, &agents(), "me", true);
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].id, "me");
    }

    #[test]
    fn pregame_falls_back_to_teams_array() {
        // No AllyTeam/EnemyTeam — only the `Teams` array is populated.
        let m: PregameMatch = serde_json::from_str(
            r#"{
                "ID":"pg-1",
                "Teams":[
                    {"TeamID":"Blue","Players":[
                        {"Subject":"me","CharacterID":"","TeamID":"Blue","CharacterSelectionState":"selected","PlayerIdentity":{"Incognito":false}}
                    ]}
                ]
            }"#,
        )
        .unwrap();
        let players = m.all_players();
        assert_eq!(players.len(), 1);
        assert_eq!(players[0].subject, "me");
    }

    #[test]
    fn pregame_prefers_ally_enemy_over_teams() {
        let m: PregameMatch = serde_json::from_str(
            r#"{
                "ID":"pg-2",
                "AllyTeam":{"TeamID":"Blue","Players":[{"Subject":"a","TeamID":"Blue"}]},
                "Teams":[{"TeamID":"Blue","Players":[{"Subject":"dup","TeamID":"Blue"}]}]
            }"#,
        )
        .unwrap();
        let players = m.all_players();
        // AllyTeam present → Teams ignored (no duplication).
        assert_eq!(players.len(), 1);
        assert_eq!(players[0].subject, "a");
    }

    #[test]
    fn pregame_unlocked_is_not_locked() {
        let players: Vec<ApiPlayer> = serde_json::from_str(
            r#"[
                {"Subject":"me","CharacterID":"","TeamID":"Blue","CharacterSelectionState":"","PlayerIdentity":{"Incognito":false}}
            ]"#,
        )
        .unwrap();
        let roster = build_roster(&players, &agents(), "me", false);
        assert!(!roster[0].locked);
        assert!(roster[0].character_id.is_none());
        assert!(roster[0].character.is_none());
    }
}
