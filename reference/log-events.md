# Log events — every regex Overwolf runs on ShooterGame.log

This is the **port target for gigi Phase 1**. Source: Overwolf
`games/valorant/logs/log_parser.js` + `logs/log_listener.js` + the stateful
post-processing in `plugin.js` (version 306.0.13, captured 2026-06-15).

All of this reads **`%LocalAppData%\VALORANT\Saved\Logs\ShooterGame.log`** —
a plain text file Riot writes. Read-only, zero ban risk.

---

## How the log is followed (`log_listener.js`)

- Log dir: `%LocalAppData%\VALORANT\Saved\Logs`, file `ShooterGame.log`.
- Overwolf uses its io-plugin's `listenOnFile(id, path, /*fromStart=*/false, cb)`
  → it streams **appended** lines only (does not re-read history).
- On each change it calls `parser.parse(line)` and dispatches the returned
  `events[]` and `infoUpdates[]`.
- gigi equivalent: `notify` crate (ReadDirectoryChangesW) watching the dir,
  keep a byte offset, read new bytes on change, split into lines, run regexes.
  Handle rotation: on a new `.log` (size shrinks / new file), reset offset.

`parse()` runs each matcher below against every new line. A line can match more
than one matcher. Order as in source.

---

## The matchers (regex → emitted event/info)

Notation: **info** = a state value stored in the snapshot (key/value);
**event** = a fired event (may carry data).

### Match lifecycle

| # | Regex (JS, as written) | Produces |
|---|---|---|
| `_matchStart` | `/Reconcile called with the current state: InGame/` | event `match_start`; info `match_info.pseudo_match_id` = new uuid v4. Guarded by `!matchStarted`. |
| `_matchEnd` | `/Reconcile called with the current state: MainMenu/` | (if matchStarted) info `match_info.round_phase` = `"game_end"`; event `match_end`; clears `pseudo_match_id`; resets `round_number="1"`, stats, selected mode. |

### Identity / server

| # | Regex | Produces |
|---|---|---|
| `_playerId` | `/Logged in user changed:\s*([a-f0-9-]{36})/i` | info `me.player_id` = the PUUID |
| `_checkPlayerName` | `/\?Name=([^?\s]+).*#(\d+)/` | info `me.player_name` = `"<name>#<tag>"` |
| `_server` | `/\/regions\/([a-zA-Z0-9_-]+)/i` | info `me.server` = region (e.g. `ap`, `na`) |

> Note: server region is *also* obtainable from the process command line —
> `plugin.js#getServerRegion()` reads `/(?<=-ares-deployment\=)\S*/` from
> `gameInfo.commandLine` and stores `me.server`. gigi can read the Valorant
> process command line (Win32 `NtQueryInformationProcess` / WMI) as a faster,
> earlier source than waiting for the log line.

### Agent / map / mode / match id

| # | Regex | Produces |
|---|---|---|
| `_agent` | `/Current character:\s+Default__([A-Za-z0-9]+)_PC_C/i` | info `me.agent` = agent name (raw, e.g. `Clay` = Raze internal). Stored lowercased internally for VO matching. |
| `_gameMode` | `/\/Game\/GameModes\/([^\/\s]+)/i` | info `match_info.game_mode` = `{mode: <lowercased>}`. Skips `_development`. |
| `_matchId` | `/MatchId:\s*([a-f0-9-]{36})/i` | info `match_info.match_id` = the real match UUID (use this to hit the local API, see `local-api.md`) |
| `_scene` | `/Map Name:\s*([^\|\]]+)/i` | info `game_info.scene` = map name; `mainmenuv2` → `"MainMenu"` |
| `_mapName` | `/Map Name:\s*([^\|\]]+)/i` | info `match_info.map` = map name. Skips `init`, `mainmenuv2`, `characterselectpersistentlevel`. |

> Map values are **internal codenames** (see `vision-ocr.md` for the table:
> Ascent, Infinity=Breeze, Duality=Bind, Triad=Haven, Bonsai=Split, Port=Icebox,
> Foxtrot=Fracture, Canyon=Pearl, Jam=Lotus, Juliett=Sunset, etc.).

### Round phase / number

| # | Regex | Produces |
|---|---|---|
| `_roundPhaseShopping` | `/Gameplay started at local time\s+([\d.]+)\s+\(server time 0\.000000\)/i` | if local time starts with `0.0`: info `round_phase` = `"shopping"` + info `round_number` (current) |
| `_roundPhaseCombat` | `/Gameplay started at local time\s+([\d.]+)\s+\(server time/i` | if local time > 10: info `round_phase` = `"combat"`; also marks not-spectating |
| `_roundPhaseEnd` | `/OnRoundEnded for round\s+'(\d+)'/i` | `round_number = parsed + 2` (their off-by-two convention); info `round_phase` = `"end"` |
| `_round_number` | `/LogShooterGameState:\s+Replicated NetServerMaxTickRate:\s*'128'/` | re-emits current `round_number` (a heartbeat to resync the number) |

