"""Assemble verified_digits.npz / verified_junk.npz from my hard_labels.json +
hard_manifest.json (Claude-verified confusion-zone glyphs). These are CORRECT
labels on the hard classes (6/9/4/7) that self-training pseudo-labels can't give."""
import os, json
import numpy as np

HERE = os.path.dirname(__file__)
manifest = json.load(open(os.path.join(HERE, "hard_manifest.json")))
labels = {int(k): v for k, v in json.load(open(os.path.join(HERE, "hard_labels.json"))).items()}

pools = {}
def glyph(pool, i):
    if pool not in pools:
        pools[pool] = np.load(os.path.join(HERE, f"{pool}_unique.npz"))["X"]
    return pools[pool][i, 0]

dX, dy, jX = [], [], []
for gi, (pool, idx) in enumerate(manifest):
    lab = labels.get(gi)
    if lab is None:
        continue
    arr = glyph(pool, idx)
    if lab == 10:
        jX.append(arr)
    else:
        dX.append(arr); dy.append(lab)

dX = np.stack(dX)[:, None].astype(np.float32); dy = np.array(dy, np.int64)
jX = np.stack(jX)[:, None].astype(np.float32)
np.savez_compressed(os.path.join(HERE, "verified_digits.npz"), X=dX, y=dy)
np.savez_compressed(os.path.join(HERE, "verified_junk.npz"), X=jX)
print(f"verified digits: {dX.shape}  dist={ {c: int((dy==c).sum()) for c in range(10)} }")
print(f"verified junk:   {jX.shape}")
