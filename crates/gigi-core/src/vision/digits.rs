//! ONNX digit-classifier OCR backend — pure-Rust via `tract` (part of `feature = "ocr"`).
//!
//! The v2 alternative to [`crate::vision::ocr`]'s `Windows.Media.Ocr`. A tiny CNN
//! (`ml/digits11.onnx`, 11 classes: digits `0-9` + class `10` = junk/reject) reads
//! the HUD numbers far more reliably than the general-purpose Windows recognizer,
//! and — crucially — `tract` is *pure Rust*, so gigi-core keeps its "no FFI"
//! promise (no native ONNX Runtime to link, unlike `ort`).
//!
//! This file is a faithful port of the Python preprocessing the model was trained
//! against (`ml/process_yt.py`, `ml/temporal_demo.py`): per ROI crop →
//! **Otsu-binarize** (bright HUD digit → black ink on white) → **segment** by
//! vertical ink projection into per-digit boxes → **normalize** each box to a
//! 28×28 white canvas (digit ~24px, centered, values `0..1`) → classify. Any digit
//! that comes back as *junk* or below the confidence floor rejects the whole read,
//! so a transition / menu / garbled frame yields `None` rather than a bogus number.
//! Temporal voting in [`crate::vision::worker`] then turns the per-frame read into
//! an effectively-perfect per-round value.

use std::sync::Arc;

use tract_onnx::prelude::*;

/// The trained model, embedded so the backend has zero runtime file dependencies.
const MODEL: &[u8] = include_bytes!("digits11.onnx");

/// Network input side length (square), matching the training pipeline.
const SIZE: usize = 28;
/// Class index of the "junk / not a digit" reject class.
const JUNK: usize = 10;
/// Minimum softmax confidence to accept a digit; below this the read is rejected.
/// 0.80 matches `ml/temporal_demo.py`'s `CONF` (the value the 97.9% junk-recall and
/// the voting results were measured at).
const CONF: f32 = 0.80;

/// Fixed high luma threshold used as a binarization fallback. HUD digits are
/// near-white (~255); the team-coloured score plate behind the *local* team's digit
/// can itself be bright enough that adaptive Otsu floods the whole plate to ink, and
/// Otsu can also pick up anti-aliasing on the large "100" health number. A fixed
/// high cut isolates just the white glyph in those cases. Validated against live
/// 1440p frames: without it the local-team score and 3-digit health read nothing.
const FIXED_THRESH: u32 = 200;

/// A runnable `tract` plan for the digit CNN (a `SimplePlan` over the typed model).
/// `into_runnable()` hands back an `Arc<SimplePlan>`, and `SimplePlan::run` takes
/// `&Arc<Self>`, so we keep it behind the `Arc`.
type DigitModel = Arc<RunnableModel<TypedFact, Box<dyn TypedOp>>>;

/// The ONNX digit reader: load once, reuse for every crop (like the Windows engine).
pub struct DigitOcr {
    model: DigitModel,
}

impl DigitOcr {
    /// Build the runnable model from the embedded ONNX bytes. Fails only if the
    /// embedded model is somehow unparseable (i.e. never, in practice).
    pub fn new() -> TractResult<Self> {
        let model = tract_onnx::onnx()
            .model_for_read(&mut std::io::Cursor::new(MODEL))?
            // Fix the input shape so tract can fully optimize the plan.
            .with_input_fact(0, f32::fact([1, 1, SIZE, SIZE]).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self { model })
    }

