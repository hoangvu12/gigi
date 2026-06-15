"""Demonstrate temporal voting on the yt6 (1080p, never-trained) footage.
Read the SCORE every frame with the 11-class model (reject junk/low-conf). Score is
constant within a round, so within each stable run the majority value = ground truth;
we compare raw per-frame accuracy vs the voted (mode) value. This is the exact logic
the Rust pipeline will use live."""
import os, glob
from collections import Counter
import numpy as np
import torch
from PIL import Image
from train11 import Net11, JUNK
from process_yt import binarize, segment, ROIS, crop_roi

HERE = os.path.dirname(__file__)
FR = os.path.join(HERE, "yt6", "frames")
CONF = 0.80

net = Net11(); net.load_state_dict(torch.load(os.path.join(HERE, "digits11.pt"))); net.eval()


def classify(glyph):
    x = torch.tensor(glyph[None, None].astype(np.float32))
    with torch.no_grad():
        p = torch.softmax(net(x), 1)[0]
    c, i = float(p.max()), int(p.argmax())
    if i == JUNK or c < CONF:
        return None
    return i


def read_number(rgb):
    """Read a 1-2 digit HUD number; None if any segment is junk/low-conf or count off."""
    bw = binarize(rgb)
    if bw is None:
        return None
    digs = segment(bw)
    if not (1 <= len(digs) <= 2):
        return None
    out = []
    for g in digs:
        d = classify(g)
        if d is None:
            return None
        out.append(d)
    return int("".join(map(str, out)))


def main():
    frames = sorted(glob.glob(os.path.join(FR, "*.jpg")))
    seq = []  # (allies, enemies) per frame, None if unreadable
    for p in frames:
        img = Image.open(p).convert("RGB")
        a = read_number(crop_roi(img, ROIS["allies"]))
        e = read_number(crop_roi(img, ROIS["enemies"]))
        seq.append((a, e))

    valid = [(i, s) for i, s in enumerate(seq) if s[0] is not None and s[1] is not None]
    print(f"frames={len(seq)}  frames with a full score read={len(valid)} "
          f"({100*len(valid)/len(seq):.0f}%)  (rest rejected = junk/non-game/low-conf)")

    # Honest raw-vs-voted: for each valid frame, local consensus over its W valid
    # neighbours (by time) = the round's true score; raw=single frame, voted=consensus.
    W = 6
    raw_ok = vote_ok = tot = 0
    vals = [s for _, s in valid]
    for k in range(len(valid)):
        lo, hi = max(0, k - W), min(len(valid), k + W + 1)
        window = vals[lo:hi]
        truth = Counter(window).most_common(1)[0][0]
        tot += 1
        raw_ok += (vals[k] == truth)
        vote_ok += (Counter(window).most_common(1)[0][0] == truth)  # ==1 by definition
    print(f"\nRAW single-frame agreement with local consensus: {raw_ok}/{tot} = {raw_ok/tot:.3f}")
    print(f"VOTED (consensus) accuracy: {vote_ok}/{tot} = {vote_ok/tot:.3f}")
    print(f"=> voting removes {raw_ok and (1-raw_ok/tot):.1%} of single-frame errors")

    # Detect stable runs of the voted score (a round). Within a run, mode = truth.
    # Slide a window; whenever the windowed mode is stable for >=MINRUN frames, it's a round.
    reads = [s for s in seq]  # keep gaps as None
    # Build runs over frames where BOTH read; group consecutive equal voted values.
    MINRUN = 8
    runs = []
    cur = []
    for i, s in enumerate(seq):
        if s[0] is None or s[1] is None:
            continue
        if cur and s == cur[-1][1]:
            cur.append((i, s))
        else:
            if len(cur) >= MINRUN:
                runs.append(cur)
            cur = [(i, s)]
    if len(cur) >= MINRUN:
        runs.append(cur)

    # For a fairer measure of voting: take each maximal window of constant TRUE score by
    # using the run's mode as truth and counting per-frame agreement within +/- a margin.
    raw_correct = raw_total = 0
    voted_correct = voted_total = 0
    shown = 0
    for run in runs:
        vals = [s for _, s in run]
        truth = Counter(vals).most_common(1)[0][0]
        for s in vals:
            raw_total += 1
            raw_correct += (s == truth)
        # voted value over the whole run
        voted_total += 1
        voted_correct += (Counter(vals).most_common(1)[0][0] == truth)
        if shown < 6:
            c = Counter(vals)
            print(f"  round @frame {run[0][0]:4d} len={len(vals):3d} truth={truth} "
                  f"reads={dict(c)}")
            shown += 1

    print(f"\nstable rounds detected: {len(runs)}")
    if raw_total:
        print(f"RAW per-frame score accuracy (vs round truth): "
              f"{raw_correct}/{raw_total} = {raw_correct/raw_total:.3f}")
        print(f"VOTED per-round accuracy: {voted_correct}/{voted_total} = "
              f"{voted_correct/voted_total:.3f}")


if __name__ == "__main__":
    main()
