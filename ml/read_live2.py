"""Validate the proposed fix: try multiple binarizations per crop (Otsu, then a
fixed high threshold for the bright-plate / anti-alias cases) and accept the first
that yields a clean, confident digit read. Reports per-ROI mode over last N frames."""
import os, glob, struct
from collections import Counter
import numpy as np
import onnxruntime as ort
from PIL import Image
from process_yt import otsu, segment as _seg

HERE = os.path.dirname(__file__)
SEQ = os.path.join(HERE, "livedbg", "seq")
N = 20
JUNK, CONF = 10, 0.80
THRESHOLDS = ["otsu", 200]   # strategies tried in order

sess = ort.InferenceSession(os.path.join(HERE, "digits11.onnx"),
                            providers=["CPUExecutionProvider"])
iname = sess.get_inputs()[0].name


def load_bin(path):
    b = open(path, "rb").read()
    w, h = struct.unpack("<II", b[:8])
    arr = np.frombuffer(b[8:], np.uint8).reshape(h, w, 4)
    return Image.fromarray(arr[:, :, 2::-1].copy(), "RGB")


def binarize_thr(rgb, mode):
    g = np.asarray(rgb.convert("L"), np.float32)
    t = otsu(g) + 8 if mode == "otsu" else mode
    bw = np.where(g >= t, 0, 255).astype(np.uint8)
    frac = (bw == 0).mean()
    if frac > 0.55 or frac < 0.015:
        return None
    return bw


def classify(glyph):
    logits = sess.run(None, {iname: glyph[None, None].astype(np.float32)})[0][0]
    e = np.exp(logits - logits.max()); p = e / e.sum()
    i = int(p.argmax())
    return None if (i == JUNK or p[i] < CONF) else i


def read_one(bw, maxd):
    digs = _seg(bw)
    if not (1 <= len(digs) <= maxd):
        return None
    out = []
    for g in digs:
        d = classify(g)
        if d is None:
            return None
        out.append(d)
    return int("".join(map(str, out)))


def read_number(rgb, maxd):
    for mode in THRESHOLDS:
        bw = binarize_thr(rgb, mode)
        if bw is None:
            continue
        r = read_one(bw, maxd)
        if r is not None:
            return r
    return None


def run(kind, maxd):
    files = sorted(glob.glob(os.path.join(SEQ, f"*_{kind}.bin")))[-N:]
    reads = [read_number(load_bin(f), maxd) for f in files]
    valid = [r for r in reads if r is not None]
    mode = Counter(valid).most_common(1)[0][0] if valid else None
    print(f"{kind:8s}: mode={mode}  valid={len(valid)}/{len(reads)}  reads={reads[-12:]}")


run("allies", 2)
run("enemies", 2)
run("health", 3)
