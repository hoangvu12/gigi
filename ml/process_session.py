"""Process a capture_session/seq dump into labeled digit candidates.
- health crops: binarize -> segment into per-digit 28x28
- score crops:  binarize @230 -> single digit 28x28
Then greedily dedup near-identical glyphs (consecutive frames repeat) and emit an
indexed montage of UNIQUE glyphs to hand-label, plus arrays for label expansion."""
import os, glob, struct
import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(__file__)
# all batch dirs: current seq + any preserved seq_batch*
CSESS = os.path.join(HERE, "capture_session")
SEQ_DIRS = [os.path.join(CSESS, "seq")] + sorted(glob.glob(os.path.join(CSESS, "seq_batch*")))
SIZE = 28
SCORE_THR = 230
HEALTH_THR = 180
DEDUP_L2 = 6.0  # squared-L2 over 0..1 28x28; below this = "same glyph"


def load_bin(path):
    with open(path, "rb") as f:
        data = f.read()
    w, h = struct.unpack_from("<II", data, 0)
    img = Image.frombytes("RGBA", (w, h), data[8:8 + w * h * 4])
    b, g, r, a = img.split()
    return Image.merge("RGB", (r, g, b))


def luma(img):
    a = np.asarray(img, np.float32)
    return 0.299 * a[:, :, 0] + 0.587 * a[:, :, 1] + 0.114 * a[:, :, 2]


def binarize(img, thr):
    return np.where(luma(img) >= thr, 0, 255).astype(np.uint8)


def normalize(bw):
    ys, xs = np.where(bw == 0)
    if len(xs) == 0:
        return None
    crop = Image.fromarray(bw[ys.min():ys.max() + 1, xs.min():xs.max() + 1])
    gw, gh = crop.size
    # reject implausible aspect (plate-edge slashes are very wide/thin or huge)
    if gh < 6 or gw < 2:
        return None
    s = (SIZE - 4) / max(gw, gh)
    nw, nh = max(1, int(gw * s)), max(1, int(gh * s))
    crop = crop.resize((nw, nh), Image.BILINEAR)
    canvas = Image.new("L", (SIZE, SIZE), 255)
    canvas.paste(crop, ((SIZE - nw) // 2, (SIZE - nh) // 2))
    return np.asarray(canvas, np.float32) / 255.0


def segment(bw):
    col = (bw == 0).sum(axis=0)
    runs, inrun, st = [], False, 0
    for x, v in enumerate(col):
        if v > 0 and not inrun:
            inrun, st = True, x
        elif v == 0 and inrun:
            inrun = False
            if x - st >= 3:
                runs.append((st, x))
    if inrun:
        runs.append((st, len(col)))
    out = []
    for a, b in runs:
        n = normalize(bw[:, a:b])
        if n is not None:
            out.append(n)
    return out


def collect():
    glyphs = []  # (source, np 28x28)
    for SEQ in SEQ_DIRS:
        if not os.path.isdir(SEQ):
            continue
        for p in sorted(glob.glob(os.path.join(SEQ, "*_health.bin"))):
            for g in segment(binarize(load_bin(p), HEALTH_THR)):
                glyphs.append(("h", g))
        for kind in ("allies", "enemies"):
            for p in sorted(glob.glob(os.path.join(SEQ, f"*_{kind}.bin"))):
                n = normalize(binarize(load_bin(p), SCORE_THR))
                if n is not None:
                    glyphs.append((kind[0], n))
    return glyphs


def dedup(glyphs):
    reps = []  # (vec, count, img)
    for _, g in glyphs:
        v = g.ravel()
        best, bi = 1e9, -1
        for i, (rv, _, _) in enumerate(reps):
            d = float(((rv - v) ** 2).sum())
            if d < best:
                best, bi = d, i
        if best < DEDUP_L2:
            rv, c, im = reps[bi]
            reps[bi] = (rv, c + 1, im)
        else:
            reps.append((v, 1, g))
    return reps


def main():
    glyphs = collect()
    print(f"segmented glyph instances: {len(glyphs)}")
    reps = dedup(glyphs)
    reps.sort(key=lambda r: -r[1])
    print(f"unique glyphs after dedup: {len(reps)}")
    # save for label expansion
    np.savez_compressed(os.path.join(HERE, "session_unique.npz"),
                        X=np.stack([im for _, _, im in reps])[:, None].astype(np.float32),
                        counts=np.array([c for _, c, _ in reps]))
    # montage
    cols = 12
    rows = (len(reps) + cols - 1) // cols
    cell = SIZE + 20
    canvas = Image.new("RGB", (cols * cell, rows * cell), (60, 60, 60))
    d = ImageDraw.Draw(canvas)
    try:
        f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consola.ttf"), 10)
    except Exception:
        f = ImageFont.load_default()
    for i, (_, c, im) in enumerate(reps):
        x = (i % cols) * cell
        y = (i // cols) * cell
        canvas.paste(Image.fromarray((im * 255).astype("uint8")).convert("RGB"), (x + 2, y + 2))
        d.text((x + 2, y + SIZE + 2), f"{i}:{c}", fill=(255, 220, 0), font=f)
    out = os.path.join(HERE, "realcrops", "_session_unique.png")
    canvas.save(out)
    print("wrote", out, f"({cols}x{rows} grid, label as idx:count)")


if __name__ == "__main__":
    main()
