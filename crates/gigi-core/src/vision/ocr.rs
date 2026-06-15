//! `Windows.Media.Ocr` backend — the v1 OCR engine (`reference/vision-ocr.md`).
//!
//! Zero external dependencies: the recognizer ships with Windows. We create the
//! [`OcrEngine`] **once** and reuse it for every recognition (Performance
//! Principle 3.6). A cropped BGRA8 buffer is wrapped in a `SoftwareBitmap` and
//! handed to the engine; the call is awaited synchronously via `IAsyncOperation::get`
//! on the dedicated OCR worker thread (never the capture callback).
//!
//! Seam for v2: if profiling shows this is hot, swap this type for an `ort`
//! (ONNX Runtime) tiny digit classifier behind the same `recognize_bgra` shape —
//! nothing else in the vision layer needs to change.

use windows::core::Result;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::Com::CoIncrementMTAUsage;

/// A reusable Windows OCR engine.
pub struct Ocr {
    engine: OcrEngine,
}

impl Ocr {
    /// Create the engine from the user's profile languages (created once, reused).
    /// Fails if the OS has no OCR language pack installed for those languages.
    ///
    /// Also ensures the process has a live MTA so WinRT calls work regardless of
    /// which thread drives the engine (the cookie is intentionally leaked — it
    /// just keeps the implicit MTA alive for the process lifetime).
    pub fn new() -> Result<Self> {
        let _ = unsafe { CoIncrementMTAUsage() };
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        Ok(Self { engine })
    }

    /// OCR a tightly-packed BGRA8 buffer (`bytes.len() == width * height * 4`)
    /// and return the recognized text (lines joined by spaces, as WinRT returns).
    pub fn recognize_bgra(&self, bytes: &[u8], width: u32, height: u32) -> Result<String> {
        // Copy the bytes into a WinRT buffer, then into a SoftwareBitmap. The
        // copy is cheap (a few hundred px) and frees us from lifetime juggling.
        let buffer = CryptographicBuffer::CreateFromByteArray(bytes)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            width as i32,
            height as i32,
        )?;
        // `join()` blocks the calling thread until the async OCR completes
        // (windows-future 0.3). Safe here: we're on the dedicated OCR worker.
        let result = self.engine.RecognizeAsync(&bitmap)?.join()?;
        Ok(result.Text()?.to_string())
    }

    /// OCR a BGRA8 buffer and return each recognized word with the x-coordinate of
    /// its bounding-box center (in pixels of the supplied image). Lets the caller
    /// read two side-by-side numbers in one pass and assign each to the correct
    /// side by position — see [`crate::vision::roi::hstack_bgra`].
    pub fn recognize_words_bgra(
        &self,
        bytes: &[u8],
        width: u32,
        height: u32,
    ) -> Result<Vec<(String, f32)>> {
        let buffer = CryptographicBuffer::CreateFromByteArray(bytes)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            width as i32,
            height as i32,
        )?;
        let result = self.engine.RecognizeAsync(&bitmap)?.join()?;
        let mut words = Vec::new();
        for line in result.Lines()? {
            for word in line.Words()? {
                let text = word.Text()?.to_string();
                let r = word.BoundingRect()?;
                words.push((text, r.X + r.Width / 2.0));
            }
        }
        Ok(words)
    }
}
