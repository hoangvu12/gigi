"""Big zoomed montage of specific glyph indices for re-examination (QC of labels)."""
import os, sys
import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(__file__)
VIDEO = os.environ.get("GIGI_YT_VIDEO", "yt12")
IDX = [int(x) for x in sys.argv[1:]]
X = np.load(os.path.join(HERE, f"{VIDEO}_unique.npz"))["X"]
TILE, COLS, PAD = 110, 7, 22
rows = (len(IDX) + COLS - 1) // COLS
cw, ch = TILE + 8, TILE + PAD + 2
canvas = Image.new("RGB", (COLS * cw, rows * ch), (55, 55, 55))
dr = ImageDraw.Draw(canvas)
try:
    f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consolab.ttf"), 16)
except Exception:
    f = ImageFont.load_default()
for k, i in enumerate(IDX):
    x = (k % COLS) * cw + 4
    y = (k // COLS) * ch
    dr.text((x, y), str(i), fill=(255, 220, 0), font=f)
    tile = Image.fromarray((X[i, 0] * 255).astype("uint8")).resize((TILE, TILE), Image.NEAREST)
    canvas.paste(tile.convert("RGB"), (x, y + PAD))
out = os.path.join(HERE, "realcrops", f"_zoom_{VIDEO}.png")
canvas.save(out)
print("wrote", out)
