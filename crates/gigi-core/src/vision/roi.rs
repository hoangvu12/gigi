//! Region-of-interest geometry — pure, GPU-free, unit-tested.
//!
//! Valorant's HUD elements sit at fixed *resolution-relative* positions, so each
//! ROI is stored as fractions of the captured client rect (`0.0..=1.0`) and
//! resolved to a pixel rectangle for whatever resolution we actually capture.
//! The fractions below are calibrated for a 16:9 client (e.g. 1920×1080) and are
//! a documented best-effort — Overwolf keeps the real digit-OCR rectangles in the
//! native `vgep.dll`, not in any readable config (`reference/vision-ocr.md`), so
//! these will likely need live tuning per resolution / UI scale.

/// A rectangle expressed as fractions of the client rect (each in `0.0..=1.0`,
/// `left < right`, `top < bottom`). Origin is top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FracRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// A resolved pixel rectangle, half-open: covers `x0..x1`, `y0..y1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl PixelRect {
    pub fn width(&self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }
    pub fn height(&self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }
    pub fn is_empty(&self) -> bool {
        self.width() == 0 || self.height() == 0
    }
}

impl FracRect {
    /// Resolve to a pixel rectangle for a `width`×`height` frame.
    ///
    /// Fractions are clamped to the frame and the result is guaranteed to have a
    /// non-zero area when the inputs are sane (at least 1px each side), so the
    /// caller can hand it straight to `Frame::buffer_crop`.
    pub fn to_pixels(&self, width: u32, height: u32) -> PixelRect {
        if width == 0 || height == 0 {
            return PixelRect { x0: 0, y0: 0, x1: 0, y1: 0 };
        }
        let wf = width as f32;
        let hf = height as f32;
        // Clamp fractions into range and order them defensively.
        let l = self.left.clamp(0.0, 1.0).min(self.right.clamp(0.0, 1.0));
        let r = self.left.clamp(0.0, 1.0).max(self.right.clamp(0.0, 1.0));
        let t = self.top.clamp(0.0, 1.0).min(self.bottom.clamp(0.0, 1.0));
        let b = self.top.clamp(0.0, 1.0).max(self.bottom.clamp(0.0, 1.0));

        let x0 = (l * wf).floor() as u32;
        let y0 = (t * hf).floor() as u32;
        let mut x1 = (r * wf).ceil() as u32;
        let mut y1 = (b * hf).ceil() as u32;
        x1 = x1.min(width).max(x0 + 1).min(width);
        y1 = y1.min(height).max(y0 + 1).min(height);
        PixelRect { x0, y0, x1, y1 }
    }
}

/// The HUD ROIs gigi OCRs. Numeric, single-line, tightly cropped.
///
/// Score is read from the two small numbers flanking the round timer at top
/// center; health from the number on the bottom-left HP bar. These are the two
/// highest-value OCR targets (`reference/supported-features.md`).
pub struct RoiTable {
    /// Local team's round-win count (left of the top-center timer).
    pub score_allies: FracRect,
    /// Enemy team's round-win count (right of the timer).
    pub score_enemies: FracRect,
    /// Local player's current health (bottom-left HP bar).
    pub health: FracRect,
}

impl Default for RoiTable {
    fn default() -> Self {
        // Calibrated live against a real 16:9 client (measured on a 2560×1440
        // capture; fractions are resolution-relative so they map to 1080p etc.).
        // Score: the two digits flanking the top-center round timer, symmetric
        // about x=0.5. Health: the large HP number on the bottom HUD, right of the
        // armor shield (sized to fit a 3-digit "100").
        RoiTable {
            score_allies: FracRect { left: 0.4141, top: 0.0306, right: 0.4492, bottom: 0.0694 },
            score_enemies: FracRect { left: 0.5508, top: 0.0306, right: 0.5859, bottom: 0.0694 },
            health: FracRect { left: 0.3055, top: 0.9250, right: 0.3469, bottom: 0.9792 },
        }
    }
}

