"""Verify the gigi ROI fractions land on the YouTube frames' HUD. Crop the three
ROIs from sample frames and lay them out (with a frame thumbnail) to eyeball."""
import os, glob
from PIL import Image

HERE = os.path.dirname(__file__)
VIDEO = os.environ.get("GIGI_YT_VIDEO", "yt")
FR = os.path.join(HERE, VIDEO, "frames")

ROIS = {  # (left, top, right, bottom) fractions — from RoiTable::default()
    "allies": (0.4141, 0.0306, 0.4492, 0.0694),
    "enemies": (0.5508, 0.0306, 0.5859, 0.0694),
    "health": (0.3055, 0.9250, 0.3469, 0.9792),
}


def crop(img, f):
    w, h = img.size
    return img.crop((int(f[0] * w), int(f[1] * h), int(f[2] * w), int(f[3] * h)))


def main():
    frames = sorted(glob.glob(os.path.join(FR, "*.jpg")))
    picks = [frames[i] for i in (90, 150, 210, 270, 330, 390) if i < len(frames)]
    TH = 70
    rows = []
    for p in picks:
        img = Image.open(p).convert("RGB")
        thumb = img.resize((int(TH * 16 / 9), TH))
        crops = [crop(img, ROIS[k]) for k in ("allies", "enemies", "health")]
        crops = [c.resize((int(c.size[0] * TH / c.size[1]), TH)) for c in crops]
        rows.append([thumb] + crops)
    pad = 6
    colw = [max(r[c].size[0] for r in rows) + pad for c in range(4)]
    W = sum(colw) + pad
    H = len(rows) * (TH + pad) + pad
    canvas = Image.new("RGB", (W, H), (50, 50, 50))
    for ri, r in enumerate(rows):
        x = pad
        y = pad + ri * (TH + pad)
        for ci, im in enumerate(r):
            canvas.paste(im, (x, y))
            x += colw[ci]
    out = os.path.join(HERE, "realcrops", f"_{VIDEO}_roi_check.png")
    canvas.save(out)
    print("wrote", out, "(cols: frame | allies | enemies | health)")


if __name__ == "__main__":
    main()
