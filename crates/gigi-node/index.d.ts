export interface GigiOptions {
  /**
   * Enable the OCR vision layer (Phase 3) for precise live `score` + `health`.
   * Only effective when the native addon was built with the `ocr` Cargo feature
   * (`napi build --release -- --features ocr`); otherwise accepted and ignored.
   * Captures gigi's own screen at ~2 fps, strictly gated on match/round state.
   */
  ocr?: boolean;
  /** Override the log path. Defaults to %LocalAppData%\VALORANT\…\ShooterGame.log */
  logPath?: string;
  /** Replay existing log history before following live (default false). */
  fromStart?: boolean;
  /** Enable the local client API roster poller (default true). */
  localApi?: boolean;
}

export type RoundPhase = 'shopping' | 'combat' | 'end' | 'game_end';
export type Team = 'attack' | 'defense';
export type Outcome = 'victory' | 'defeat' | 'draw';
export type ShopAction = 'open' | 'close';

/** One player in the live roster (local client API, Phase 2). */
export interface RosterPlayer {
  id: string;
  name: string | null;
  character: string | null;
  character_id: string | null;
  team: string | null;
  locked: boolean;
  local: boolean;
  teammate: boolean;
  incognito: boolean;
}

/** Discriminated union of every event (`{ type, data }`). */
export type GameEvent =
  | { type: 'match_start'; data: { pseudo_match_id: string } }
  | { type: 'match_end'; data: { outcome: Outcome | null } }
  | { type: 'scene_change'; data: { scene: string } }
  | { type: 'round_phase'; data: { phase: RoundPhase; round: number } }
  | { type: 'round_number'; data: { round: number } }
  | { type: 'agent'; data: { agent: string } }
  | { type: 'map'; data: { map: string } }
  | { type: 'game_mode'; data: { mode: string; custom: boolean } }
  | { type: 'match_id'; data: { match_id: string } }
  | { type: 'match_state'; data: { state: string } }
  | { type: 'team'; data: { team: Team } }
  | { type: 'kill'; data: { headshot: boolean } }
  | { type: 'death'; data: Record<string, never> }
  | { type: 'headshot'; data: Record<string, never> }
  | { type: 'shop'; data: { action: ShopAction } }
  | { type: 'player'; data: { name: string | null; id: string | null; server: string | null } }
  | { type: 'roster'; data: { players: RosterPlayer[] } }
  | { type: 'season'; data: { episode: string | null; act: string | null } }
  /** Coarse (presence) until OCR is on, then precise screen-read score. */
  | { type: 'score'; data: { allies: number; enemies: number } }
  /** Local-player health 0–100 (OCR-only, Phase 3; emitted on change in combat). */
  | { type: 'health'; data: { value: number } };

export interface Snapshot {
  player_name: string | null;
  player_id: string | null;
  server: string | null;
  region: string | null;
  shard: string | null;
  agent: string | null;
  scene: string | null;
  state: string | null;
  pseudo_match_id: string | null;
  match_id: string | null;
  map: string | null;
  game_mode: string | null;
  game_mode_custom: boolean;
  round_number: number;
  round_phase: RoundPhase | null;
  team: Team | null;
  match_started: boolean;
  outcome: Outcome | null;
  kills: number;
  deaths: number;
  headshots: number;
  roster: RosterPlayer[];
  episode: string | null;
  act: string | null;
  score_allies: number | null;
  score_enemies: number | null;
  /** True once OCR has written a precise score (coarse poller then defers). */
  score_precise: boolean;
  /** Local-player health 0–100 (OCR-only, Phase 3); null until first read. */
  health: number | null;
}

export class Gigi {
  constructor(options?: GigiOptions);
  start(): void;
  stop(): void;
  /** Listen for a specific event type's `data`, or 'event' for `{type,data}`. */
  on(type: 'event', listener: (ev: GameEvent) => void): this;
  on(type: GameEvent['type'], listener: (data: any) => void): this;
  off(type: string, listener: (...args: any[]) => void): this;
  snapshot(): Snapshot;
  events(): AsyncIterableIterator<GameEvent>;
}
