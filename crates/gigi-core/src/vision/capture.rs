//! Screen capture via `windows-capture` (`Windows.Graphics.Capture`).
//!
//! The [`Handler`] runs on the capture's own callback thread. Per Performance
//! Principle 3.7 it does the *cheap* work only — read the gating state, and for
//! the ROIs that can have changed, GPU-crop them with `Frame::buffer_crop` and
//! hand the small BGRA buffers to the OCR worker over a bounded channel. It never
//! runs OCR itself and never reads back the full frame.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, RwLock};

use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;

use crate::events::RoundPhase;
use crate::state::Snapshot;
use crate::vision::roi::{PixelRect, RoiTable};

/// A cropped HUD region: BGRA8, tightly packed (`bytes.len() == width*height*4`).
pub struct Crop {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

/// A unit of OCR work, sent capture-thread → OCR worker.
pub enum CropJob {
    /// Both score numbers, captured together so the worker emits one `Score`.
    /// Stamped with the `(round_number, phase_code)` they were read under so the
    /// worker can accumulate per-round votes (the score is constant within a key).
    Score { allies: Crop, enemies: Crop, round: u32, phase: u8 },
    /// Local-player health, stamped with the round it was read in so the worker can
    /// reset its monotonic-HP prior on a new round (HP resets to ~full each round).
    Health { hp: Crop, round: u32 },
}

/// Constructor flags handed to the handler through `Settings`.
pub struct CaptureFlags {
    pub snapshot: Arc<RwLock<Snapshot>>,
    pub jobs: SyncSender<CropJob>,
    pub stop: Arc<AtomicBool>,
    /// Frames seen this session — lets the supervisor detect a target that
    /// delivers nothing (true exclusive fullscreen) and fall back to the monitor.
    pub frames: Arc<AtomicU32>,
    /// Set once a sampled center patch is non-black — lets the supervisor detect
    /// an all-black capture (also exclusive fullscreen) and fall back.
    pub content: Arc<AtomicBool>,
}

/// The `windows-capture` frame handler.
pub struct Handler {
    snapshot: Arc<RwLock<Snapshot>>,
    jobs: SyncSender<CropJob>,
    stop: Arc<AtomicBool>,
    frames: Arc<AtomicU32>,
    content: Arc<AtomicBool>,
    rois: RoiTable,
    /// Reused de-padding scratch for `FrameBuffer::as_nopadding_buffer`.
    scratch: Vec<u8>,
    /// Debug: dump the first captured frame to disk for ROI tuning (env-gated).
    debug_dumped: bool,
    /// Debug: running ROI-dump sequence number for dataset collection (env-gated).
    dump_seq: u32,
}

impl Handler {
    /// GPU-crop one ROI to a packed BGRA buffer. `None` if the rect is empty or
    /// the crop fails.
    fn crop(&mut self, frame: &mut Frame, rect: PixelRect) -> Option<Crop> {
        if rect.is_empty() {
            return None;
        }
        let fb = frame
            .buffer_crop(rect.x0, rect.y0, rect.x1, rect.y1)
            .ok()?;
        let width = fb.width();
        let height = fb.height();
        let packed = fb.as_nopadding_buffer(&mut self.scratch);
        Some(Crop {
            width,
            height,
            bytes: packed.to_vec(),
        })
    }
}

/// Stable code for a round phase, so `(round, phase)` is a cheap dedupe key.
fn phase_code(phase: Option<RoundPhase>) -> u8 {
    match phase {
        None => 0,
        Some(RoundPhase::Shopping) => 1,
        Some(RoundPhase::Combat) => 2,
        Some(RoundPhase::End) => 3,
        Some(RoundPhase::GameEnd) => 4,
    }
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = CaptureFlags;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        let f = ctx.flags;
        Ok(Handler {
            snapshot: f.snapshot,
            jobs: f.jobs,
            stop: f.stop,
            frames: f.frames,
            content: f.content,
            rois: RoiTable::default(),
            scratch: Vec::new(),
            debug_dumped: false,
            dump_seq: 0,
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        capture_control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        // Global shutdown → end this capture session.
        if self.stop.load(Ordering::Relaxed) {
            capture_control.stop();
            return Ok(());
        }

        let (started, phase, round) = {
            let s = self.snapshot.read().unwrap();
            (s.match_started, s.round_phase, s.round_number)
        };

        // Not in a match → stop capturing entirely; the supervisor restarts on
        // the next match. This keeps gigi free in menus (Principle 3 gate).
        if !started {
            capture_control.stop();
            return Ok(());
        }

        let width = frame.width();
        let height = frame.height();
        if width == 0 || height == 0 {
            return Ok(());
        }

        // Debug: dump the full frame once (ROI tuning), then stream the three ROI
        // crops every frame (numbered) so a match builds an OCR training set.
        if std::env::var_os("GIGI_VISION_DEBUG").is_some() {
            if !self.debug_dumped {
                self.debug_dumped = true;
                self.dump_debug(frame, width, height);
            }
            let seq = self.dump_seq;
            self.dump_seq += 1;
            self.dump_roi_seq(frame, width, height, seq);
        }

        // Liveness signals for the supervisor's window→monitor fallback: count
        // frames, and (until we've seen any) sample a small center patch so an
        // all-black exclusive-fullscreen capture can be detected cheaply.
        self.frames.fetch_add(1, Ordering::Relaxed);
        if !self.content.load(Ordering::Relaxed) {
            let cw = (width / 20).max(8);
            let ch = (height / 20).max(8);
            let patch = PixelRect {
                x0: width / 2 - cw / 2,
                y0: height / 2 - ch / 2,
                x1: width / 2 - cw / 2 + cw,
                y1: height / 2 - ch / 2 + ch,
            };
            if let Some(c) = self.crop(frame, patch) {
                if c.bytes.chunks(4).any(|p| p[0] > 24 || p[1] > 24 || p[2] > 24) {
                    self.content.store(true, Ordering::Relaxed);
                }
            }
        }

        // --- Score: crop both digits every frame and hand them to the worker
        // stamped with their (round, phase). The worker accumulates per-key votes
        // (the score is constant within a round) and emits the mode, which turns a
        // ~92%/frame read into an effectively-perfect per-round value. Cropping is
        // cheap; the worker rate-limits/rejects, and `try_send` drops on backpressure
        // rather than blocking the capture thread. ---
        let phase_c = phase_code(phase);
        let allies_rect = self.rois.score_allies.to_pixels(width, height);
        let enemies_rect = self.rois.score_enemies.to_pixels(width, height);
        if let (Some(allies), Some(enemies)) =
            (self.crop(frame, allies_rect), self.crop(frame, enemies_rect))
        {
            let _ = self
                .jobs
                .try_send(CropJob::Score { allies, enemies, round, phase: phase_c });
        }

        // --- Health: only during combat, sampled at the capture rate. ---
        if phase == Some(RoundPhase::Combat) {
            let hp_rect = self.rois.health.to_pixels(width, height);
            if let Some(hp) = self.crop(frame, hp_rect) {
                let _ = self.jobs.try_send(CropJob::Health { hp, round });
            }
        }

        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl Handler {
    /// Dump the full frame and current ROI crops as raw BGRA to `%TEMP%` (or the
    /// dir named by `GIGI_VISION_DEBUG` if it's an absolute path). Format per file:
    /// `width:u32 LE, height:u32 LE, then width*height*4 BGRA bytes`. A companion
    /// PowerShell step converts these to PNG. Debug-only; errors are ignored.
    fn dump_debug(&mut self, frame: &mut Frame, width: u32, height: u32) {
        let dir = match std::env::var("GIGI_VISION_DEBUG") {
            Ok(v) if !v.is_empty() && std::path::Path::new(&v).is_absolute() => {
                std::path::PathBuf::from(v)
            }
            _ => std::env::temp_dir(),
        };
        eprintln!("gigi: vision debug — frame {width}x{height}, dumping to {}", dir.display());

        let write = |name: &str, w: u32, h: u32, bytes: &[u8]| {
            let mut out = Vec::with_capacity(8 + bytes.len());
            out.extend_from_slice(&w.to_le_bytes());
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(bytes);
            let _ = std::fs::write(dir.join(name), out);
        };

        // Full frame.
        if let Some(full) = self.crop(frame, PixelRect { x0: 0, y0: 0, x1: width, y1: height }) {
            write("gigi_frame.bin", full.width, full.height, &full.bytes);
        }
        // Current ROI guesses, so we can see how far off they are.
        for (name, roi) in [
            ("gigi_roi_allies.bin", self.rois.score_allies),
            ("gigi_roi_enemies.bin", self.rois.score_enemies),
            ("gigi_roi_health.bin", self.rois.health),
        ] {
            let rect = roi.to_pixels(width, height);
            if let Some(c) = self.crop(frame, rect) {
                write(name, c.width, c.height, &c.bytes);
            }
        }
    }

    /// Dump just the three ROI crops with a sequence number, into a `seq/`
    /// subdir of the debug dir, for OCR-dataset collection. Debug-only; errors
    /// ignored. Format per file matches `dump_debug`.
    fn dump_roi_seq(&mut self, frame: &mut Frame, width: u32, height: u32, seq: u32) {
        let base = match std::env::var("GIGI_VISION_DEBUG") {
            Ok(v) if !v.is_empty() && std::path::Path::new(&v).is_absolute() => {
                std::path::PathBuf::from(v)
            }
            _ => std::env::temp_dir(),
        };
        let dir = base.join("seq");
        let _ = std::fs::create_dir_all(&dir);
        if seq % 20 == 0 {
            eprintln!("gigi: vision debug — dumped {seq} ROI frames to {}", dir.display());
        }
        for (kind, roi) in [
            ("allies", self.rois.score_allies),
            ("enemies", self.rois.score_enemies),
            ("health", self.rois.health),
        ] {
            let rect = roi.to_pixels(width, height);
            if let Some(c) = self.crop(frame, rect) {
                let mut out = Vec::with_capacity(8 + c.bytes.len());
                out.extend_from_slice(&c.width.to_le_bytes());
                out.extend_from_slice(&c.height.to_le_bytes());
                out.extend_from_slice(&c.bytes);
                let _ = std::fs::write(dir.join(format!("{seq:05}_{kind}.bin")), out);
            }
        }
    }
}
