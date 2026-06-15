//! The vision worker: supervises capture and runs OCR off the capture thread.
//!
//! [`run`] is the entry point spawned by [`crate::engine::Engine::start`] when
//! `feature = "ocr"` and `EngineConfig.ocr` are both set. It owns two threads of
//! control:
//!
//! - **Supervisor** (this thread): only starts the screen capture while a match
//!   is live, so gigi costs nothing in menus. `Handler::start` blocks running the
//!   capture message loop until the handler ends it (match over / global stop);
//!   we then loop and wait for the next match.
//! - **OCR worker**: owns the single reused [`Ocr`] engine, drains cropped ROIs
//!   from the bounded channel, recognizes + parses them, diffs against the
//!   [`Snapshot`], and broadcasts `Score` / `Health` only on change.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use tokio::sync::broadcast;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows_capture::capture::{CaptureControl, GraphicsCaptureApiHandler};
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

use crate::events::GameEvent;
use crate::state::Snapshot;
use crate::vision::capture::{CaptureFlags, Crop, CropJob, Handler};
#[cfg(feature = "ocr")]
use crate::vision::digits::DigitOcr;
use crate::vision::ocr::Ocr;
#[cfg(feature = "ocr")]
use crate::vision::parse::MAX_ROUNDS;
use crate::vision::parse::{parse_health, parse_two_scores};
use crate::vision::roi::{compose_score, resize_bgra, upscale_bgra};

/// Capture cadence: ~2 fps, matching Overwolf's GOOP `fps: 2`. Decoupled from the
/// game framerate via `MinimumUpdateIntervalSettings`.
const FRAME_INTERVAL: Duration = Duration::from_millis(500);

/// How often the supervisor checks a running session for stop / fallback.
const POLL: Duration = Duration::from_millis(200);

/// If no frame arrives within this long, the target isn't capturable (typically
/// true exclusive fullscreen) — fall back to the other target.
const NO_FRAME_TIMEOUT: Duration = Duration::from_secs(4);

/// Frames to see before declaring an all-black capture unusable (~at 2 fps).
const BLACK_FRAME_LIMIT: u32 = 8;

/// Upscale factor for tiny HUD crops before OCR — `Windows.Media.Ocr` reads small
/// digits poorly; 3× is a good accuracy/cost trade for a few-hundred-px ROI.
const OCR_UPSCALE: u32 = 3;

/// Luma threshold for binarizing the score crop. The score digits are near-white
/// (~245+); the team-colored HUD plate behind them can itself be bright (the local
/// team's plate measured ~220 median), so the threshold must be high enough to
/// keep only the white digit, not the plate.
const SCORE_LUMA_THRESH: u8 = 230;

/// Target digit heights (px) to try when normalizing the composed score image for
/// OCR. Windows OCR reads glyphs reliably only in a size band, so we try a few.
const SCORE_TARGET_DIGIT_PX: [u32; 3] = [56, 68, 80];

/// Substring matched against window titles to find the Valorant client.
const WINDOW_NAME: &str = "VALORANT";

/// Temporal voting: agreeing per-frame score reads needed within one
/// `(round, phase)` before we trust and emit the value. The score is constant for
/// the whole key, so a confidently-wrong single frame is outvoted by the truth.
const SCORE_MIN_VOTES: u32 = 3;

/// Health changes fast (per-frame chip damage), so it gets a short rolling window
/// instead of a per-round vote: we emit a value once it appears at least
/// `HEALTH_MIN_VOTES` times within the last `HEALTH_WINDOW` reads — enough to drop a
/// lone misread without lagging real changes.
const HEALTH_WINDOW: usize = 3;
const HEALTH_MIN_VOTES: u32 = 2;
/// Largest plausible *upward* HP step within a life (a heal tick). Bigger jumps up
/// must be unanimous in the window to be accepted — see [`HealthWindow`].
const HEALTH_HEAL_STEP: u32 = 15;

