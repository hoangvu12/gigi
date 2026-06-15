"""Pseudo-label the unlabeled YouTube glyphs with the current model (self-training).
Keep only high-confidence predictions, EXCLUDING glyphs already hand-labeled (those
stay as a clean held-out test). Emit a verification montage grouped by predicted
class so the pseudo-labels can be eyeballed before retraining."""
import os
import numpy as np
import torch
from PIL import Image, ImageDraw, ImageFont
from train import Net
from yt_train import YT_LABELS, YT2_LABELS

HERE = os.path.dirname(__file__)
CONF = 0.97
INK_LO, INK_HI = 0.12, 0.45  # digit ink fraction; rejects thin slashes & solid blobs


def ink_frac(img):
    return float((img < 0.5).mean())


def main():
    net = Net()
    net.load_state_dict(torch.load(os.path.join(HERE, "digits.pt")))
    net.eval()

    pool = []  # (img, source, idx)
    for npz, manual in (("yt_unique.npz", YT_LABELS), ("yt2_unique.npz", YT2_LABELS)):
        d = np.load(os.path.join(HERE, npz))
        for i in range(len(d["X"])):
            if i in manual:
                continue  # reserved for clean test
            pool.append((d["X"][i, 0], npz, i))

    X = torch.tensor(np.stack([p[0] for p in pool])[:, None].astype(np.float32))
    with torch.no_grad():
        logits = net(X)
        prob = torch.softmax(logits, 1)
        conf, pred = prob.max(1)
    conf, pred = conf.numpy(), pred.numpy()

    keep = np.array([
        conf[i] >= CONF and INK_LO <= ink_frac(pool[i][0]) <= INK_HI
        for i in range(len(pool))
    ])
    px = np.stack([pool[i][0] for i in range(len(pool)) if keep[i]])
    py = pred[keep]
    np.savez_compressed(os.path.join(HERE, "pseudo.npz"),
                        X=px[:, None].astype(np.float32), y=py.astype(np.int64))
    dist = {c: int((py == c).sum()) for c in range(10)}
    print(f"pool unlabeled={len(pool)}  kept@conf>={CONF}: {keep.sum()}  dist={dist}")

    # verification montage: columns = predicted class, rows = examples
    PER = 14
    cell = 28 + 2
    cols = 10
    canvas = Image.new("RGB", (cols * cell + 30, PER * cell + 20), (55, 55, 55))
    dr = ImageDraw.Draw(canvas)
    try:
        f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consolab.ttf"), 14)
    except Exception:
        f = ImageFont.load_default()
    for c in range(10):
        dr.text((c * cell + 30 + 8, 2), str(c), fill=(255, 220, 0), font=f)
        idxs = np.where(py == c)[0][:PER]
        for r, gi in enumerate(idxs):
            tile = Image.fromarray((px[gi] * 255).astype("uint8"))
            canvas.paste(tile.convert("RGB"), (c * cell + 30, r * cell + 18))
    out = os.path.join(HERE, "realcrops", "_pseudo_verify.png")
    canvas.save(out)
    print("wrote", out, "(columns = predicted digit; scan for any wrong glyph in a column)")


if __name__ == "__main__":
    main()
