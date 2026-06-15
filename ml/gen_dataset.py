"""Generate a synthetic digit dataset (0-9) in the SAME representation the gigi
Rust pipeline feeds the classifier: binarized, autocropped, normalized to 28x28,
black ink (0) on white (255). Font: Bahnschrift (DIN family, matches Valorant's
HUD font); stroke-weight + geometric + blur/noise augmentation covers real-world
variation. Output: dataset.npz with X (N,1,28,28) float32 0..1 and y int64."""
import os, random
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

random.seed(1234)
np.random.seed(1234)

HERE = os.path.dirname(__file__)
FONTS = os.path.join(os.environ["WINDIR"], "Fonts")
BAHN = os.path.join(FONTS, "bahnschrift.ttf")
PER_CLASS = 2500
SIZE = 28


def render_raw(ch, px):
    """White glyph on black, centered, tight-ish canvas."""
    f = ImageFont.truetype(BAHN, px)
    pad = px // 2
    canvas = Image.new("L", (px + pad, int(px * 1.7)), 0)
    d = ImageDraw.Draw(canvas)
    bb = d.textbbox((0, 0), ch, font=f)
    w, h = bb[2] - bb[0], bb[3] - bb[1]
    x = (canvas.size[0] - w) // 2 - bb[0]
    y = (canvas.size[1] - h) // 2 - bb[1]
    d.text((x, y), ch, font=f, fill=255)
    return canvas


def morph(img, k):
    """k>0 dilate (bolder), k<0 erode (thinner) on the white ink."""
    if k == 0:
        return img
    flt = ImageFilter.MaxFilter if k > 0 else ImageFilter.MinFilter
    sz = 2 * abs(k) + 1
    return img.filter(flt(min(sz, 5)))


def to_sample(ch):
    px = random.randint(48, 150)
    img = render_raw(ch, px)
    # stroke weight
    img = morph(img, random.choice([-1, 0, 0, 1, 1, 2]))
    # rotation + slight shear via affine
    ang = random.uniform(-7, 7)
    img = img.rotate(ang, resample=Image.BILINEAR, expand=True)
    # blur (anti-aliasing / scaling softness)
    if random.random() < 0.7:
        img = img.filter(ImageFilter.GaussianBlur(random.uniform(0.3, 1.6)))
    # binarize: white ink -> we want black-ink-on-white output
    thr = random.randint(90, 160)
    bw = img.point(lambda p: 0 if p >= thr else 255)  # ink=0(black), bg=255
    # autocrop to ink bbox
    inv = bw.point(lambda p: 255 if p == 0 else 0)
    bbox = inv.getbbox()
    if bbox:
        bw = bw.crop(bbox)
    # normalize into SIZE x SIZE, keep aspect, pad with white, slight jitter
    gw, gh = bw.size
    scale = (SIZE - 4) / max(gw, gh)
    nw, nh = max(1, int(gw * scale)), max(1, int(gh * scale))
    bw = bw.resize((nw, nh), Image.BILINEAR)
    canvas = Image.new("L", (SIZE, SIZE), 255)
    ox = (SIZE - nw) // 2 + random.randint(-2, 2)
    oy = (SIZE - nh) // 2 + random.randint(-2, 2)
    canvas.paste(bw, (ox, oy))
    arr = np.asarray(canvas, dtype=np.float32) / 255.0
    # salt & pepper noise
    if random.random() < 0.4:
        mask = np.random.random(arr.shape) < 0.02
        arr[mask] = np.random.random(mask.sum())
    return arr


def main():
    X, y = [], []
    for cls in range(10):
        for _ in range(PER_CLASS):
            X.append(to_sample(str(cls)))
            y.append(cls)
    X = np.stack(X)[:, None, :, :].astype(np.float32)
    y = np.array(y, dtype=np.int64)
    out = os.path.join(HERE, "dataset.npz")
    np.savez_compressed(out, X=X, y=y)
    print(f"wrote {out}: X={X.shape} y={y.shape}")
    # save a peek montage
    peek = Image.new("L", (10 * SIZE, 10 * SIZE), 128)
    for c in range(10):
        idxs = np.where(y == c)[0][:10]
        for r, i in enumerate(idxs):
            tile = Image.fromarray((X[i, 0] * 255).astype(np.uint8))
            peek.paste(tile, (c * SIZE, r * SIZE))
    peek.save(os.path.join(HERE, "realcrops", "_synthetic_peek.png"))
    print("peek montage written")


if __name__ == "__main__":
    main()