/// Vision worker entry point. Returns when `stop` is set.
pub fn run(
    snapshot: Arc<RwLock<Snapshot>>,
    tx: broadcast::Sender<GameEvent>,
    stop: Arc<AtomicBool>,
) {
    // Bounded queue capture → OCR. Small, so a slow OCR pass drops crops
    // (backpressure) instead of growing unbounded. Sized for the per-frame score
    // stream plus combat-frame health without starving either under brief stalls.
    let (job_tx, job_rx) = sync_channel::<CropJob>(8);

    let ocr_thread = {
        let snapshot = snapshot.clone();
        let tx = tx.clone();
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("gigi-vision-ocr".into())
            .spawn(move || ocr_worker(job_rx, snapshot, tx, stop))
            .ok()
    };

    // Capture target: prefer window capture (works for windowed / borderless /
    // FSO-fullscreen); fall back to monitor capture when the window target proves
    // unusable (true exclusive fullscreen → no frames or all-black). Self-heals:
    // if the chosen target later fails, we flip back.
    let mut use_monitor = false;
    let mut last_logged: Option<bool> = None;

    while !stop.load(Ordering::Relaxed) {
        // Gate the whole capture on being in a match (Principle 3.1).
        if !snapshot.read().unwrap().match_started {
            std::thread::sleep(FRAME_INTERVAL);
            continue;
        }

        let window = match Window::from_contains_name(WINDOW_NAME) {
            Ok(w) => w,
            Err(_) => {
                // Window not found yet (still loading / different title) — wait.
                std::thread::sleep(FRAME_INTERVAL);
                continue;
            }
        };

        if last_logged != Some(use_monitor) {
            eprintln!(
                "gigi: vision capturing via {}",
                if use_monitor { "monitor (fullscreen fallback)" } else { "window" }
            );
            last_logged = Some(use_monitor);
        }

        let frames = Arc::new(AtomicU32::new(0));
        let content = Arc::new(AtomicBool::new(false));
        let flags = CaptureFlags {
            snapshot: snapshot.clone(),
            jobs: job_tx.clone(),
            stop: stop.clone(),
            frames: frames.clone(),
            content: content.clone(),
        };

        // Start the session non-blocking so the supervisor can watch liveness and
        // fall back without waiting for the whole match to end. Inlined per target
        // so we don't have to name `windows-capture`'s capture-item type.
        let control = if use_monitor {
            Handler::start_free_threaded(make_settings(monitor_of(&window), flags))
        } else {
            Handler::start_free_threaded(make_settings(window, flags))
        };
        let control = match control {
            Ok(c) => c,
            Err(e) => {
                eprintln!("gigi: vision capture failed to start: {e:?}");
                // A start failure on the window target → try the monitor next.
                use_monitor = !use_monitor;
                std::thread::sleep(FRAME_INTERVAL);
                continue;
            }
        };

        let unusable = supervise_session(&control, &snapshot, &stop, &frames, &content);
        let _ = control.stop();
        if unusable {
            use_monitor = !use_monitor; // flip target and retry
        }
    }

    // Close the channel so the OCR worker's recv returns Disconnected, then join.
    drop(job_tx);
    if let Some(h) = ocr_thread {
        let _ = h.join();
    }
}

/// Build capture settings for a target (`Window` or `Monitor`).
fn make_settings<T>(target: T, flags: CaptureFlags) -> Settings<CaptureFlags, T>
where
    T: TryInto<windows_capture::settings::GraphicsCaptureItemType>,
{
    Settings::new(
        target,
        CursorCaptureSettings::WithoutCursor,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Custom(FRAME_INTERVAL),
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        flags,
    )
}

/// Watch a running session until it should end. Returns `true` if the target was
/// **unusable** (no frames or all-black → caller flips to the other target),
/// `false` if it ended normally (match over / global stop / capture finished).
fn supervise_session(
    control: &CaptureControl<Handler, <Handler as GraphicsCaptureApiHandler>::Error>,
    snapshot: &Arc<RwLock<Snapshot>>,
    stop: &Arc<AtomicBool>,
    frames: &Arc<AtomicU32>,
    content: &Arc<AtomicBool>,
) -> bool {
    let start = Instant::now();
    loop {
        std::thread::sleep(POLL);
        if stop.load(Ordering::Relaxed) || !snapshot.read().unwrap().match_started {
            return false; // external stop / match ended — keep the current target
        }
        if control.is_finished() {
            return false; // capture ended on its own (handler stopped it)
        }
        let f = frames.load(Ordering::Relaxed);
        let lit = content.load(Ordering::Relaxed);
        let no_frames = f == 0 && start.elapsed() > NO_FRAME_TIMEOUT;
        let all_black = f >= BLACK_FRAME_LIMIT && !lit;
        if no_frames || all_black {
            return true; // unusable target → fall back
        }
    }
}

/// The `windows-capture` monitor that Valorant's window sits on (for the
/// exclusive-fullscreen fallback, where the game fills that monitor).
fn monitor_of(window: &Window) -> Monitor {
    let hmon = unsafe { MonitorFromWindow(HWND(window.as_raw_hwnd()), MONITOR_DEFAULTTONEAREST) };
    Monitor::from_raw_hmonitor(hmon.0)
}

