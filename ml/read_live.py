"""Read the live ROI dumps (livedbg/seq/*.bin) with digits11.onnx, exactly as the
Rust backend does: Otsu binarize -> segment -> normalize -> classify (reject junk/
low-conf). Prints per-frame reads + the mode (what temporal voting would emit) for
allies/enemies/health over the last N frames, and saves a montage PNG to eyeball."""
import os, glob, struct
from collections import Counter
import numpy as np
import onnxruntime as ort
from PIL import Image
from process_yt import binarize, segment

HERE = os.path.dirname(__file__)
SEQ = os.path.join(HERE, "livedbg", "seq")
N = 20            # last N frames per ROI
JUNK, CONF = 10, 0.80

sess = ort.InferenceSession(os.path.join(HERE, "digits11.onnx"),
                            providers=["CPUExecutionProvider"])
iname = sess.get_inputs()[0].name


def load_bin(path):
    b = open(path, "rb").read()
    w, h = struct.unpack("<II", b[:8])
    arr = np.frombuffer(b[8:], np.uint8).reshape(h, w, 4)  # BGRA
    return Image.fromarray(arr[:, :, 2::-1].copy(), "RGB")  # -> RGB


def classify(glyph):
    logits = sess.run(None, {iname: glyph[None, None].astype(np.float32)})[0][0]
    e = np.exp(logits - logits.max()); p = e / e.sum()
    i = int(p.argmax())
    return None if (i == JUNK or p[i] < CONF) else i


def read_number(rgb, maxd):
    bw = binarize(rgb)
    if bw is None:
        return None
    digs = segment(bw)
    if not (1 <= len(digs) <= maxd):
        return None
    out = []
    for g in digs:
        d = classify(g)
        if d is None:
            return None
        out.append(d)
    return int("".join(map(str, out)))


def run(kind, maxd):
    files = sorted(glob.glob(os.path.join(SEQ, f"*_{kind}.bin")))[-N:]
    reads = []
    for f in files:
        reads.append(read_number(load_bin(f), maxd))
    valid = [r for r in reads if r is not None]
    mode = Counter(valid).most_common(1)[0][0] if valid else None
    print(f"{kind:8s}: mode={mode}  valid={len(valid)}/{len(reads)}  reads={reads}")
    return files


def main():
    if not os.path.isdir(SEQ):
        print("no seq dir yet"); return
    run("allies", 2)
    run("enemies", 2)
    files = run("health", 3)
    # montage of last few crops of each kind for eyeballing
    kinds = ["allies", "enemies", "health"]
    tiles = []
    for k in kinds:
        fs = sorted(glob.glob(os.path.join(SEQ, f"*_{k}.bin")))[-1:]
        for f in fs:
            img = load_bin(f).resize((120, 80), Image.NEAREST)
            tiles.append((k, img))
    if tiles:
        W = sum(t[1].width for t in tiles) + 10 * len(tiles)
        canvas = Image.new("RGB", (W, 100), (40, 40, 40))
        x = 5
        for _, img in tiles:
            canvas.paste(img, (x, 10)); x += img.width + 10
        out = os.path.join(HERE, "livedbg", "_live_crops.png")
        canvas.save(out); print("saved", out)


if __name__ == "__main__":
    main()