/// Nearest-neighbour integer upscale of a tightly-packed BGRA8 buffer.
///
/// `Windows.Media.Ocr` reads *small* HUD digits poorly; upscaling the tiny crop
/// 2–3× before recognition materially improves accuracy at negligible cost (the
/// ROI is only a few hundred pixels). `factor == 1` returns the input unchanged.
/// `src` must be exactly `w * h * 4` bytes.
pub fn upscale_bgra(src: &[u8], w: u32, h: u32, factor: u32) -> Vec<u8> {
    let factor = factor.max(1);
    let (w, h) = (w as usize, h as usize);
    let stride = w * 4;
    debug_assert_eq!(src.len(), stride * h, "src must be tightly packed BGRA8");
    if factor == 1 {
        return src.to_vec();
    }
    let f = factor as usize;
    let dst_w = w * f;
    let mut dst = vec![0u8; dst_w * h * f * 4];
    for sy in 0..h {
        let src_row = &src[sy * stride..sy * stride + stride];
        // Build one upscaled row, then copy it `f` times (vertical scale).
        let mut row = vec![0u8; dst_w * 4];
        for sx in 0..w {
            let px = &src_row[sx * 4..sx * 4 + 4];
            for k in 0..f {
                let o = (sx * f + k) * 4;
                row[o..o + 4].copy_from_slice(px);
            }
        }
        for k in 0..f {
            let dy = sy * f + k;
            let o = dy * dst_w * 4;
            dst[o..o + dst_w * 4].copy_from_slice(&row);
        }
    }
    dst
}

/// Binarize a tightly-packed BGRA8 image to clean **black text on white** for
/// OCR. Pixels brighter than `luma_thresh` (the bright HUD digits) become black;
/// everything else becomes white. This rescues low-contrast HUD numbers — e.g.
/// white score digits over a light-gray plate — that `Windows.Media.Ocr` fails to
/// segment against their textured game-world background.
pub fn binarize_bgra(src: &[u8], luma_thresh: u8) -> Vec<u8> {
    let mut out = vec![0u8; src.len()];
    for (i, px) in src.chunks_exact(4).enumerate() {
        // BGRA, Rec.601-ish luma (weights sum to 256).
        let luma = (px[2] as u32 * 77 + px[1] as u32 * 150 + px[0] as u32 * 29) >> 8;
        let v = if luma as u8 > luma_thresh { 0 } else { 255 };
        let o = i * 4;
        out[o] = v;
        out[o + 1] = v;
        out[o + 2] = v;
        out[o + 3] = 255;
    }
    out
}

/// Bounding box of the **dense** ink region of a binarized (black-on-white)
/// image, ignoring sparse speckle / thin-line noise. Rows and columns whose ink
/// count is below `frac` of the densest row/column are treated as noise and
/// excluded from the box (so a bright HUD plate-edge line below the digit doesn't
/// inflate the crop). Unlike connected-component removal this never fragments a
/// thin or broken digit — it only bounds it. `None` if blank.
pub fn content_bbox_robust(bin: &[u8], w: u32, h: u32, frac: f32) -> Option<PixelRect> {
    let (wu, hu) = (w as usize, h as usize);
    if wu == 0 || hu == 0 {
        return None;
    }
    let mut rows = vec![0u32; hu];
    let mut cols = vec![0u32; wu];
    for y in 0..hu {
        for x in 0..wu {
            if bin[(y * wu + x) * 4] < 128 {
                rows[y] += 1;
                cols[x] += 1;
            }
        }
    }
    let rmax = *rows.iter().max().unwrap_or(&0);
    let cmax = *cols.iter().max().unwrap_or(&0);
    if rmax == 0 || cmax == 0 {
        return None;
    }
    let rthr = (rmax as f32 * frac).max(1.0);
    let cthr = (cmax as f32 * frac).max(1.0);
    let y0 = (0..hu).find(|&y| rows[y] as f32 >= rthr)? as u32;
    let y1 = (0..hu).rev().find(|&y| rows[y] as f32 >= rthr)? as u32 + 1;
    let x0 = (0..wu).find(|&x| cols[x] as f32 >= cthr)? as u32;
    let x1 = (0..wu).rev().find(|&x| cols[x] as f32 >= cthr)? as u32 + 1;
    Some(PixelRect { x0, y0, x1, y1 })
}

