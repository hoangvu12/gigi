"""Render the deduped unique glyphs (session_unique.npz) at large size for
confident manual labeling. Split into two images of <=40 tiles each."""
import os
import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(__file__)
d = np.load(os.path.join(HERE, "session_unique.npz"))
X, counts = d["X"], d["counts"]
TILE = 52
COLS = 10
PADTOP = 18


def render(lo, hi, name):
    items = list(range(lo, min(hi, len(X))))
    rows = (len(items) + COLS - 1) // COLS
    cellw, cellh = TILE + 6, TILE + PADTOP + 4
    canvas = Image.new("RGB", (COLS * cellw, rows * cellh), (55, 55, 55))
    dr = ImageDraw.Draw(canvas)
    try:
        f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consolab.ttf"), 13)
    except Exception:
        f = ImageFont.load_default()
    for k, i in enumerate(items):
        x = (k % COLS) * cellw + 3
        y = (k // COLS) * cellh
        dr.text((x, y), f"{i}", fill=(255, 220, 0), font=f)
        tile = Image.fromarray((X[i, 0] * 255).astype("uint8")).resize((TILE, TILE), Image.NEAREST)
        canvas.paste(tile.convert("RGB"), (x, y + PADTOP))
    out = os.path.join(HERE, "realcrops", name)
    canvas.save(out)
    print("wrote", out)


render(0, 40, "_big_a.png")
render(40, 80, "_big_b.png")