### Shop UI

| # | Regex | Produces |
|---|---|---|
| `_shopScreenOpened` | `/Opening\s+WBP_Screen_PreRoundShopContainer_C/i` | event `shop` = `"open"` |
| `_shopScreenClosed` | `/Closing\s+WBP_Screen_PreRoundShopContainer_C/i` | event `shop` = `"close"` |

### Dormant in 306.0.13 — implemented but NOT wired into `parse()`

These exist in `log_parser.js` but aren't called (Overwolf uses OCR instead).
**gigi should re-enable them** as a free kill/death signal for the local player
(see `performance.md`). They depend on the currently-selected agent (lowercased).

| Method | Regex (built per agent) | Would produce |
|---|---|---|
| `_kill` | `new RegExp('Play_VO_' + agent + '_E02_Kill', 'i')` | event `kill` |
| `_death` | `new RegExp('Play_VO_' + agent + '_DeathEffort', 'i')` | event `death` |
| `_headshot` | `new RegExp('Play_VO_' + agent + '(_E\\d+)?(_HeadshotKill(_\\d+)?)', 'i')` | event `headshot` |
| `_state` | `Reconcile called with the current state: TransitionToInGame ... No action taken` → `WaitingToStart`; `...state: TransitionToInGame and new state: InGame` → `InProgress`; `...state: InGame ... Scheduling a reconcile` → `WaitingToPostMatch` | info `match_info.state` |
| `_onRoundEnded` | `/OnRoundEnded for round\s+'(\d+)'/i` | tracks `lastRoundEnded` |

> ⚠️ VO-based kill/death is **approximate**: it fires on the agent's voice bark,
> which doesn't trigger on every kill/death and can lag. Good enough for "I got
> a kill" feedback; use OCR/scoreboard for exact counts.

---

## Derived/stateful logic (from `plugin.js`)

The parser emits raw info; `plugin.js` adds match-state logic on top. gigi's
`engine.rs`/`state.rs` should replicate:

### Round → side switching (`_handleSideSwitch`)
On each `round` info update, flip attack/defense at the half:
- mode `bomb` (standard): switch at round **13**
- mode `quick_bomb` (Spike Rush): switch at round **4**
- otherwise: switch at round **5**
- also flip again when `round > 24` (overtime)
Stored as info `match_info.team` toggling `"attack"`/`"defense"`.

### Match start (`_handleMatchStart`)
Fires once (guard `_match_started`): emit `match_start`, generate a
`pseudo_match_id` (uuid), snapshot `map`, `match_id`, `game_mode`. For mode
`escalation`, seed `escalation_stage = {attacker:0, defender:0}`.

### Match end (`_handleMatchEnd`) + outcome
On `round_phase === 'game_end'` or scene `MainMenu`/`lobby`: emit `match_end`,
compute outcome from `score` (`won>lost`→`victory`, `<`→`defeat`, `=`→`draw`),
clear per-match fields. (Score itself is OCR-sourced — see `vision-ocr.md`.)

### Scene → state machine (`_handleScene` on info `game_info.scene`)
- `MainMenu`  → match end + clear game_mode/map
- `lobby`     → match end
- `ingame`    → match start; reset spectating + firstDeath
- `spectating`→ mark spectating

### matchstate (info from OCR/`state`)
- `InProgress` → match start
- `round_phase === 'game_end'` → match end

### Kill/death counting (OCR path, `_handleKillOCR`/`_handleDeathOCR`)
- Kill: if not spectating, emit `kill`, increment `kills`.
- Death: only when `round_phase === 'combat'`, not spectating, and `firstDeath`
  flag set; 2000 ms debounce; emit `death`, increment `deaths`, clear firstDeath.

---

## Minimal event set gigi Phase 1 should emit (log-only, no OCR, no API)

`match_start`, `match_end` (+ outcome once score is available),
`scene`, `round_phase` (shopping/combat/end), `round_number`,
`agent`, `map`, `game_mode`, `match_id`,
`player_name`/`player_id`/`server`, `shop` open/close,
and (re-enabled) local-player `kill`/`death`/`headshot` from VO lines.

That alone reproduces the majority of Overwolf's live signal with nothing but a
file watcher.