/// Crop a tightly-packed BGRA8 image to a sub-rectangle. Returns `(bytes, w, h)`.
pub fn crop_bgra(src: &[u8], w: u32, r: PixelRect) -> (Vec<u8>, u32, u32) {
    let (cw, ch) = (r.width(), r.height());
    let src_stride = (w * 4) as usize;
    let dst_stride = (cw * 4) as usize;
    let mut out = vec![0u8; dst_stride * ch as usize];
    for y in 0..ch as usize {
        let so = (r.y0 as usize + y) * src_stride + (r.x0 * 4) as usize;
        let d = y * dst_stride;
        out[d..d + dst_stride].copy_from_slice(&src[so..so + dst_stride]);
    }
    (out, cw, ch)
}

/// Build the OCR input image for the two single-digit score ROIs.
///
/// Each ROI is binarized to black-on-white, tight-cropped to its digit, then the
/// two are laid out as `"a/b"` on a white canvas with a drawn slash between them.
/// `Windows.Media.Ocr` drops a *lone* single digit, but reads `digit/digit` as one
/// word reliably (a colon `digit:digit` only survives when a side has ≥2 digits,
/// like the game's `0:24` timer — a slash works even for single:single, verified
/// empirically). The caller splits the recognized text on the non-digit separator
/// to recover the two numbers. Returns `(bytes, width, height)`.
pub fn compose_score(
    a: &[u8],
    aw: u32,
    ah: u32,
    e: &[u8],
    ew: u32,
    eh: u32,
    luma_thresh: u8,
) -> (Vec<u8>, u32, u32) {
    let ba = binarize_bgra(a, luma_thresh);
    let be = binarize_bgra(e, luma_thresh);
    // Bound just the dense digit region, ignoring sparse HUD plate-edge noise.
    let (ca, caw, cah) = match content_bbox_robust(&ba, aw, ah, 0.18) {
        Some(r) => crop_bgra(&ba, aw, r),
        None => (ba, aw, ah),
    };
    let (ce, cew, ceh) = match content_bbox_robust(&be, ew, eh, 0.18) {
        Some(r) => crop_bgra(&be, ew, r),
        None => (be, ew, eh),
    };

    let digit_h = cah.max(ceh).max(8);
    let pad = (digit_h / 4).max(2);
    // Gap between a digit and the separator, plus the separator's own zone, so the
    // dot never touches a glyph (merged glyphs confuse OCR).
    let gap = (digit_h / 5).max(3);
    let dot = (digit_h / 5).max(3);
    let canvas_h = digit_h + 2 * pad;
    let ax = pad; // allies x
    let sep_x = ax + caw + gap; // separator zone start
    let ex = sep_x + dot + gap; // enemies x
    let canvas_w = ex + cew + pad;
    let stride = (canvas_w * 4) as usize;
    let mut out = vec![255u8; stride * canvas_h as usize]; // opaque white

    // Vertically center each digit on the white canvas.
    let place = |out: &mut [u8], img: &[u8], iw: u32, ih: u32, x0: u32| {
        let y0 = (canvas_h - ih) / 2;
        let istride = (iw * 4) as usize;
        for y in 0..ih as usize {
            let so = y * istride;
            let d = (y0 as usize + y) * stride + (x0 * 4) as usize;
            out[d..d + istride].copy_from_slice(&img[so..so + istride]);
        }
    };
    place(&mut out, &ca, caw, cah, ax);
    place(&mut out, &ce, cew, ceh, ex);

    // Draw a dot "." separator (a small black square near the baseline, centered
    // in the gap so it touches neither digit). A dot reads as a reliable non-digit
    // even between two single digits, unlike a colon — verified empirically.
    let dy0 = canvas_h.saturating_sub(pad + dot);
    for yy in dy0..(dy0 + dot).min(canvas_h) {
        for xx in sep_x..(sep_x + dot).min(canvas_w) {
            let i = ((yy * canvas_w + xx) * 4) as usize;
            out[i] = 0;
            out[i + 1] = 0;
            out[i + 2] = 0;
            out[i + 3] = 255;
        }
    }
    (out, canvas_w, canvas_h)
}

