//! `--ocr-bench`: measure `Windows.Media.Ocr` latency per ROI, with no live game.
//!
//! We render numbers with a real bold system font via GDI onto a white BGRA
//! image, then time the full recognize path the vision layer uses
//! (`Ocr::recognize_bgra`: copy into a `SoftwareBitmap`, await `RecognizeAsync`).
//! This doubles as an end-to-end OCR + parse sanity check on this machine and
//! produces the ms/ROI numbers used to decide whether `ort` is worth it
//! (`reference/performance.md` "Measure").

use std::time::Instant;

use gigi_core::vision::ocr::Ocr;
use gigi_core::vision::parse::first_number;

use windows::core::PCWSTR;
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush, PatBlt,
    SelectObject, SetBkMode, SetTextColor, TextOutW, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DEFAULT_CHARSET, DIB_RGB_COLORS, FW_BOLD, HGDIOBJ, TRANSPARENT, WHITENESS,
};

/// Render a string to a tightly-packed BGRA8 buffer using a bold system font.
/// Black text on white; alpha forced opaque. Returns (bytes, width, height).
fn render(text: &str, glyph_px: i32) -> (Vec<u8>, u32, u32) {
    let w: i32 = (text.len() as i32) * glyph_px + 4 * glyph_px; // generous margins
    let h: i32 = glyph_px * 2;
    let wide: Vec<u16> = text.encode_utf16().collect();

    unsafe {
        let hdc = CreateCompatibleDC(None);
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // negative => top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(Some(hdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0)
            .expect("CreateDIBSection");
        let old_bmp = SelectObject(hdc, HGDIOBJ(hbm.0));

        let face: Vec<u16> = "Segoe UI".encode_utf16().chain([0]).collect();
        let hfont = CreateFontW(
            glyph_px, 0, 0, 0, FW_BOLD.0 as i32, 0, 0, 0,
            DEFAULT_CHARSET, Default::default(), Default::default(), Default::default(),
            0, // iPitchAndFamily
            PCWSTR(face.as_ptr()),
        );
        let old_font = SelectObject(hdc, HGDIOBJ(hfont.0));

        let _ = PatBlt(hdc, 0, 0, w, h, WHITENESS); // white background
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, COLORREF(0x0000_0000)); // black
        let _ = TextOutW(hdc, glyph_px, glyph_px / 4, &wide);
        let _ = GdiFlush();

        let len = (w * h * 4) as usize;
        let mut buf = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
        // DIB BI_RGB 32bpp leaves the 4th byte 0; force opaque alpha for OCR.
        for px in buf.chunks_mut(4) {
            px[3] = 255;
        }

        SelectObject(hdc, old_font);
        SelectObject(hdc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(hfont.0));
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        let _ = DeleteDC(hdc);

        (buf, w as u32, h as u32)
    }
}

pub fn run() {
    // `Ocr::new` ensures a live MTA for the WinRT OCR calls.
    let ocr = match Ocr::new() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("gigi: OCR engine unavailable ({e:?}). Install a Windows OCR language pack.");
            return;
        }
    };

    // Representative samples: single score digit, two-digit score, full HP.
    let samples = ["7", "13", "100"];
    // ~40px glyphs ≈ a 3×-upscaled HUD digit crop (the vision layer upscales 3×).
    let glyph_px = 40;
    let iters = 50;

    println!("Windows.Media.Ocr benchmark — {iters} iters/sample, glyph={glyph_px}px");
    println!("{:<8} {:>9} {:>10} {:>10} {:>12}", "sample", "px", "avg ms", "min ms", "read");
    for s in samples {
        let (buf, w, h) = render(s, glyph_px);
        let _ = ocr.recognize_bgra(&buf, w, h); // warm up (model load / JIT)

        let mut total = 0u128;
        let mut min = u128::MAX;
        let mut last = String::new();
        for _ in 0..iters {
            let t = Instant::now();
            let text = ocr.recognize_bgra(&buf, w, h).unwrap_or_default();
            let us = t.elapsed().as_micros();
            total += us;
            min = min.min(us);
            last = text;
        }
        let parsed = first_number(&last);
        let ok = parsed.map(|n| n.to_string()) == Some(s.to_string());
        println!(
            "{:<8} {:>9} {:>10.3} {:>10.3} {:>12}",
            s,
            format!("{w}x{h}"),
            total as f64 / iters as f64 / 1000.0,
            min as f64 / 1000.0,
            format!("{:?}{}", parsed, if ok { " OK" } else { " ??" }),
        );
    }
    println!(
        "Note: ≤3 ROIs/active frame (2 score + 1 health) at ~2 fps. Multiply avg ms ×3 \
         for the worst-case per-frame OCR budget (round transition during combat)."
    );
}
