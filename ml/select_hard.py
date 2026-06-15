"""Active-learning selection: pull the confusion-zone glyphs from the train pools
(yt7-yt11) where the 6/9 boundary lives -- model predicts 4/6/7/9, or rejects a
digit-like crop as junk. Emits zoom montages (label by GLOBAL index) + a manifest
mapping global index -> (pool, npz_index). I then write hard_labels.json."""
import os, json
import numpy as np
import onnxruntime as ort
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(__file__)
POOLS = ["yt7", "yt8", "yt9", "yt10", "yt11"]
TARGET_PRED = {4, 6, 7, 9}           # classes where 6/9 get confused
INK_LO, INK_HI = 0.10, 0.45          # digit-like ink band (for junk-rejected ones)
CAP_PER_POOL = 90                    # keep total labelable (~5 sheets)

sess = ort.InferenceSession(os.path.join(HERE, "digits11.onnx"), providers=["CPUExecutionProvider"])
iname = sess.get_inputs()[0].name


def pred_conf(arr):
    logits = sess.run(None, {iname: arr[None, None].astype(np.float32)})[0][0]
    e = np.exp(logits - logits.max()); p = e / e.sum()
    return int(p.argmax()), float(p.max())


def main():
    manifest = []          # global_index -> [pool, npz_index]
    tiles = []             # arrays in the same order
    for pool in POOLS:
        d = np.load(os.path.join(HERE, f"{pool}_unique.npz"))["X"]
        picked = 0
        for i in range(len(d)):
            arr = d[i, 0]
            pred, conf = pred_conf(arr)
            ink = float((arr < 0.5).mean())
            digit_like_junk = (pred == 10 and INK_LO <= ink <= INK_HI and conf < 0.999)
            if pred in TARGET_PRED or digit_like_junk:
                manifest.append([pool, i]); tiles.append(arr); picked += 1
                if picked >= CAP_PER_POOL:
                    break
    json.dump(manifest, open(os.path.join(HERE, "hard_manifest.json"), "w"))
    print(f"selected {len(tiles)} confusion-zone glyphs from {POOLS}")

    # montages, 60/sheet, labeled by GLOBAL index
    PER, COLS, TILE, PAD = 60, 12, 52, 16
    try:
        f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consolab.ttf"), 12)
    except Exception:
        f = ImageFont.load_default()
    for s in range((len(tiles) + PER - 1) // PER):
        items = list(range(s * PER, min((s + 1) * PER, len(tiles))))
        rows = (len(items) + COLS - 1) // COLS
        cw, ch = TILE + 6, TILE + PAD + 2
        canvas = Image.new("RGB", (COLS * cw, rows * ch), (55, 55, 55))
        dr = ImageDraw.Draw(canvas)
        for kk, gi in enumerate(items):
            x = (kk % COLS) * cw + 3
            y = (kk // COLS) * ch
            dr.text((x, y), str(gi), fill=(255, 220, 0), font=f)
            tile = Image.fromarray((tiles[gi] * 255).astype("uint8")).resize((TILE, TILE), Image.NEAREST)
            canvas.paste(tile.convert("RGB"), (x, y + PAD))
        canvas.save(os.path.join(HERE, "realcrops", f"_hard_{s}.png"))
    print(f"-> {(len(tiles)+PER-1)//PER} sheets _hard_0..{(len(tiles)-1)//PER}.png")


if __name__ == "__main__":
    main()