    /// Read a `1..=max_digits`-digit HUD number from a tightly-packed BGRA8 crop.
    ///
    /// Tries each binarization strategy in turn (adaptive Otsu, then a fixed high
    /// threshold for bright-plate / anti-aliased cases) and returns the first that
    /// yields a clean, confident read. Returns `None` if every strategy fails — i.e.
    /// we only return a number we're confident every digit of is real.
    pub fn read_number(&self, bgra: &[u8], w: u32, h: u32, max_digits: usize) -> Option<u32> {
        for thresh in [Thresh::Otsu, Thresh::Fixed(FIXED_THRESH)] {
            let Some((bw, bw_w, bw_h)) = binarize(bgra, w, h, thresh) else {
                continue;
            };
            let glyphs = segment(&bw, bw_w, bw_h);
            if glyphs.is_empty() || glyphs.len() > max_digits {
                continue;
            }
            let mut acc: u32 = 0;
            let mut ok = true;
            for g in &glyphs {
                match self.classify(g) {
                    Some(d) => acc = acc * 10 + d as u32,
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                return Some(acc);
            }
        }
        None
    }

    /// Classify one normalized 28×28 glyph (`len == SIZE*SIZE`, values `0..1`).
    /// `None` if the argmax is the junk class or the softmax confidence < [`CONF`].
    fn classify(&self, glyph: &[f32]) -> Option<usize> {
        let tensor: Tensor =
            tract_ndarray::Array4::from_shape_vec((1, 1, SIZE, SIZE), glyph.to_vec())
                .ok()?
                .into();
        let result = self.model.run(tvec!(tensor.into())).ok()?;
        let view = result[0].to_plain_array_view::<f32>().ok()?;
        let logits: Vec<f32> = view.iter().copied().collect(); // the 11 logits

        // Softmax over the 11 logits, then take argmax + its probability.
        let max = logits.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let exps: Vec<f32> = logits.iter().map(|&l| (l - max).exp()).collect();
        let sum: f32 = exps.iter().sum();
        let (idx, &best) = exps
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())?;
        let conf = best / sum;
        if idx == JUNK || conf < CONF {
            None
        } else {
            Some(idx)
        }
    }
}

/// Rec.601 luma of a tightly-packed BGRA8 image, one byte per pixel. Weights match
/// PIL's `convert("L")` (299/587/114) so binarization tracks the training pipeline.
fn luma(bgra: &[u8], w: u32, h: u32) -> Vec<u8> {
    let n = (w * h) as usize;
    let mut g = vec![0u8; n];
    for (i, px) in bgra.chunks_exact(4).take(n).enumerate() {
        // BGRA: px[0]=B, px[1]=G, px[2]=R.
        let l = (px[2] as u32 * 299 + px[1] as u32 * 587 + px[0] as u32 * 114) / 1000;
        g[i] = l as u8;
    }
    g
}

/// Otsu's threshold over a grayscale buffer (0..=255). Direct port of
/// `ml/process_yt.py::otsu` — maximizes between-class variance.
fn otsu(gray: &[u8]) -> u32 {
    let mut hist = [0u32; 256];
    for &v in gray {
        hist[v as usize] += 1;
    }
    let total = gray.len() as f64;
    let sumv: f64 = (0..256).map(|t| t as f64 * hist[t] as f64).sum();
    let (mut sum_b, mut w_b) = (0.0f64, 0.0f64);
    let (mut best_t, mut best_var) = (128u32, -1.0f64);
    for t in 0..256 {
        w_b += hist[t] as f64;
        if w_b == 0.0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f == 0.0 {
            break;
        }
        sum_b += t as f64 * hist[t] as f64;
        let m_b = sum_b / w_b;
        let m_f = (sumv - sum_b) / w_f;
        let var = w_b * w_f * (m_b - m_f) * (m_b - m_f);
        if var > best_var {
            best_var = var;
            best_t = t as u32;
        }
    }
    best_t
}

/// Binarization threshold strategy (see [`FIXED_THRESH`]).
#[derive(Clone, Copy)]
enum Thresh {
    /// Adaptive: Otsu's threshold + 8 (matches the Python pipeline).
    Otsu,
    /// Fixed luma cut — isolates near-white digits when Otsu floods/over-includes.
    Fixed(u32),
}

/// Binarize a BGRA8 crop to single-channel **black ink (0) on white (255)**:
/// pixels brighter than the chosen threshold become ink (the bright HUD digit), the
/// rest white. Rejects crops that are mostly ink (bright menu panels) or near-empty —
/// exactly the `frac > 0.55 || frac < 0.015` guard from the Python `binarize`.
/// Returns `(buf, w, h)` or `None` if rejected.
fn binarize(bgra: &[u8], w: u32, h: u32, thresh: Thresh) -> Option<(Vec<u8>, u32, u32)> {
    if w == 0 || h == 0 || bgra.len() < (w * h * 4) as usize {
        return None;
    }
    let g = luma(bgra, w, h);
    let thr = match thresh {
        Thresh::Otsu => otsu(&g) + 8,
        Thresh::Fixed(t) => t,
    };
    let mut bw = vec![255u8; g.len()];
    let mut ink = 0usize;
    for (i, &v) in g.iter().enumerate() {
        if v as u32 >= thr {
            bw[i] = 0;
            ink += 1;
        }
    }
    let frac = ink as f32 / g.len() as f32;
    if frac > 0.55 || frac < 0.015 {
        return None;
    }
    Some((bw, w, h))
}

