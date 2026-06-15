# gigi OCR — ONNX digit model handoff

Status as of 2026-06-15. Picks up the Phase-3 vision/OCR work: replacing the
finicky `Windows.Media.Ocr` score/health reader with a custom ONNX digit
classifier + temporal voting.

## TL;DR

- **Trained `ml/digits11.onnx`** — 11-class CNN (digits `0-9` + class `10` = junk/reject),
  415 KB, input `(1,1,28,28)` float `0..1` **black-ink-on-white**, output `logits[11]`.
- **Validated on a never-trained 1080p video (yt6):** 92.7% per-frame digit acc;
  YouTube-manual 100%; your-captures 94%; **junk rejection 97.9%**.
- **Temporal voting** (mode over a round) turns ~91.5%/frame → **~100% effective**
  (29/29 rounds on yt6). This is the real accuracy lever, not more data.
- **Wired into Rust** behind the `ocr-onnx` feature (pure-Rust `tract`, not `ort`):
  segment → classify → reject → temporal vote. Builds, 62 tests pass, 100% model
  parity vs onnxruntime. Only live in-game validation remains. See bottom section.
- Constraints still in force: **READ-ONLY** (capture our own screen only; no memory
  read/injection/input automation; Vanguard-safe); **gigi-core stays FFI-free**
  (`ort` is a pure-Rust crate — OK; napi crate stays a thin adapter).

## Why a custom model (not Overwolf's)

Overwolf's digit OCR is compiled into proprietary `vgep.dll` — no portable weights,
undocumented ABI, and loading it would break the FFI-free rule. So we built the
equivalent ourselves. Legit and now validated. (See `reference/overwolf-source.md`,
`reference/vision-ocr.md`.)

## Results (held-out)

| Test | Accuracy |
|---|---|
| yt6 @1080p (NEVER trained, diff resolution) | 92.7% (38/41) |
| YouTube manual held-out | 100% (28/28) |
| Your captures held-out | 94% (16/17) |
| Junk rejection (recall) | 97.9% (1111/1135) |
| **Score read per-frame (yt6, raw)** | **91.5%** |
| **Score read VOTED per round (yt6)** | **100% (29/29)** |

Diagnosis of yt6's 3 misses: 1 genuine model error (`6→4`), 1 segmentation artifact
(clipped `0`→sliver), 1 was a mislabel in the test set (an `8` labeled `1`). Model is
~95%+ on clean crops; the rest is crop quality, which voting + reject handle.

## How the data was built

1. **Live captures** (your screen, 2 sessions): `GIGI_VISION_DEBUG=<abs dir>` makes
   `crates/gigi-core/src/vision/capture.rs` stream the 3 ROIs every frame to
   `<dir>/seq/`. Gave abundant `0-4`, few `5-8`, no `9`.
2. **YouTube VODs** (6 total, all 16:9 → ROIs land with zero re-tuning):
   - Train: yt (1440p), yt2 (1440p), yt3/yt5 (4K→capped 1440p), yt4 (1440p)
   - **Test (held out): yt6 @1080p** — different resolution on purpose.
   - URLs: yt=Ss5vMXNQ6rI, yt2=NuHZCeE0Q6k, yt3=qQ7fD9HuClI, yt4=7AWnqQ3nsek,
     yt5=fjyYyLiZg5E, yt6=Xw9unURyJFs. (Downloaded for personal model training only.)
3. YouTube digits are mid-gray (vs your near-white) → **Otsu** binarization per crop.
   Binarize-before-classify neutralizes compression/color differences across sources.
4. **2-stage self-training:** naive pseudo-labeling polluted class `4` with diagonal
   plate-edge slashes. Fix: train the junk-aware model first, then re-harvest
   (`GIGI_HARVEST11=1`) so slashes → junk, not `4`. Cleaned pseudo lifted accuracy.

## File inventory (`ml/`)

