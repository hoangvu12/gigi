"""Show exactly which yt6 (1080p held-out) crops the 11-class model gets wrong,
labeled gt->pred, so we can tell model error from bad-crop/ambiguous error."""
import os, json
import numpy as np
import torch
from PIL import Image, ImageDraw, ImageFont
from train11 import Net11, load_yt6_test, JUNK

HERE = os.path.dirname(__file__)
net = Net11(); net.load_state_dict(torch.load(os.path.join(HERE, "digits11.pt"))); net.eval()

test = load_yt6_test()
X = torch.tensor(np.stack([a for a, _ in test])[:, None].astype(np.float32))
y = np.array([c for _, c in test])
with torch.no_grad():
    prob = torch.softmax(net(X), 1)
    conf, pred = prob.max(1)
pred, conf = pred.numpy(), conf.numpy()

wrong = [(i, int(y[i]), int(pred[i]), float(conf[i])) for i in range(len(y)) if pred[i] != y[i]]
print(f"yt6 errors: {len(wrong)}/{len(y)}")
for i, gt, pr, c in wrong:
    tag = "JUNK" if pr == JUNK else str(pr)
    print(f"  gt={gt} -> pred={tag} (conf={c:.2f})")

if wrong:
    cell = 60 + 18
    canvas = Image.new("RGB", (len(wrong) * cell, cell + 6), (55, 55, 55))
    d = ImageDraw.Draw(canvas)
    try:
        f = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consolab.ttf"), 13)
    except Exception:
        f = ImageFont.load_default()
    for k, (i, gt, pr, c) in enumerate(wrong):
        tile = Image.fromarray((test[i][0] * 255).astype("uint8")).resize((60, 60), Image.NEAREST)
        canvas.paste(tile.convert("RGB"), (k * cell + 4, 18))
        tag = "J" if pr == JUNK else str(pr)
        d.text((k * cell + 4, 2), f"{gt}>{tag}", fill=(255, 100, 100), font=f)
    canvas.save(os.path.join(HERE, "realcrops", "_yt6_errors.png"))
    print("wrote _yt6_errors.png")
