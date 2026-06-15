# Supported features — the data model

Combines Overwolf's reverse-engineered `supported_features.js` +
`plugin_whitelist.js` (v306.0.13) with the official public GEP docs
(https://dev.overwolf.com/ow-native/live-game-data-gep/supported-games/valorant/).

gigi's `GameEvent` enum + `Snapshot` mirror this so anyone who knows GEP feels
at home. The crucial added column is **Source** — how gigi obtains each field
(`LOG` = ShooterGame.log regex, `OCR` = screen capture, `API` = local 127.0.0.1,
`CMD` = process command line). That mapping is gigi-specific and is the whole
reason this doc exists.

---

## Features → info keys → source

### `gep_internal`
| key | meaning | Source |
|---|---|---|
| `version_info` | provider version metadata | n/a (gigi has its own) |

### `me`
| key | meaning | Source in gigi |
|---|---|---|
| `player_name` | `"Name#TAG"` | **LOG** (`?Name=…#tag`) or **API** |
| `player_id` | PUUID | **LOG** (`Logged in user changed`) or **API** |
| `region` | region id (e.g. `esp`) | **API** / **LOG** |
| `server` | server/shard (e.g. `eu`, `ap`) | **CMD** (`-ares-deployment=`) or **LOG** (`/regions/<x>`) |
| `agent` | character internal id (e.g. `Phoenix`, `Raze`) | **LOG** (`Current character: Default__<X>_PC_C`) or **API** |
| `health` | current HP | **OCR** only |
| `abilities` | `{Q,E,C,X}` booleans (ult/ability ready) | **OCR** only |

### `game_info`
| key | values | Source |
|---|---|---|
| `scene` | maps / `MainMenu` / char-select | **LOG** (`Map Name:`) |
| `state` | `WaitingToStart`/`InProgress`/`LeavingMap`/`Aborted`/`Init` | **LOG** (`_state`, dormant — re-enable) |

### `match_info`
| key | meaning | Source |
|---|---|---|
| `pseudo_match_id` | Overwolf/gigi-generated uuid (NOT Riot's) | generated |
| `match_id` | **official Riot match UUID** | **LOG** (`MatchId:`) → key to **API** |
| `map` | internal codename | **LOG** (`Map Name:`) |
| `game_mode` | `{mode, custom}` | **LOG** (`/Game/GameModes/<x>`) |
| `round_number` | 1..24+ | **LOG** (derived; +2 convention at round end) |
| `round_phase` | `shopping`/`combat`/`end`/`game_end` | **LOG** (`Gameplay started at local time …`, `OnRoundEnded`) |
| `team` | `attack`/`defense` (flips at half) | **LOG**-derived (side-switch logic) |
| `score` | `{won, lost}` rounds for local team | **OCR** only |
| `match_score` | both teams' scores | **OCR** only |
| `match_outcome` | `victory`/`defeat`/`draw` | derived from `score` (so **OCR**), or **API** post-game |
| `round_report` | `{damage, hit, headshot, final_headshot}` | **OCR** |
| `roster` (`roster_<n>`) | 5 players: name, id, character, rank, locked, local, teammate | **API** (pregame/coregame) — Overwolf does OCR; gigi prefers API |
| `scoreboard` (`scoreboard_<n>`) | live per-player kills/deaths/assists/money/shield/weapon/spike/alive | **OCR** only |
| `kill_feed` | `{attacker, victim, assist1-4, weapon, ult, headshot, is_*_teammate}` | **OCR** only |
| `escalation_stage` | `{attacker, defender}` weapon tiers | **OCR**/derived |
| `observing` | spectated player name | **OCR**/scene |
| `planted_site` | `A`/`B`/`C`/`not_planted` | derived from plant x/y + map constants (**OCR** feeds coords) |
| `ui_team_order_allies` / `_enemies` | lineup order | **OCR** |

**`match_info` events:** `match_start`, `match_end`, `spike_defused`,
`spike_detonated`, `kill_feed`, `shop` (open/close), `scoreboard_screen`
(open/close), `planted_location`.

### `kill`
| key/event | meaning | Source |
|---|---|---|
| info `kills` / `headshots` / `assists` | running totals (local) | **OCR** counts; gigi can also count **LOG** VO kills |
| events `kill` / `headshot` / `assist` | fired on each | **OCR**, or **LOG** VO lines (dormant, re-enable) |

### `death`
| key/event | meaning | Source |
|---|---|---|
| info `deaths` | running total | **OCR**, or **LOG** VO |
| event `death` | fired on each | **OCR** (`combat` phase, debounced) or **LOG** VO |

---

## Event routing table (`plugin_whitelist.js`)

Maps internal names → feature.event / feature.info. Useful when wiring gigi's
dispatcher. Events that carry data have `useEventData: true`:

```
kill→kill.kill*    death→death.death*    headshot→kill.headshot*
assist→kill.assist*   match_start/match_end→match_info.*
defused→spike_defused   detonated→spike_detonated
killfeed→match_info.kill_feed*   shop→match_info.shop*
tabmenu→match_info.scoreboard_screen*   planted_location→match_info.planted_location*
```
(`*` = useEventData). InfoDB section maps: scene, kills, deaths, match_outcome,
matchstate, playername, region, character(agent), player_id, game_mode, round,
round_phase, round_report, round_outcome(→score), match_score, team, roster_,
headshots, assists, scoreboard_, killfeed, map, health, abilities,
escalation_stage, spectated(→observing), planted_site, match_id,
ui_team_order_allies/enemies.

---

## Reference enumerations (from official docs)

- **Agents:** 24+ characters; internal id form `<Internal>_PC_C`. Internal names
  differ from display names (e.g. `Clay`=Raze, `Pandemic`=Viper, `Wraith`=Omen,
  `Wushu`=Jett, `Hunter`=Sova, `Gumshoe`=Cypher, `Thorne`=Sage,
  `Phoenix`=Phoenix, `Breach`=Breach …). Build a full map from valorant-api.com.
- **Ranks:** 27 tiers Iron→Radiant (3 each for Iron..Immortal + Radiant).
- **Maps (internal→display):** see `vision-ocr.md`.
- **Weapons:** full classes (pistols, shotguns, SMGs, rifles, snipers, MGs),
  internal ids; map via valorant-api.com.

> gigi shouldn't hardcode these long tables — fetch from **valorant-api.com**
> at startup (cache to disk) and resolve internal→display there. Keeps gigi
> patch-proof. See `sources.md`.