Pipeline scripts (run with `$env:PYTHONIOENCODING="utf-8"`):
- `gen_dataset.py` — 25k synthetic Bahnschrift digits (DIN-family ≈ Valorant HUD font) → `dataset.npz`
- `gen_junk.py` — synthetic junk (slashes/blobs/triangles/noise/fragments) → `junk_synth.npz`
- `dump_to_png.py`, `extract_real.py` — convert/segment your live-capture dumps
- `process_yt.py` — per-video: ROI-crop → Otsu binarize → segment → dedup → `<VIDEO>_unique.npz` + label montages. Set `GIGI_YT_VIDEO=yt3` etc.
- `verify_yt_roi.py` — sanity-check ROI alignment on a new video
- `harvest.py` — pseudo digit-labels + real junk from train pools → `pseudo_digits.npz`, `junk_real.npz` (`GIGI_HARVEST11=1` uses the 11-class model)
- `train11.py` — **the trainer**. `Net11` (2 conv + 2 fc, 11 classes). `GIGI_USE_PSEUDO=1` includes pseudo. → `digits11.onnx` + `digits11.pt`
- `diag_errors.py` — show yt6 misclassifications
- `temporal_demo.py` — **proves voting**: per-frame vs voted score accuracy on yt6
- (older 10-class: `train.py`/`final_train.py`/`yt_train.py` → `digits.onnx`; superseded)

Key artifacts:
- `digits11.onnx` / `digits11.pt` — **the model to ship**
- `dataset.npz`, `junk_synth.npz`, `junk_real.npz`, `pseudo_digits.npz` — training data
- `*_unique.npz` (yt..yt6) — deduped glyph pools
- `yt6_labels.json` — held-out test labels (manual; note: one entry mislabeled — an `8` tagged `1`)
- `realcrops/_*.png` — all labeling/verification montages

Labels live IN the scripts: `YT_LABELS`/`YT2_LABELS` (`yt_train.py`),
`SESSION_LABELS`/`REAL_LABELS` (`final_train.py`/`train.py`), `YT6` (`yt6_labels.json`).

## Reproduce the model

```pwsh
$env:PYTHONIOENCODING="utf-8"
python ml/gen_dataset.py            # synthetic digits
python ml/gen_junk.py               # synthetic junk
# (per-video pools already built: ml/*_unique.npz)
python ml/train11.py                # stage 1 (no pseudo) -> digits11.onnx
$env:GIGI_HARVEST11="1"; python ml/harvest.py    # re-harvest clean pseudo
$env:GIGI_USE_PSEUDO="1"; python ml/train11.py   # stage 2 -> final digits11.onnx
python ml/temporal_demo.py          # show voting result
```
Env: Python 3.14, torch 2.10, onnx/onnxruntime present. yt-dlp + ffmpeg installed.

## Preprocessing contract (must match in Rust)

Per ROI crop (BGRA): luma → **binarize** (bright pixel = ink/black, else white).
Score digits are near-white (live) / mid-gray (video) → use Otsu OR a high luma
threshold. Then **segment** by vertical ink-projection into per-digit boxes, **bbox**
each, **resize keeping aspect** into a 28×28 white canvas (digit ~24px, centered),
values `0..1`. Feed each digit to the model.

## DONE — wired into Rust (2026-06-15)

The ONNX backend + temporal voting are implemented behind a new
`ocr-onnx` feature (`ocr-onnx = ["ocr", "dep:tract-onnx"]`). It builds, all 62
gigi-core tests pass, and the model port is proven faithful (see parity below).

**Crate chosen: `tract` (Sonos), NOT `ort`.** `ort` is *not* pure-Rust — it links
Microsoft's native ONNX Runtime (C++), which would contradict gigi-core's "No FFI"
package promise. `tract` is genuinely pure-Rust; for a 2-conv/2-fc CNN the perf
difference is sub-millisecond. Parity check: tract's argmax matches onnxruntime on
**871/871 (100%)** real yt6 glyphs (`ml/gen_parity.py` → `parity.bin`, consumed by
the `parity_with_reference_runtime` ignored test).