/// The recognition backend. ONNX (pure-Rust `tract` digit classifier) is the v2
/// reader and the default when compiled in; the Windows engine is the v1 fallback
/// and the A/B comparison target (`GIGI_OCR_BACKEND=windows`).
enum Backend {
    Windows(Ocr),
    #[cfg(feature = "ocr")]
    Onnx(DigitOcr),
}

/// Pick the recognition backend. Prefers the ONNX model when the feature is built
/// and not explicitly overridden; falls back to `Windows.Media.Ocr` if the model
/// can't load or the user forces it. `None` means no backend is usable (vision off).
fn make_backend() -> Option<Backend> {
    #[cfg(feature = "ocr")]
    {
        let force_windows = std::env::var("GIGI_OCR_BACKEND")
            .map(|v| v.eq_ignore_ascii_case("windows"))
            .unwrap_or(false);
        if !force_windows {
            match DigitOcr::new() {
                Ok(d) => {
                    eprintln!("gigi: vision OCR backend = ONNX digit model (tract, pure-Rust)");
                    return Some(Backend::Onnx(d));
                }
                Err(e) => eprintln!(
                    "gigi: ONNX digit model failed to load ({e}); falling back to Windows OCR"
                ),
            }
        }
    }
    // `Ocr::new` ensures a live MTA for the WinRT calls on this thread.
    match Ocr::new() {
        Ok(o) => {
            eprintln!("gigi: vision OCR backend = Windows.Media.Ocr");
            Some(Backend::Windows(o))
        }
        Err(e) => {
            eprintln!(
                "gigi: OCR engine unavailable ({e:?}); vision disabled. \
                 Install a Windows OCR language pack or build with `--features ocr`."
            );
            None
        }
    }
}

/// Per-`(round, phase)` majority vote for the score. The score is constant within a
/// key, so accumulating reads and emitting the mode once it clears
/// [`SCORE_MIN_VOTES`] outvotes any confidently-wrong single frame.
#[derive(Default)]
struct ScoreVoter {
    key: Option<(u32, u8)>,
    votes: HashMap<(u32, u32), u32>,
    leader: Option<(u32, u32)>,
}

impl ScoreVoter {
    /// Record one read under `key`; returns the value to emit if a (new) winner
    /// has reached the vote threshold, else `None`.
    fn observe(&mut self, key: (u32, u8), val: (u32, u32)) -> Option<(u32, u32)> {
        if self.key != Some(key) {
            self.key = Some(key);
            self.votes.clear();
            self.leader = None;
        }
        *self.votes.entry(val).or_insert(0) += 1;
        let (&best, &n) = self.votes.iter().max_by_key(|(_, n)| **n).unwrap();
        if n >= SCORE_MIN_VOTES && self.leader != Some(best) {
            self.leader = Some(best);
            Some(best)
        } else {
            None
        }
    }
}

/// Short rolling-window mode for health (responsive but de-noised), plus a
/// monotonic-within-a-life prior. HP only drops during a round (chip damage), apart
/// from gradual heals and a reset to ~full at the start of the next round. The
/// window's `>=2 of 3` vote drops a *lone* misread, but not a misread that *repeats*
/// (e.g. a glyph the model consistently misclassifies as a larger number). The prior
/// catches that: a new round clears state (so the reset to full is trusted), and
/// within a round an *upward* jump is only accepted if it's small (a heal tick) or
/// unanimous in the window (a sustained truth, which a transient misread never is).
#[derive(Default)]
struct HealthWindow {
    round: Option<u32>,
    buf: VecDeque<u32>,
    emitted: Option<u32>,
}

impl HealthWindow {
    fn observe(&mut self, round: u32, v: u32) -> Option<u32> {
        // New round = new life: HP resets (typically to full). Clear history so the
        // first corroborated read is trusted regardless of last round's value, and
        // the within-round monotonic gate starts fresh.
        if self.round != Some(round) {
            self.round = Some(round);
            self.buf.clear();
            self.emitted = None;
        }
        self.buf.push_back(v);
        if self.buf.len() > HEALTH_WINDOW {
            self.buf.pop_front();
        }
        let mut counts: HashMap<u32, u32> = HashMap::new();
        for &x in &self.buf {
            *counts.entry(x).or_insert(0) += 1;
        }
        let (&best, &n) = counts.iter().max_by_key(|(_, n)| **n).unwrap();
        if n < HEALTH_MIN_VOTES || self.emitted == Some(best) {
            return None;
        }
        // Plausibility gate, once we have a baseline this round: a decrease or small
        // heal is always fine; a larger upward jump must be unanimous (the truth
        // becomes unanimous fast, a repeated-but-transient misread does not).
        if let Some(prev) = self.emitted {
            let plausible =
                best <= prev || best <= prev + HEALTH_HEAL_STEP || n as usize >= HEALTH_WINDOW;
            if !plausible {
                return None;
            }
        }
        self.emitted = Some(best);
        Some(best)
    }
}

