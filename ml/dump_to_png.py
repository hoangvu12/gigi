"""Convert gigi raw BGRA dumps (u32 LE w, u32 LE h, BGRA bytes) to PNG, and
build a montage so we can eyeball the real HUD digits we captured."""
import os, glob, struct
from PIL import Image

TEMP = os.environ.get("TEMP", os.path.expanduser("~/AppData/Local/Temp"))
OUT = os.path.join(os.path.dirname(__file__), "realcrops")
os.makedirs(OUT, exist_ok=True)


def load_bin(path):
    with open(path, "rb") as f:
        data = f.read()
    w, h = struct.unpack_from("<II", data, 0)
    px = data[8:]
    if len(px) < w * h * 4:
        return None
    img = Image.frombytes("RGBA", (w, h), bytes(px))
    b, g, r, a = img.split()
    return Image.merge("RGBA", (r, g, b, a)).convert("RGB")


def main():
    rois = []
    for d in sorted(glob.glob(os.path.join(TEMP, "gigidbg*"))):
        for kind in ("allies", "enemies", "health"):
            p = os.path.join(d, f"gigi_roi_{kind}.bin")
            if os.path.exists(p):
                img = load_bin(p)
                if img:
                    name = f"{os.path.basename(d)}_{kind}"
                    img.save(os.path.join(OUT, name + ".png"))
                    rois.append((name, img))
    # also the score test/input bins
    for extra in ("gigi_scoretest.bin", "gigi_score_input.bin"):
        p = os.path.join(TEMP, extra)
        if os.path.exists(p):
            img = load_bin(p)
            if img:
                img.save(os.path.join(OUT, extra.replace(".bin", "") + ".png"))
                rois.append((extra.replace(".bin", ""), img))

    print(f"wrote {len(rois)} PNGs to {OUT}")
    for name, img in rois:
        print(f"  {name:28s} {img.size[0]}x{img.size[1]}")

    # montage: scale each to 64px tall, stack in a grid
    if not rois:
        return
    TH = 64
    scaled = []
    for name, img in rois:
        s = TH / img.size[1]
        scaled.append(img.resize((max(1, int(img.size[0] * s)), TH)))
    cols = 6
    rows = (len(scaled) + cols - 1) // cols
    cw = max(i.size[0] for i in scaled) + 8
    canvas = Image.new("RGB", (cols * cw, rows * (TH + 8)), (40, 40, 40))
    for i, im in enumerate(scaled):
        x = (i % cols) * cw + 4
        y = (i // cols) * (TH + 8) + 4
        canvas.paste(im, (x, y))
    mp = os.path.join(OUT, "_montage.png")
    canvas.save(mp)
    print("montage:", mp)


if __name__ == "__main__":
    main()