/// Segment a binarized (ink=0 / bg=255) image into per-digit normalized glyphs by
/// vertical ink projection. A column with any ink starts a run; a run of width ≥3
/// (or the trailing run) becomes a candidate digit. Direct port of
/// `ml/process_yt.py::segment`. Returns each accepted glyph as a 28×28 `0..1` buffer
/// (row-major, `len == SIZE*SIZE`).
fn segment(bw: &[u8], w: u32, h: u32) -> Vec<Vec<f32>> {
    let (wu, hu) = (w as usize, h as usize);
    let mut col = vec![0u32; wu];
    for y in 0..hu {
        for x in 0..wu {
            if bw[y * wu + x] == 0 {
                col[x] += 1;
            }
        }
    }
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let (mut in_run, mut st) = (false, 0usize);
    for x in 0..wu {
        if col[x] > 0 && !in_run {
            in_run = true;
            st = x;
        } else if col[x] == 0 && in_run {
            in_run = false;
            if x - st >= 3 {
                runs.push((st, x));
            }
        }
    }
    if in_run {
        // Trailing run is kept unconditionally (matches Python); `normalize`'s
        // width guard discards it if it's too narrow.
        runs.push((st, wu));
    }
    runs.into_iter()
        .filter_map(|(a, b)| normalize(bw, wu, hu, a, b))
        .collect()
}

/// Normalize one column slice `[a, b)` (full height) into a centered 28×28 glyph.
///
/// Finds the dense ink bbox inside the slice, rejects non-digit shapes (too short,
/// too thin, or too wide-for-its-height — e.g. plate-edge slashes), scales the bbox
/// so its long side is ~24px, and pastes it centered onto a white canvas, values
/// `0..1` (ink→0.0, bg→1.0). Direct port of `ml/process_yt.py::normalize`.
fn normalize(bw: &[u8], w: usize, h: usize, a: usize, b: usize) -> Option<Vec<f32>> {
    let (mut minx, mut maxx, mut miny, mut maxy) = (usize::MAX, 0usize, usize::MAX, 0usize);
    let mut any = false;
    for y in 0..h {
        for x in a..b {
            if bw[y * w + x] == 0 {
                any = true;
                minx = minx.min(x);
                maxx = maxx.max(x);
                miny = miny.min(y);
                maxy = maxy.max(y);
            }
        }
    }
    if !any {
        return None;
    }
    let (gw, gh) = (maxx - minx + 1, maxy - miny + 1);
    // digit-ish: tall enough, not a sliver, not wider than ~1.3× its height.
    if gh < 8 || gw < 2 || (gw as f32 / gh as f32) > 1.3 {
        return None;
    }

    // Source bbox as f32 in 0..255 (ink=0, bg=255), row-major gw×gh.
    let mut src = vec![0f32; gw * gh];
    for y in 0..gh {
        for x in 0..gw {
            src[y * gw + x] = bw[(miny + y) * w + (minx + x)] as f32;
        }
    }

    let s = (SIZE as f32 - 4.0) / gw.max(gh) as f32;
    let nw = ((gw as f32 * s) as usize).max(1);
    let nh = ((gh as f32 * s) as usize).max(1);
    let resized = resize_gray(&src, gw, gh, nw, nh);

    // Paste centered on a white (1.0) canvas; scale to 0..1.
    let mut canvas = vec![1.0f32; SIZE * SIZE];
    let ox = (SIZE - nw) / 2;
    let oy = (SIZE - nh) / 2;
    for y in 0..nh {
        for x in 0..nw {
            canvas[(oy + y) * SIZE + (ox + x)] = resized[y * nw + x] / 255.0;
        }
    }
    Some(canvas)
}

