//! Vision / OCR (Phase 3, `feature = "ocr"`).
//!
//! This is the *only* source for data Valorant exposes nowhere else: the precise
//! live **score** and the local player's **health**. It mirrors Overwolf's GOOP
//! pipeline (`reference/vision-ocr.md`) without their native plugin:
//!
//! 1. **Capture** ([`capture`]) — `windows-capture` → `Windows.Graphics.Capture`
//!    grabs the Valorant window as a GPU `ID3D11Texture2D`, throttled to ~2 fps.
//! 2. **Gate** ([`worker`]) — OCR runs *only when log/API state says a value can
//!    have changed*: score on a round-phase / round-number transition, health
//!    only during `combat`. Most frames do nothing (Performance Principle 3).
//! 3. **Crop on GPU** ([`roi`]) — `Frame::buffer_crop` copies just the small HUD
//!    ROI to a staging texture and maps it; cost scales with the ROI, not the
//!    frame. Geometry is resolution-relative (fractions of the client rect).
//! 4. **OCR** ([`ocr`]) — the cropped BGRA bytes become a `SoftwareBitmap` and go
//!    through a single, reused `Windows.Media.Ocr.OcrEngine`. OCR runs on its own
//!    worker thread, *not* the capture callback, and emits events only on change.
//!
//! The geometry ([`roi`]) and digit-parsing ([`parse`]) helpers are pure and
//! compile (and are tested) without the `ocr` feature; everything that touches
//! Windows APIs is gated behind it.

pub mod parse;
pub mod roi;

#[cfg(feature = "ocr")]
pub mod capture;
#[cfg(feature = "ocr")]
pub mod digits;
#[cfg(feature = "ocr")]
pub mod ocr;
#[cfg(feature = "ocr")]
mod worker;

#[cfg(feature = "ocr")]
pub use worker::{run, score_from_composite};
