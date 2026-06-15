"""Extract real digit crops from captured ROIs using the SAME preprocessing as
the Rust pipeline (binarize bright->black @230, autocrop, normalize to 28x28),
and lay them out in a labeled grid so we can assign ground-truth labels."""
import os, struct, glob
import numpy as np
from PIL import Image, ImageDraw, ImageFont

TEMP = os.environ["TEMP"]
HERE = os.path.dirname(__file__)
SIZE = 28
SCORE_THR = 230
HEALTH_THR = 180


def load_bin(path):
    with open(path, "rb") as f:
        data = f.read()
    w, h = struct.unpack_from("<II", data, 0)
    img = Image.frombytes("RGBA", (w, h), data[8:8 + w * h * 4])
    b, g, r, a = img.split()
    return Image.merge("RGB", (r, g, b))


def luma(img):
    a = np.asarray(img, dtype=np.float32)
    return (0.299 * a[:, :, 0] + 0.587 * a[:, :, 1] + 0.114 * a[:, :, 2])


def binarize(img, thr):
    """bright -> ink(0 black), else white(255). returns uint8 array."""
    L = luma(img)
    return np.where(L >= thr, 0, 255).astype(np.uint8)


def ink_bbox(bw):
    ys, xs = np.where(bw == 0)
    if len(xs) == 0:
        return None
    return xs.min(), ys.min(), xs.max() + 1, ys.max() + 1


def normalize(bw):
    bbox = ink_bbox(bw)
    if bbox is None:
        return None
    x0, y0, x1, y1 = bbox
    crop = Image.fromarray(bw[y0:y1, x0:x1])
    gw, gh = crop.size
    scale = (SIZE - 4) / max(gw, gh)
    nw, nh = max(1, int(gw * scale)), max(1, int(gh * scale))
    crop = crop.resize((nw, nh), Image.BILINEAR)
    canvas = Image.new("L", (SIZE, SIZE), 255)
    canvas.paste(crop, ((SIZE - nw) // 2, (SIZE - nh) // 2))
    return canvas


def segment_digits(bw):
    """Split a multi-digit binarized image into per-digit columns via vertical
    ink projection (gaps where a column has no ink)."""
    col_ink = (bw == 0).sum(axis=0)
    cols = []
    in_run = False
    start = 0
    for x, v in enumerate(col_ink):
        if v > 0 and not in_run:
            in_run, start = True, x
        elif v == 0 and in_run:
            in_run = False
            if x - start >= 3:
                cols.append((start, x))
    if in_run:
        cols.append((start, len(col_ink)))
    out = []
    for (a, b) in cols:
        sub = bw[:, a:b]
        nb = normalize(sub)
        if nb is not None:
            out.append(nb)
    return out


def main():
    items = []  # (label_hint, PIL 28x28)
    # score single digits
    for d in sorted(glob.glob(os.path.join(TEMP, "gigidbg*"))):
        tag = os.path.basename(d)
        for kind in ("allies", "enemies"):
            p = os.path.join(d, f"gigi_roi_{kind}.bin")
            if os.path.exists(p):
                bw = binarize(load_bin(p), SCORE_THR)
                # score ROI may catch plate edges; keep densest single component
                n = normalize(bw)
                if n is not None:
                    items.append((f"{tag}/{kind[:3]}", n))
        # health: segment
        hp = os.path.join(d, "gigi_roi_health.bin")
        if os.path.exists(hp):
            bw = binarize(load_bin(hp), HEALTH_THR)
            for j, dig in enumerate(segment_digits(bw)):
                items.append((f"{tag}/h{j}", dig))

    print(f"extracted {len(items)} real crops")
    # save arrays for later eval (labels filled in by hand after viewing)
    np.savez_compressed(os.path.join(HERE, "real_unlabeled.npz"),
                        X=np.stack([np.asarray(im, np.float32) / 255 for _, im in items])[:, None],
                        tags=np.array([t for t, _ in items]))

    # labeled grid: tile + index so we can read ground truth
    cols = 10
    rows = (len(items) + cols - 1) // cols
    cell = SIZE + 18
    canvas = Image.new("RGB", (cols * cell, rows * cell), (60, 60, 60))
    d = ImageDraw.Draw(canvas)
    try:
        f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consola.ttf"), 11)
    except Exception:
        f = ImageFont.load_default()
    for i, (tag, im) in enumerate(items):
        x = (i % cols) * cell
        y = (i // cols) * cell
        canvas.paste(im.convert("RGB"), (x + 2, y + 2))
        d.text((x + 2, y + SIZE + 2), str(i), fill=(255, 255, 0), font=f)
    out = os.path.join(HERE, "realcrops", "_real_indexed.png")
    canvas.save(out)
    print("wrote", out, "grid", cols, "x", rows)


if __name__ == "__main__":
    main()