/// Bilinear resize of a single-channel f32 buffer `src` (`w`×`h`) to `dw`×`dh`.
/// Uses the same corner-aligned sampling as [`crate::vision::roi::resize_bgra`].
fn resize_gray(src: &[f32], w: usize, h: usize, dw: usize, dh: usize) -> Vec<f32> {
    if w == 0 || h == 0 || dw == 0 || dh == 0 {
        return Vec::new();
    }
    let mut dst = vec![0f32; dw * dh];
    let at = |xi: usize, yi: usize| src[yi * w + xi];
    let sx_scale = (w - 1) as f32 / (dw.max(2) - 1) as f32;
    let sy_scale = (h - 1) as f32 / (dh.max(2) - 1) as f32;
    for dy in 0..dh {
        let sy = (dy as f32 * sy_scale).clamp(0.0, (h - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(h - 1);
        let fy = sy - y0 as f32;
        for dx in 0..dw {
            let sx = (dx as f32 * sx_scale).clamp(0.0, (w - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(w - 1);
            let fx = sx - x0 as f32;
            let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
            let bot = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
            dst[dy * dw + dx] = top * (1.0 - fy) + bot * fy;
        }
    }
    dst
}

#[cfg(test)]
impl DigitOcr {
    /// Raw argmax over the 11 logits (no junk/confidence reject) — used by the
    /// parity test to compare tract's prediction against a reference ONNX runtime.
    fn argmax(&self, glyph: &[f32]) -> usize {
        let tensor: Tensor =
            tract_ndarray::Array4::from_shape_vec((1, 1, SIZE, SIZE), glyph.to_vec())
                .unwrap()
                .into();
        let result = self.model.run(tvec!(tensor.into())).unwrap();
        let view = result[0].to_plain_array_view::<f32>().unwrap();
        view.iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
            .unwrap()
            .0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_bgra(w: u32, h: u32, v: u8) -> Vec<u8> {
        vec![v; (w * h * 4) as usize]
    }

    /// A BGRA crop: dark field with a bright vertical bar (a digit-shaped stroke).
    fn bar_bgra(w: u32, h: u32, x0: u32, x1: u32, y0: u32, y1: u32) -> Vec<u8> {
        let mut b = solid_bgra(w, h, 12);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * w + x) * 4) as usize;
                b[i] = 240;
                b[i + 1] = 240;
                b[i + 2] = 240;
            }
        }
        b
    }

    #[test]
    fn model_loads_and_runs_end_to_end() {
        // The embedded ONNX model parses, optimizes, and runs: a blank crop is
        // rejected pre-model; a digit-shaped bar runs through the network and yields
        // either a valid digit (0..=9) or a reject — never a panic or out-of-range.
        let ocr = DigitOcr::new().expect("embedded digits11.onnx loads");
        assert_eq!(ocr.read_number(&solid_bgra(20, 28, 12), 20, 28, 2), None);
        let bar = bar_bgra(20, 28, 7, 13, 4, 24);
        let r = ocr.read_number(&bar, 20, 28, 2);
        assert!(matches!(r, None | Some(0..=9)), "got {r:?}");
        // Inference is deterministic.
        assert_eq!(r, ocr.read_number(&bar, 20, 28, 2));
    }

    /// Opt-in: assert tract's per-glyph predictions match a reference ONNX runtime
    /// (onnxruntime via `ml/gen_parity.py`) on real yt6 glyphs, proving the model
    /// port is faithful. Generate the fixture, then:
    /// `GIGI_PARITY_BIN=<abs path> cargo test -p gigi-core --features ocr -- --ignored parity`
    #[test]
    #[ignore = "needs GIGI_PARITY_BIN fixture from ml/gen_parity.py"]
    fn parity_with_reference_runtime() {
        let Ok(path) = std::env::var("GIGI_PARITY_BIN") else {
            return;
        };
        let bytes = std::fs::read(&path).expect("read parity fixture");
        let ocr = DigitOcr::new().unwrap();
        let mut off = 0usize;
        let rd_u32 = |off: &mut usize| {
            let v = u32::from_le_bytes(bytes[*off..*off + 4].try_into().unwrap());
            *off += 4;
            v
        };
        let n = rd_u32(&mut off) as usize;
        let mut agree = 0usize;
        for _ in 0..n {
            let mut glyph = vec![0f32; SIZE * SIZE];
            for px in glyph.iter_mut() {
                *px = f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
                off += 4;
            }
            let reference = rd_u32(&mut off) as usize;
            if ocr.argmax(&glyph) == reference {
                agree += 1;
            }
        }
        let frac = agree as f32 / n as f32;
        println!("tract vs reference argmax parity: {agree}/{n} = {frac:.4}");
        assert!(frac >= 0.99, "parity {frac:.4} < 0.99");
    }

    /// Opt-in micro-benchmark: time a single 28×28 inference over many iterations,
    /// to confirm the model is not a latency concern. Run:
    /// `cargo test -p gigi-core --features ocr --release -- --ignored --nocapture bench_inference`
    #[test]
    #[ignore = "timing micro-benchmark; run with --release --nocapture"]
    fn bench_inference() {
        let ocr = DigitOcr::new().unwrap();
        let glyph = vec![0.5f32; SIZE * SIZE];
        // Warm up.
        for _ in 0..50 {
            let _ = ocr.argmax(&glyph);
        }
        let iters = 5000u32;
        let start = std::time::Instant::now();
        for _ in 0..iters {
            let _ = ocr.argmax(&glyph);
        }
        let elapsed = start.elapsed();
        let per = elapsed.as_secs_f64() * 1e6 / iters as f64;
        println!("inference: {iters} iters in {elapsed:?} = {per:.1} µs/inference");
    }

    #[test]
    fn otsu_splits_bimodal() {
        // Half dark (10), half bright (240). Between-class variance is flat across
        // the whole empty gap, so the first maximizer (t=10) wins — matching the
        // Python `otsu`. What matters is the binarize cut `t+8` separates them:
        // 10 falls below (white bg), 240 at/above (black ink).
        let mut g = vec![10u8; 100];
        g.extend(std::iter::repeat(240u8).take(100));
        let thr = otsu(&g) + 8;
        assert!((10u32) < thr && thr <= 240, "thr={thr}");
    }

    #[test]
    fn binarize_rejects_blank_crop() {
        // A uniform crop has zero between-class structure → ~0 or ~all ink → reject.
        assert!(binarize(&solid_bgra(20, 20, 0), 20, 20, Thresh::Otsu).is_none());
    }

    #[test]
    fn binarize_marks_bright_as_ink() {
        // 10×10: a bright 3×3 block on a dark field → ink fraction in band, ink=0.
        let (w, h) = (10u32, 10u32);
        let mut bgra = solid_bgra(w, h, 20);
        for y in 3..6 {
            for x in 3..6 {
                let i = ((y * w + x) * 4) as usize;
                bgra[i] = 240;
                bgra[i + 1] = 240;
                bgra[i + 2] = 240;
            }
        }
        let (bw, _w, _h) = binarize(&bgra, w, h, Thresh::Otsu).unwrap();
        let ink = bw.iter().filter(|&&v| v == 0).count();
        assert_eq!(ink, 9, "the 3×3 bright block should be ink");
    }

    #[test]
    fn normalize_rejects_wide_slash() {
        // A short, wide ink bar (8 wide × 3 tall) fails the digit aspect/height guard.
        let (w, h) = (12usize, 12usize);
        let mut bw = vec![255u8; w * h];
        for y in 5..8 {
            for x in 2..10 {
                bw[y * w + x] = 0;
            }
        }
        assert!(normalize(&bw, w, h, 0, w).is_none());
    }

    #[test]
    fn normalize_accepts_tall_digit_and_centers() {
        // A tall narrow stroke (3 wide × 10 tall) is digit-ish → 28×28, has ink.
        let (w, h) = (16usize, 16usize);
        let mut bw = vec![255u8; w * h];
        for y in 3..13 {
            for x in 6..9 {
                bw[y * w + x] = 0;
            }
        }
        let g = normalize(&bw, w, h, 0, w).expect("tall stroke is a digit shape");
        assert_eq!(g.len(), SIZE * SIZE);
        assert!(g.iter().any(|&v| v < 0.5), "should contain ink");
        assert!(g.iter().any(|&v| v > 0.5), "should contain white");
    }

    #[test]
    fn segment_splits_two_columns() {
        // Two tall ink bars separated by a blank gap → two glyphs.
        let (w, h) = (24u32, 16u32);
        let (wu, hu) = (w as usize, h as usize);
        let mut bw = vec![255u8; wu * hu];
        for y in 3..13 {
            for x in 3..7 {
                bw[y * wu + x] = 0;
            }
            for x in 16..20 {
                bw[y * wu + x] = 0;
            }
        }
        assert_eq!(segment(&bw, w, h).len(), 2);
    }
}