/// Bilinear resize of a tightly-packed BGRA8 buffer to arbitrary `dw`×`dh`.
///
/// Used to normalize the composed score image to a specific digit height:
/// `Windows.Media.Ocr` has a sweet spot (~50-75px tall glyphs) and fails on text
/// that is too small *or* too large, so a fixed scale factor is wrong — we scale
/// to a target pixel height instead.
pub fn resize_bgra(src: &[u8], w: u32, h: u32, dw: u32, dh: u32) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    if wu == 0 || hu == 0 || dw == 0 || dh == 0 {
        return Vec::new();
    }
    let (dwu, dhu) = (dw as usize, dh as usize);
    let mut dst = vec![0u8; dwu * dhu * 4];
    let at = |xi: usize, yi: usize, c: usize| src[(yi * wu + xi) * 4 + c] as f32;
    let sx_scale = (wu - 1) as f32 / (dwu.max(2) - 1) as f32;
    let sy_scale = (hu - 1) as f32 / (dhu.max(2) - 1) as f32;
    for dy in 0..dhu {
        let sy = (dy as f32 * sy_scale).clamp(0.0, (hu - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(hu - 1);
        let fy = sy - y0 as f32;
        for dx in 0..dwu {
            let sx = (dx as f32 * sx_scale).clamp(0.0, (wu - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(wu - 1);
            let fx = sx - x0 as f32;
            let o = (dy * dwu + dx) * 4;
            for c in 0..4 {
                let top = at(x0, y0, c) * (1.0 - fx) + at(x1, y0, c) * fx;
                let bot = at(x0, y1, c) * (1.0 - fx) + at(x1, y1, c) * fx;
                dst[o + c] = (top * (1.0 - fy) + bot * fy).round() as u8;
            }
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frac_to_pixels_basic() {
        let r = FracRect { left: 0.5, top: 0.5, right: 0.75, bottom: 1.0 };
        let p = r.to_pixels(1920, 1080);
        assert_eq!(p.x0, 960);
        assert_eq!(p.y0, 540);
        assert_eq!(p.x1, 1440);
        assert_eq!(p.y1, 1080);
        assert_eq!(p.width(), 480);
        assert_eq!(p.height(), 540);
    }

    #[test]
    fn frac_to_pixels_clamps_to_frame() {
        let r = FracRect { left: -0.2, top: 0.9, right: 1.5, bottom: 2.0 };
        let p = r.to_pixels(800, 600);
        assert_eq!(p.x0, 0);
        assert_eq!(p.x1, 800);
        assert_eq!(p.y1, 600);
        assert!(!p.is_empty());
    }

    #[test]
    fn frac_to_pixels_never_zero_area_for_thin_rect() {
        // A sub-pixel-thin fraction still resolves to ≥1px each side.
        let r = FracRect { left: 0.5, top: 0.5, right: 0.5001, bottom: 0.5001 };
        let p = r.to_pixels(1920, 1080);
        assert!(p.width() >= 1 && p.height() >= 1);
        assert!(!p.is_empty());
    }

    #[test]
    fn zero_frame_is_empty() {
        let r = FracRect { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 };
        assert!(r.to_pixels(0, 0).is_empty());
    }

    #[test]
    fn default_rois_resolve_inside_1080p() {
        let t = RoiTable::default();
        for roi in [t.score_allies, t.score_enemies, t.health] {
            let p = roi.to_pixels(1920, 1080);
            assert!(!p.is_empty());
            assert!(p.x1 <= 1920 && p.y1 <= 1080);
        }
    }

    #[test]
    fn upscale_factor_one_is_identity() {
        let src = vec![1, 2, 3, 4, 5, 6, 7, 8]; // 2x1 BGRA
        assert_eq!(upscale_bgra(&src, 2, 1, 1), src);
    }

    #[test]
    fn upscale_2x_replicates_pixels() {
        // 1x1 red-ish pixel -> 2x2 of the same pixel.
        let src = vec![10, 20, 30, 40];
        let out = upscale_bgra(&src, 1, 1, 2);
        assert_eq!(out.len(), 2 * 2 * 4);
        for px in out.chunks(4) {
            assert_eq!(px, &[10, 20, 30, 40]);
        }
    }

    #[test]
    fn upscale_3x_dims() {
        let src = vec![0u8; 4 * 3 * 4]; // 4x3
        let out = upscale_bgra(&src, 4, 3, 3);
        assert_eq!(out.len(), (4 * 3) * (3 * 3) * 4);
    }

    #[test]
    fn resize_bgra_dims_and_interpolates() {
        // 2x1: black then white. Resizing wider must produce a gray ramp.
        let src = vec![0, 0, 0, 255, 255, 255, 255, 255];
        let out = resize_bgra(&src, 2, 1, 8, 4);
        assert_eq!(out.len(), 8 * 4 * 4);
        assert_eq!(out[0], 0); // left edge stays black
        let mids: Vec<u8> = out.chunks_exact(4).map(|p| p[0]).collect();
        assert!(mids.iter().any(|&v| v > 30 && v < 225)); // interpolated mid-gray
    }

    #[test]
    fn content_bbox_robust_trims_sparse_noise() {
        // 10x10 white with a solid 4x4 ink block at (1,1) and one stray speck far away.
        let w = 10u32;
        let h = 10u32;
        let mut bin = vec![255u8; (w * h * 4) as usize];
        let ink = |bin: &mut [u8], x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            bin[i] = 0;
            bin[i + 1] = 0;
            bin[i + 2] = 0;
        };
        for y in 1..5 {
            for x in 1..5 {
                ink(&mut bin, x, y);
            }
        }
        ink(&mut bin, 9, 9); // sparse speck — should be trimmed away
        let r = content_bbox_robust(&bin, w, h, 0.3).unwrap();
        assert_eq!(r, PixelRect { x0: 1, y0: 1, x1: 5, y1: 5 });
    }

    #[test]
    fn content_bbox_robust_none_when_blank() {
        let bin = vec![255u8; 4 * 3 * 4];
        assert!(content_bbox_robust(&bin, 4, 3, 0.2).is_none());
    }

    #[test]
    fn binarize_splits_on_threshold() {
        // bright pixel -> black text; dark pixel -> white bg; alpha forced opaque.
        let src = vec![
            240, 240, 240, 10, // bright (luma ~240) -> black
            20, 20, 20, 255, // dark (luma ~20) -> white
        ];
        let out = binarize_bgra(&src, 128);
        assert_eq!(&out[0..4], &[0, 0, 0, 255]);
        assert_eq!(&out[4..8], &[255, 255, 255, 255]);
    }

    #[test]
    fn crop_bgra_extracts_subrect() {
        // 3x1: red, green, blue. Crop the middle pixel.
        let src = vec![
            0, 0, 255, 255, // red
            0, 255, 0, 255, // green
            255, 0, 0, 255, // blue
        ];
        let (out, w, h) = crop_bgra(&src, 3, PixelRect { x0: 1, y0: 0, x1: 2, y1: 1 });
        assert_eq!((w, h), (1, 1));
        assert_eq!(out, vec![0, 255, 0, 255]);
    }

    #[test]
    fn compose_score_lays_out_two_digits_on_white() {
        // Two tiny "digit" crops (a single dark pixel each over white).
        let mut a = vec![255u8; 5 * 7 * 4];
        let mut e = vec![255u8; 5 * 7 * 4];
        for buf in [&mut a, &mut e] {
            let i = ((3 * 5 + 2) * 4) as usize; // one dark pixel
            buf[i] = 0;
            buf[i + 1] = 0;
            buf[i + 2] = 0;
        }
        let (out, w, h) = compose_score(&a, 5, 7, &e, 5, 7, 128);
        assert_eq!(out.len() as u32, w * h * 4);
        // There is ink (the two digits + colon) but the canvas is mostly white.
        let dark = out.chunks_exact(4).filter(|p| p[0] < 128).count();
        assert!(dark > 0 && (dark as u32) < w * h);
    }
}
