"""Emit labeling montages covering ALL unique glyphs of a video (the process_yt
montage caps at 200). 60 tiles/sheet (12x5), each tagged with its npz index, so a
vision labeler (Claude) can read them and write ytN_labels.json {index: 0-9 or 10}.
Run: GIGI_YT_VIDEO=yt12 python label_montage.py"""
import os
import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(__file__)
VIDEO = os.environ.get("GIGI_YT_VIDEO", "yt12")
PER, COLS, TILE, PAD = 60, 12, 52, 16


def main():
    X = np.load(os.path.join(HERE, f"{VIDEO}_unique.npz"))["X"]
    n = len(X)
    try:
        f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consolab.ttf"), 12)
    except Exception:
        f = ImageFont.load_default()
    nsheets = (n + PER - 1) // PER
    for s in range(nsheets):
        lo, hi = s * PER, min((s + 1) * PER, n)
        items = list(range(lo, hi))
        rows = (len(items) + COLS - 1) // COLS
        cw, ch = TILE + 6, TILE + PAD + 2
        canvas = Image.new("RGB", (COLS * cw, rows * ch), (55, 55, 55))
        dr = ImageDraw.Draw(canvas)
        for kk, i in enumerate(items):
            x = (kk % COLS) * cw + 3
            y = (kk // COLS) * ch
            dr.text((x, y), str(i), fill=(255, 220, 0), font=f)
            tile = Image.fromarray((X[i, 0] * 255).astype("uint8")).resize((TILE, TILE), Image.NEAREST)
            canvas.paste(tile.convert("RGB"), (x, y + PAD))
        out = os.path.join(HERE, "realcrops", f"_lab_{VIDEO}_{s}.png")
        canvas.save(out)
    print(f"{VIDEO}: {n} glyphs -> {nsheets} sheets _lab_{VIDEO}_0..{nsheets-1}.png")


if __name__ == "__main__":
    main()
