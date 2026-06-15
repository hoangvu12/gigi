"""Compare candidate system fonts against the REAL Valorant HUD digits.
We binarize both the same way the Rust pipeline does (bright -> black on white)
so we're comparing pure glyph shape, which is all the classifier ever sees."""
import os, struct, glob
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(__file__)
TEMP = os.environ.get("TEMP")
FONTS = os.path.join(os.environ["WINDIR"], "Fonts")

CANDIDATES = {
    "bahnschrift": os.path.join(FONTS, "bahnschrift.ttf"),
    "impact": os.path.join(FONTS, "impact.ttf"),
}


def load_bin(path):
    with open(path, "rb") as f:
        data = f.read()
    w, h = struct.unpack_from("<II", data, 0)
    img = Image.frombytes("RGBA", (w, h), data[8:8 + w * h * 4])
    b, g, r, a = img.split()
    return Image.merge("RGB", (r, g, b))


def binarize(img, thresh=200):
    """bright pixel -> black (ink), else white. Then autocrop to ink bbox,
    normalize to 64px tall. Mirrors content_bbox_robust + resize."""
    g = img.convert("L")
    bw = g.point(lambda p: 0 if p >= thresh else 255).convert("L")
    # bbox of black ink
    inv = bw.point(lambda p: 255 if p == 0 else 0)
    bbox = inv.getbbox()
    if bbox:
        bw = bw.crop(bbox)
    h = 64
    w = max(1, int(bw.size[0] * h / bw.size[1]))
    return bw.resize((w, h))


def render_digit(font_path, ch, px=120):
    f = ImageFont.truetype(font_path, px)
    canvas = Image.new("L", (px, int(px * 1.6)), 0)  # black bg
    d = ImageDraw.Draw(canvas)
    bb = d.textbbox((0, 0), ch, font=f)
    w, h = bb[2] - bb[0], bb[3] - bb[1]
    d.text((-bb[0] + (px - w) // 2, -bb[1] + 10), ch, font=f, fill=255)
    # invert to match "bright->black" binarize: white text on black -> black on white
    g = canvas
    bw = g.point(lambda p: 0 if p >= 128 else 255).convert("L")
    inv = bw.point(lambda p: 255 if p == 0 else 0)
    bbox = inv.getbbox()
    if bbox:
        bw = bw.crop(bbox)
    H = 64
    W = max(1, int(bw.size[0] * H / bw.size[1]))
    return bw.resize((W, H))


def main():
    # grab a few real ROIs that contain known digits
    real = []
    samples = [
        ("gigidbg2", "allies", "3"),
        ("gigidbg2", "enemies", "2"),
        ("gigidbg9", "allies", "1"),
        ("gigidbg2", "health", "100"),
        ("gigidbg3", "health", "87"),
    ]
    for d, kind, label in samples:
        p = os.path.join(TEMP, d, f"gigi_roi_{kind}.bin")
        if os.path.exists(p):
            real.append((f"REAL {label}", binarize(load_bin(p))))

    rows = []
    rows.append(("REAL", real))
    for fname, fpath in CANDIDATES.items():
        glyphs = [(f"{fname} {c}", render_digit(fpath, c)) for c in "0123456789"]
        rows.append((fname, glyphs))

    # build comparison canvas
    TH = 64
    pad = 6
    maxw = 0
    for _, gs in rows:
        for _, g in gs:
            maxw = max(maxw, g.size[0])
    cellw = maxw + pad
    ncols = max(len(gs) for _, gs in rows)
    W = ncols * cellw + pad
    H = len(rows) * (TH + pad) + pad
    canvas = Image.new("RGB", (W, H), (50, 50, 50))
    for r, (name, gs) in enumerate(rows):
        y = pad + r * (TH + pad)
        for c, (lab, g) in enumerate(gs):
            x = pad + c * cellw
            canvas.paste(g.convert("RGB"), (x, y))
    out = os.path.join(HERE, "realcrops", "_fontcompare.png")
    canvas.save(out)
    print("wrote", out, canvas.size)


if __name__ == "__main__":
    main()
