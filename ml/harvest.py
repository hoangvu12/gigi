"""Harvest training data from all TRAIN video pools (yt..yt5; yt6 is held-out test):
- confident digit pseudo-labels (model conf>=CONF AND digit-like ink fraction)
- real 'junk' crops (extreme ink fraction = slashes/blobs) for the reject class
Manually-labeled yt/yt2 indices are excluded from pseudo (used directly elsewhere).
Outputs pseudo_digits.npz (X,y) and junk_real.npz (X); plus a verify montage."""
import os
import numpy as np
import torch
from PIL import Image
from yt_train import YT_LABELS, YT2_LABELS

HERE = os.path.dirname(__file__)
CONF = 0.97
INK_LO, INK_HI = 0.13, 0.42          # digit ink band
JUNK_LO, JUNK_HI = 0.02, 0.50        # outside [INK_LO,INK_HI] but within this = junk
TRAIN_POOLS = ["yt", "yt2", "yt3", "yt4", "yt5",
               "yt7", "yt8", "yt9", "yt10", "yt11"]  # yt6, yt12 = held-out tests
MANUAL = {"yt": set(YT_LABELS), "yt2": set(YT2_LABELS)}
# Stage 2: use the junk-aware 11-class model so slashes/blobs are predicted as
# junk (class 10) and excluded from digit pseudo-labels rather than polluting '4'.
USE11 = bool(os.environ.get("GIGI_HARVEST11"))


def ink(img):
    return float((img < 0.5).mean())


def main():
    if USE11:
        from train11 import Net11, JUNK
        net = Net11(); net.load_state_dict(torch.load(os.path.join(HERE, "digits11.pt"))); net.eval()
    else:
        from train import Net
        JUNK = None
        net = Net(); net.load_state_dict(torch.load(os.path.join(HERE, "digits.pt"))); net.eval()

    digit_X, digit_y, junk_X = [], [], []
    for pool in TRAIN_POOLS:
        p = os.path.join(HERE, f"{pool}_unique.npz")
        if not os.path.exists(p):
            print("skip missing", p); continue
        d = np.load(p)["X"]
        manual = MANUAL.get(pool, set())
        imgs = [d[i, 0] for i in range(len(d)) if i not in manual]
        if not imgs:
            continue
        X = torch.tensor(np.stack(imgs)[:, None].astype(np.float32))
        with torch.no_grad():
            prob = torch.softmax(net(X), 1)
            conf, pred = prob.max(1)
        conf, pred = conf.numpy(), pred.numpy()
        nd = nj = 0
        for k, im in enumerate(imgs):
            f = ink(im)
            pj = USE11 and int(pred[k]) == JUNK   # model says junk
            if pj:
                junk_X.append(im); nj += 1
            elif INK_LO <= f <= INK_HI and conf[k] >= CONF and int(pred[k]) < 10:
                digit_X.append(im); digit_y.append(int(pred[k])); nd += 1
            elif (not USE11) and JUNK_LO <= f <= JUNK_HI and not (INK_LO <= f <= INK_HI):
                junk_X.append(im); nj += 1
        print(f"{pool}: +{nd} digit pseudo, +{nj} junk  (of {len(imgs)} unlabeled)")

    dX = np.stack(digit_X)[:, None].astype(np.float32)
    dy = np.array(digit_y, np.int64)
    jX = np.stack(junk_X)[:, None].astype(np.float32)
    np.savez_compressed(os.path.join(HERE, "pseudo_digits.npz"), X=dX, y=dy)
    np.savez_compressed(os.path.join(HERE, "junk_real.npz"), X=jX)
    print(f"\npseudo digits: {dX.shape} dist={ {c:int((dy==c).sum()) for c in range(10)} }")
    print(f"real junk: {jX.shape}")

    # verify montage: pseudo digits by class
    PER, cell, cols = 14, 30, 10
    canvas = Image.new("RGB", (cols * cell + 30, PER * cell + 20), (55, 55, 55))
    from PIL import ImageDraw, ImageFont
    dr = ImageDraw.Draw(canvas)
    try:
        f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consolab.ttf"), 14)
    except Exception:
        f = ImageFont.load_default()
    for c in range(10):
        dr.text((c * cell + 38, 2), str(c), fill=(255, 220, 0), font=f)
        idxs = np.where(dy == c)[0][:PER]
        for r, gi in enumerate(idxs):
            canvas.paste(Image.fromarray((dX[gi, 0] * 255).astype("uint8")).convert("RGB"),
                         (c * cell + 30, r * cell + 18))
    canvas.save(os.path.join(HERE, "realcrops", "_harvest_verify.png"))
    print("wrote _harvest_verify.png")


if __name__ == "__main__":
    main()
