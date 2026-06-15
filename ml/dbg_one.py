"""Stage-by-stage diagnosis of why a live crop reads None. Shows Otsu threshold,
ink fraction, segment count, and per-glyph aspect for the latest allies/health
crops, and saves their binarized images."""
import os, glob, struct
import numpy as np
from PIL import Image
from process_yt import otsu, ROIS

HERE = os.path.dirname(__file__)
SEQ = os.path.join(HERE, "livedbg", "seq")


def load_bin(path):
    b = open(path, "rb").read()
    w, h = struct.unpack("<II", b[:8])
    arr = np.frombuffer(b[8:], np.uint8).reshape(h, w, 4)
    return Image.fromarray(arr[:, :, 2::-1].copy(), "RGB")


def diag(kind):
    fs = sorted(glob.glob(os.path.join(SEQ, f"*_{kind}.bin")))
    if not fs:
        print(f"{kind}: no files"); return
    rgb = load_bin(fs[-1])
    g = np.asarray(rgb.convert("L"), np.float32)
    t = otsu(g)
    bw = np.where(g >= t + 8, 0, 255).astype(np.uint8)
    frac = (bw == 0).mean()
    print(f"\n=== {kind} ({rgb.size[0]}x{rgb.size[1]}) ===")
    print(f"  luma min/med/max = {g.min():.0f}/{np.median(g):.0f}/{g.max():.0f}")
    print(f"  otsu t={t}  thr={t+8}  ink_frac={frac:.3f}  "
          f"{'REJECT(>0.55)' if frac>0.55 else 'REJECT(<0.015)' if frac<0.015 else 'ok'}")
    # column runs
    col = (bw == 0).sum(0)
    runs = []
    inrun = False; st = 0
    for x, v in enumerate(col):
        if v > 0 and not inrun: inrun, st = True, x
        elif v == 0 and inrun:
            inrun = False
            if x - st >= 3: runs.append((st, x))
    if inrun: runs.append((st, len(col)))
    print(f"  column runs(>=3): {runs}")
    for a, b in runs:
        sub = bw[:, a:b]
        ys, xs = np.where(sub == 0)
        if len(xs) == 0:
            print(f"    run[{a}:{b}] empty"); continue
        hh = ys.max()-ys.min()+1; ww = xs.max()-xs.min()+1
        bad = []
        if hh < 8: bad.append("h<8")
        if ww < 2: bad.append("w<2")
        if ww/hh > 1.3: bad.append(f"w/h={ww/hh:.2f}>1.3")
        print(f"    run[{a}:{b}] glyph {ww}x{hh} {'REJECT '+','.join(bad) if bad else 'ok'}")
    # also try a fixed high threshold (like the Windows path) for the plate case
    for thr in (200, 220, 235):
        bwf = np.where(g >= thr, 0, 255).astype(np.uint8)
        print(f"  fixed thr={thr}: ink_frac={(bwf==0).mean():.3f}")
    Image.fromarray(bw).resize((bw.shape[1]*4, bw.shape[0]*4), Image.NEAREST)\
        .save(os.path.join(HERE, "livedbg", f"_bin_{kind}.png"))


for k in ("allies", "enemies", "health"):
    diag(k)
print("\nsaved _bin_*.png in livedbg/")
