# Local client API — lockfile auth & the live roster

The clean source for the live **roster** (players, agents, teams) that OCR can't
give cleanly. Overwolf doesn't use this; gigi does (Phase 2). All
**unofficial / reverse-engineered** (community: techchrism's valorant-api-docs).
Read-only; historically ban-safe. See `sources.md` for links.

---

## 1. The lockfile (entry point)

Path (while the Riot Client is running):
```
%LocalAppData%\Riot Games\Riot Client\Config\lockfile
```
Single line, colon-separated:
```
name:pid:port:password:protocol
```
e.g. `Riot Client:12345:52119:Hh3aXm…:https`
- `port` — local Riot Client API port
- `password` — random per-session token
- `protocol` — `https` (self-signed cert → must accept invalid certs)

## 2. Local Riot Client API (`https://127.0.0.1:{port}`)

Auth: **HTTP Basic**, username `riot`, password = lockfile password
(`Authorization: Basic base64("riot:" + password)`).

Useful local endpoints:
- `GET /entitlements/v1/token` →
  `{ accessToken: <JWT>, token: <entitlements JWT>, subject: <PUUID> }`
  These two JWTs authenticate the remote pvp.net calls below.
- `GET /help` → machine-readable list of local functions + websocket events
  (`PRESENCE_RNet_GET_ALL`, etc.).
- Local **websocket**: `wss://riot:{password}@127.0.0.1:{port}` — subscribe to
  `OnJsonApiEvent_riot-messaging-service_v1_message` (URIs under
  `…/core-game/v1/matches/` carry the live Coregame match id) and
  `OnJsonApiEvent_chat_v4_presences` (party/presence). gigi can use this to know
  *when* a match starts without polling.

### Presence `private` blob (coarse live-ish score)
`PRESENCE_RNet_GET_ALL` returns each player's presence; the `private` field is a
base64'd JSON with `partyOwnerMatchScoreAllyTeam` / `…EnemyTeam`,
`partyOwnerMatchCurrentTeam`, queue, map, etc. Lower-fidelity than OCR but a
zero-capture fallback for "ally vs enemy round score" in your own party games.

## 3. Region / shard

Needed to build the remote URLs. Sources:
- `ShooterGame.log`: lines with `https://glz-(.+?)-1.(.+?).a.pvp.net` and
  `https://pd.(.+?).a.pvp.net` reveal `region` and `shard`.
- process command line: `-ares-deployment=<region>` (see `log-events.md`).
- A PAS/geo token endpoint also exists; log scraping is simplest.

## 4. Remote in-game endpoints (pvp.net)

Two clusters:
- **GLZ** (game logic / live): `https://glz-{region}-1.{shard}.a.pvp.net`
- **PD** (player data / post-game): `https://pd.{shard}.a.pvp.net`

Required headers on every call:
```
Authorization: Bearer {accessToken}
X-Riot-Entitlements-JWT: {entitlements token}
X-Riot-ClientPlatform: {base64 of the standard client-platform JSON}
X-Riot-ClientVersion: {current build, e.g. from valorant-api.com/v1/version}
```

### Live (in a match)
- **Current match id for me:**
  `GET {glz}/core-game/v1/players/{puuid}` → `{ MatchID, … }`
- **Current match roster:**
  `GET {glz}/core-game/v1/matches/{MatchID}`
  → players[]: `Subject` (puuid), `CharacterID` (agent), `TeamID` (Blue/Red),
    `PlayerIdentity`, etc., plus `MapID`, `ModeID`.
  ⚠️ **Verified: this does NOT include round score or round results** — roster
  only. Live score still requires OCR (see `vision-ocr.md`).

### Agent select (pregame)
- `GET {glz}/pregame/v1/players/{puuid}` → `{ MatchID }`
- `GET {glz}/pregame/v1/matches/{MatchID}` → both teams, locked agents, map, mode.

### Post-game (has full score/rounds/stats)
- `GET {pd}/match-details/v1/matches/{MatchID}`
  → complete result: per-round outcomes, scores, per-player stats. Available
    **after** the match. Use for final `match_outcome` + accurate stats.

## 5. gigi integration plan

- `localapi/lockfile.rs`: read+parse lockfile; watch for its creation
  (appears when Riot Client launches).
- `localapi/client.rs`: `reqwest` client with `danger_accept_invalid_certs(true)`
  (cert is self-signed and localhost-only); fetch entitlements; build glz/pd
  base URLs from region/shard discovered via log/cmdline.
- Trigger fetches on **events**, not a timer: when `MatchId` appears in the log
  (or the local websocket fires), pull the coregame roster once and emit
  `Roster`. Re-pull only on match/pregame transitions. No polling loop.
- Get `X-Riot-ClientVersion` from `valorant-api.com/v1/version` (cache); build
  `X-Riot-ClientPlatform` from the known static JSON.

> Keep it strictly read-only. Do not call mutating endpoints (agent lock, dodge,
> party ops) — those are the ban-risk "gray area"; gigi has no reason to.