What was built:
- `crates/gigi-core/src/vision/digits.rs` — `DigitOcr`: embeds `digits11.onnx`
  (`include_bytes!`, copied to the crate), loads via `tract_onnx::onnx()...into_runnable()`,
  and ports the Python contract exactly: Rec.601 luma → **Otsu** (`g >= t+8` ink) →
  reject (`frac >0.55 || <0.015`) → **segment** by column-gap runs (≥3px) →
  **normalize** each (bbox, reject `h<8 / w<2 / w·h⁻¹>1.3`, scale long side→24px,
  center on 28×28 white, `/255`) → classify → softmax → **reject class 10 (junk) or
  conf < 0.80**. Unit-tested (otsu/binarize/segment/normalize) + an end-to-end
  smoke test that runs the embedded model.
- `crates/gigi-core/src/vision/worker.rs` — runtime backend select (`make_backend`,
  ONNX default, `GIGI_OCR_BACKEND=windows` forces v1 for A/B). **Temporal voting:**
  `ScoreVoter` (per-`(round,phase)` majority, emit after `SCORE_MIN_VOTES=3` agree),
  `HealthWindow` (rolling window 3, emit on ≥2 of last 3). Both backends route through
  the voters; emit on snapshot change only.
- `crates/gigi-core/src/vision/capture.rs` — score now cropped & sent **every frame**
  stamped with `(round, phase)` (was once-per-transition) so voting has samples;
  `CropJob::Score` gained `round`/`phase` fields; channel bumped 4→8.
- Cargo: `tract-onnx = "0.23"` in workspace deps; `ocr-onnx` feature on core + CLI.

Run it: `cargo run -p rust-cli --features ocr-onnx -- --ocr`
A/B vs Windows: prefix with `GIGI_OCR_BACKEND=windows`.

**LIVE-VALIDATED (2026-06-15, real 2560×1440 match).** ONNX backend + voting +
window capture all confirmed in-game: emitted correct `score` and `health` events.
ROIs aligned with zero re-tuning. One bug found & fixed during live test:
**adaptive Otsu floods on the local team's bright score plate** (whole plate → ink,
`frac>0.55` reject) and over-includes anti-aliasing on the large 3-digit "100"
health number — so `allies` and `health` silently read nothing while `enemies`
(darker plate) worked. Fix: `digits.rs::read_number` now tries binarization
strategies in order — adaptive **Otsu**, then a **fixed high threshold (200)** that
isolates the near-white glyph — and accepts the first clean, confident read.
Verified on the live frames: allies 0/20→18/20, health 0/20→18/20, enemies 17/20.
(Live debug scripts: `ml/read_live.py`, `read_live2.py`, `dbg_one.py`; crops dumped
via `GIGI_VISION_DEBUG=<abs dir>` → `<dir>/seq/`.) Expected steady-state: per-frame
~92% → effective ~100% on stable values via voting, junk frames rejected.

## Data expansion + verified test set (2026-06-15, session 2)

Added 6 more user-provided 16:9 VODs (**yt7–yt12**, ~3.6k frames → 4350 new unique
glyphs; `fetch_videos.py` downloads ≤1440p + samples frames). All ROI-verified
(`verify_yt_roi.py`, now `GIGI_YT_VIDEO`-parametrized). Pools added to
`harvest.py::TRAIN_POOLS` (yt6 **and yt12** are held-out tests).