/// The OCR thread: build the backend once, drain crops, vote, emit on change.
fn ocr_worker(
    rx: Receiver<CropJob>,
    snapshot: Arc<RwLock<Snapshot>>,
    tx: broadcast::Sender<GameEvent>,
    stop: Arc<AtomicBool>,
) {
    let backend = match make_backend() {
        Some(b) => b,
        None => {
            // No backend — keep draining so the capture side's try_send just drops.
            while !stop.load(Ordering::Relaxed) {
                match rx.recv_timeout(FRAME_INTERVAL) {
                    Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            return;
        }
    };

    let mut score_voter = ScoreVoter::default();
    let mut health_window = HealthWindow::default();
    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(FRAME_INTERVAL) {
            Ok(job) => handle_job(&backend, job, &snapshot, &tx, &mut score_voter, &mut health_window),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn handle_job(
    backend: &Backend,
    job: CropJob,
    snapshot: &Arc<RwLock<Snapshot>>,
    tx: &broadcast::Sender<GameEvent>,
    score_voter: &mut ScoreVoter,
    health_window: &mut HealthWindow,
) {
    match job {
        CropJob::Score { allies, enemies, round, phase } => {
            let Some(read) = read_score(backend, &allies, &enemies) else { return };
            let Some((a, e)) = score_voter.observe((round, phase), read) else { return };
            let changed = {
                let mut s = snapshot.write().unwrap();
                if s.score_allies != Some(a) || s.score_enemies != Some(e) || !s.score_precise {
                    s.score_allies = Some(a);
                    s.score_enemies = Some(e);
                    s.score_precise = true; // precise OCR now owns the score
                    true
                } else {
                    false
                }
            };
            if changed {
                let _ = tx.send(GameEvent::Score { allies: a, enemies: e });
            }
        }
        CropJob::Health { hp, round } => {
            let Some(read) = read_health(backend, &hp) else { return };
            let Some(v) = health_window.observe(round, read) else { return };
            let changed = {
                let mut s = snapshot.write().unwrap();
                if s.health != Some(v) {
                    s.health = Some(v);
                    true
                } else {
                    false
                }
            };
            if changed {
                let _ = tx.send(GameEvent::Health { value: v });
            }
        }
    }
}

/// Read both score numbers for one frame via the active backend. The ONNX backend
/// reads each single-digit ROI directly (the classifier handles lone digits the
/// Windows engine drops); the Windows backend composites them into one `"a.b"`
/// image (see [`ocr_score`]).
fn read_score(backend: &Backend, allies: &Crop, enemies: &Crop) -> Option<(u32, u32)> {
    match backend {
        Backend::Windows(ocr) => ocr_score(ocr, allies, enemies),
        #[cfg(feature = "ocr")]
        Backend::Onnx(d) => {
            let a = d.read_number(&allies.bytes, allies.width, allies.height, 2)?;
            let e = d.read_number(&enemies.bytes, enemies.width, enemies.height, 2)?;
            (a <= MAX_ROUNDS && e <= MAX_ROUNDS).then_some((a, e))
        }
    }
}

/// Read the health number for one frame via the active backend.
fn read_health(backend: &Backend, hp: &Crop) -> Option<u32> {
    match backend {
        Backend::Windows(ocr) => ocr_number(ocr, hp).and_then(|t| parse_health(&t)),
        #[cfg(feature = "ocr")]
        Backend::Onnx(d) => d
            .read_number(&hp.bytes, hp.width, hp.height, 3)
            .filter(|&v| v <= 100),
    }
}

/// Upscale a crop and OCR it to raw text (`None` on recognition failure).
fn ocr_number(ocr: &Ocr, crop: &Crop) -> Option<String> {
    let up = upscale_bgra(&crop.bytes, crop.width, crop.height, OCR_UPSCALE);
    ocr.recognize_bgra(&up, crop.width * OCR_UPSCALE, crop.height * OCR_UPSCALE)
        .ok()
}

/// Read both score numbers in one OCR pass.
///
/// The two ROIs are single digits, which `Windows.Media.Ocr` drops in isolation.
/// We compose them as one `"a:b"` image (binarized, tight-cropped, colon between
/// — see [`compose_score`]); OCR reads that as a single multi-character word, and
/// we split the recognized text on the non-digit separator to recover both.
fn ocr_score(ocr: &Ocr, allies: &Crop, enemies: &Crop) -> Option<(u32, u32)> {
    let (comp, cw, ch) = compose_score(
        &allies.bytes,
        allies.width,
        allies.height,
        &enemies.bytes,
        enemies.width,
        enemies.height,
        SCORE_LUMA_THRESH,
    );
    score_from_composite(ocr, &comp, cw, ch)
}

/// OCR a composed score image, normalizing it to a few target digit heights.
///
/// `Windows.Media.Ocr` only reads glyphs in a size sweet spot (~50-75px tall) and
/// fails when they're too small *or* too large, so we scale to a target height
/// (the composite is ~1.5× the digit height) rather than a fixed factor, and try a
/// couple of sizes — OCR is ~1ms, so this is cheap insurance against frame/font
/// variation. Returns the first reading that parses to two plausible scores.
pub fn score_from_composite(ocr: &Ocr, comp: &[u8], cw: u32, ch: u32) -> Option<(u32, u32)> {
    let debug = std::env::var_os("GIGI_VISION_DEBUG").is_some();
    // Composite height ≈ 1.5× the digit height; pick scales hitting ~56/68/80px.
    let digit_h = (ch as f32 * 2.0 / 3.0).max(1.0);
    for target in SCORE_TARGET_DIGIT_PX {
        let scale = target as f32 / digit_h;
        let dw = ((cw as f32 * scale).round() as u32).max(1);
        let dh = ((ch as f32 * scale).round() as u32).max(1);
        let img = resize_bgra(comp, cw, ch, dw, dh);
        if debug {
            let mut buf = Vec::with_capacity(8 + img.len());
            buf.extend_from_slice(&dw.to_le_bytes());
            buf.extend_from_slice(&dh.to_le_bytes());
            buf.extend_from_slice(&img);
            let _ = std::fs::write(std::env::temp_dir().join("gigi_score_input.bin"), buf);
        }
        if let Ok(text) = ocr.recognize_bgra(&img, dw, dh) {
            if debug {
                eprintln!("gigi: score OCR @{target}px text={text:?}");
            }
            if let Some(s) = parse_two_scores(&text) {
                return Some(s);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_voter_outvotes_a_wrong_frame() {
        let mut v = ScoreVoter::default();
        // Two truthful reads + one wrong, then a third truthful read clears the bar.
        assert_eq!(v.observe((1, 2), (3, 5)), None);
        assert_eq!(v.observe((1, 2), (9, 9)), None); // misread
        assert_eq!(v.observe((1, 2), (3, 5)), None); // 2 votes, < MIN
        assert_eq!(v.observe((1, 2), (3, 5)), Some((3, 5))); // 3 votes -> emit
        // A new (round, phase) key starts the count over.
        assert_eq!(v.observe((2, 2), (4, 5)), None);
    }

    #[test]
    fn health_window_gates_implausible_upward_jumps() {
        let mut h = HealthWindow::default();
        // Establish 100 at round 1 (needs HEALTH_MIN_VOTES).
        assert_eq!(h.observe(1, 100), None);
        assert_eq!(h.observe(1, 100), Some(100));
        // A corroborated decrease is always accepted (real chip damage).
        assert_eq!(h.observe(1, 60), None);
        assert_eq!(h.observe(1, 60), Some(60));
        // A repeated misread *up* to 90 is rejected while the truth (60) is still in
        // the window — not a small heal, not unanimous.
        assert_eq!(h.observe(1, 90), None); // buf [60,60,90]
        assert_eq!(h.observe(1, 90), None); // buf [60,90,90]: mode 90 but gated
        // ...but a genuinely sustained higher value (unanimous) is accepted.
        assert_eq!(h.observe(1, 90), Some(90)); // buf [90,90,90]
        // A small heal step is accepted without needing unanimity.
        assert_eq!(h.observe(1, 100), None);
        assert_eq!(h.observe(1, 100), Some(100)); // +10 <= HEALTH_HEAL_STEP
        // A new round resets the prior: HP jumps back to full and is trusted.
        assert_eq!(h.observe(2, 100), None);
        assert_eq!(h.observe(2, 100), Some(100));
    }
}
