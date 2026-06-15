"""Extract digit glyphs from YouTube gameplay frames. ROIs from RoiTable::default;
Otsu binarization per crop (bright text -> black ink on white) to handle the
video's mid-gray digits; segment all three ROIs into digits; dedup; montage for
labeling. Non-game frames produce junk that's dropped at label time / by filters."""
import os, glob
import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(__file__)
# process one video at a time so each gets a stable, independently-labeled npz.
# Set VIDEO to the subdir name; outputs <VIDEO>_unique.npz + _<VIDEO>_label_*.png
VIDEO = os.environ.get("GIGI_YT_VIDEO", "yt")
FRAME_DIRS = [os.path.join(HERE, VIDEO, "frames")]
SIZE = 28
ROIS = {
    "allies": (0.4141, 0.0306, 0.4492, 0.0694),
    "enemies": (0.5508, 0.0306, 0.5859, 0.0694),
    "health": (0.3055, 0.9250, 0.3469, 0.9792),
}
DEDUP_L2 = 6.0


def otsu(gray):
    hist, _ = np.histogram(gray, bins=256, range=(0, 256))
    total = gray.size
    sumv = np.dot(np.arange(256), hist)
    sumB = wB = 0.0
    best_t, best_var = 128, -1.0
    for t in range(256):
        wB += hist[t]
        if wB == 0:
            continue
        wF = total - wB
        if wF == 0:
            break
        sumB += t * hist[t]
        mB = sumB / wB
        mF = (sumv - sumB) / wF
        var = wB * wF * (mB - mF) ** 2
        if var > best_var:
            best_var, best_t = var, t
    return best_t


def binarize(rgb):
    g = np.asarray(rgb.convert("L"), np.float32)
    t = otsu(g)
    bw = np.where(g >= t + 8, 0, 255).astype(np.uint8)  # bright -> ink(black)
    # reject crops that are mostly ink (bright menu panels) or nearly empty
    frac = (bw == 0).mean()
    if frac > 0.55 or frac < 0.015:
        return None
    return bw


def normalize(bw):
    ys, xs = np.where(bw == 0)
    if len(xs) == 0:
        return None
    h, w = ys.max() - ys.min() + 1, xs.max() - xs.min() + 1
    if h < 8 or w < 2 or w / h > 1.3:  # digit-ish aspect (reject wide slashes)
        return None
    crop = Image.fromarray(bw[ys.min():ys.max() + 1, xs.min():xs.max() + 1])
    s = (SIZE - 4) / max(w, h)
    nw, nh = max(1, int(w * s)), max(1, int(h * s))
    crop = crop.resize((nw, nh), Image.BILINEAR)
    canvas = Image.new("L", (SIZE, SIZE), 255)
    canvas.paste(crop, ((SIZE - nw) // 2, (SIZE - nh) // 2))
    return np.asarray(canvas, np.float32) / 255.0


def segment(bw):
    col = (bw == 0).sum(0)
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


def crop_roi(img, f):
    w, h = img.size
    return img.crop((int(f[0] * w), int(f[1] * h), int(f[2] * w), int(f[3] * h)))


def main():
    glyphs = []
    frames = []
    for fr in FRAME_DIRS:
        frames += sorted(glob.glob(os.path.join(fr, "*.jpg")))
    for p in frames:
        img = Image.open(p).convert("RGB")
        for k in ROIS:
            bw = binarize(crop_roi(img, ROIS[k]))
            if bw is None:
                continue
            for g in segment(bw):
                glyphs.append(g)
    print(f"frames={len(frames)}  glyph instances={len(glyphs)}")

    # dedup (greedy; vectorized distance to current reps for speed)
    rep_vecs = np.zeros((0, SIZE * SIZE), np.float32)
    reps = []  # (count, img)
    for g in glyphs:
        v = g.ravel().astype(np.float32)
        if len(reps):
            d = ((rep_vecs - v) ** 2).sum(1)
            bi = int(d.argmin())
            if d[bi] < DEDUP_L2:
                reps[bi][0] += 1
                continue
        rep_vecs = np.vstack([rep_vecs, v])
        reps.append([1, g])
    reps.sort(key=lambda r: -r[0])
    reps = [(None, c, im) for c, im in reps]  # (unused, count, img)
    print(f"unique glyphs after dedup: {len(reps)}")

    np.savez_compressed(os.path.join(HERE, f"{VIDEO}_unique.npz"),
                        X=np.stack([im for _, _, im in reps])[:, None].astype(np.float32),
                        counts=np.array([c for _, c, _ in reps]))

    # big labeling montages (<=60 per image)
    TILE, COLS, PAD = 50, 12, 18
    try:
        f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consolab.ttf"), 12)
    except Exception:
        f = ImageFont.load_default()
    for part, (lo, hi) in enumerate([(0, 60), (60, 120), (120, 200)]):
        items = list(range(lo, min(hi, len(reps))))
        if not items:
            continue
        rows = (len(items) + COLS - 1) // COLS
        cw, ch = TILE + 6, TILE + PAD + 2
        canvas = Image.new("RGB", (COLS * cw, rows * ch), (55, 55, 55))
        dr = ImageDraw.Draw(canvas)
        for kk, i in enumerate(items):
            x = (kk % COLS) * cw + 3
            y = (kk // COLS) * ch
            dr.text((x, y), f"{i}:{reps[i][1]}", fill=(255, 220, 0), font=f)
            tile = Image.fromarray((reps[i][2] * 255).astype("uint8")).resize((TILE, TILE), Image.NEAREST)
            canvas.paste(tile.convert("RGB"), (x, y + PAD))
        out = os.path.join(HERE, "realcrops", f"_{VIDEO}_label_{part}.png")
        canvas.save(out)
        print("wrote", out)


if __name__ == "__main__":
    main()