**Built a real held-out test set: `yt12_labels.json`** — 742 glyphs hand-labeled by
Claude (vision) from `label_montage.py` sheets, then QC'd: `cross_check.py` compares
my labels vs the CNN; I re-examined every disagreement at zoom (`zoom_idx.py`) and
fixed 5 of my own mislabels. Net **271 verified digits** (vs yt6's 41) — finally
enough to measure honestly.

**Findings (honest):**
- Self-training on the new data does **NOT** improve per-frame *digit* accuracy
  (94.1% on yt12, tied with baseline). Pseudo-labels reinforce the model's own
  confusions and starve the classes it's worst at (1,2 got fewest, 0 flooded) — so
  raw ×40 pseudo even *regressed* the model. Fix: **`augset_balanced`** in
  `train11.py` feeds pseudo balanced + bounded (~2500/class) instead of ×40 raw.
- What the new data **does** improve: **junk recall 84.1% → 89.2%** on held-out yt12
  (and the model fails *safe* — rejects rather than emitting a confident wrong
  digit, which is better for voting). So the **balanced model trained on 11 videos
  is the better deployment model** and is now **shipped** (embedded
  `digits11.onnx` updated; 62 tests pass; tract-vs-onnxruntime parity **871/871 =
  100%**; CLI builds).
- **True weak classes are 6 and 9** (6→4 confident confusion; 9→7 / 9→reject), NOT
  the 0/1/2/8 the tiny 41-sample yt6 implied. The big test set corrected that.

**Broke the ceiling with verified hard-class labels (the shipped model).** Active
learning: `select_hard.py` pulls confusion-zone glyphs from yt7–yt11 (model predicts
4/6/7/9 or rejects a digit-like crop) → 386 tiles → I labeled them
(`hard_labels.json` + `hard_manifest.json`) → `build_verified.py` → **177 verified
digits (44×6, 40×9, 60×4, 31×7) + 209 verified junk**. `train11.py` now adds these
as a heavily-augmented source (`augset_balanced`, ~3000/class) so correct labels own
the classes pseudo can't. Result on held-out yt12 (verified data is yt7–11 only):
**94.1% → 95.6% digit acc**; class **6: 0.88→0.92**, class **9: 0.84→0.94**; the
`6→4` / `9→7` confident-wrong errors are gone (now reject = safe); junk recall held
89.6%. Tiny class-1 dip (3/26→0, verified set had no 1s) — within noise. Shipped:
embedded `digits11.onnx` = this model, 62 tests pass, parity 871/871 = 100%, CLI ok.

Model variants in `ml/`: `digits11_baseline.*` (pre-session), `digits11_clean.*`
(11-video balanced), `digits11_balanced.*` (yt12-contaminated), **`digits11_verified.*`
(= shipped)**.

**Next lever (diminishing):** a few verified 0/1 labels to recover the small class-1
dip, and 2nd-labeler (external VLM) on the yt12 test for extra confidence. Otherwise
per-frame digit acc (~95–96%) is at the architecture ceiling; voting carries the rest.

## Health monotonic prior + ONNX-as-default (2026-06-15, session 3)

- **Health hardening.** `HealthWindow` (worker.rs) now carries `round` and a
  monotonic-within-a-life prior. The `>=2 of 3` window drops *lone* misreads but not
  one that *repeats*; the prior catches that: a new round clears state (so the reset
  to full is trusted), and within a round an *upward* HP jump is accepted only if
  it's small (≤`HEALTH_HEAL_STEP`=15, a heal tick) or unanimous in the window (a
  sustained truth, which a transient misread never is). Decreases stay ungated so
  real damage is never lagged. `CropJob::Health` gained `round`. Unit-tested.
- **ONNX promoted to the default backend.** Folded `tract-onnx` into the `ocr`
  feature, so any vision build (`--features ocr`) now gets the ONNX reader by default
  (Windows still selectable at runtime via `GIGI_OCR_BACKEND=windows`). `ocr-onnx` is
  now a back-compat alias for `ocr`. The bare `gigi-core` build stays dependency-free
  / FFI-free (vision is still opt-in), so gigi-node's lean default is unaffected.
  64 tests pass (no warnings); core/CLI/node all build.

## Open items / caveats

- Fix the one mislabeled entry in `yt6_labels.json` (an `8` tagged `1`) before quoting
  yt6 as exactly 92.7%.
- 16:9 only. Non-16:9 (4:3 / ultrawide) needs a second ROI table (HUD shifts).
- Diminishing returns on more training data — voting + segmentation are the levers now.
- Memory note: `~/.claude/.../memory/onnx-ocr-spike.md` has the running summary.
