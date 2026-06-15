"""Train the digit model on YouTube gameplay glyphs (full 0-9 coverage incl. 9) +
your clean captures + synthetic. Honest tests: (1) held-out USER-capture glyphs =
the deployment domain, (2) held-out YouTube glyphs = confirms 9/rare digits learned.
Answers: does YouTube data help and transfer to your screen?  Exports digits.onnx."""
import os, random
import numpy as np
import torch
import torch.nn as nn
from train import Net
from final_train import load_real, aug  # user-capture glyphs + augmentation

random.seed(11); np.random.seed(11); torch.manual_seed(11)
HERE = os.path.dirname(__file__)

# labels for ml/realcrops/_yt_label_0.png and _1.png (yt_unique.npz indices).
# Omitted = plate-edge slash / blob / double-digit / non-game junk.
YT_LABELS = {
    0: 0, 1: 0, 2: 1, 4: 1, 5: 0, 6: 8, 7: 7, 9: 8, 10: 2, 11: 9, 12: 7, 13: 5,
    14: 0, 15: 4, 16: 8, 18: 6, 20: 3, 21: 8, 22: 3, 23: 3, 24: 9, 25: 3, 26: 1,
    27: 6, 28: 0, 30: 9, 31: 6, 32: 3, 33: 5, 34: 0, 37: 4, 38: 1, 39: 0, 40: 8,
    41: 7, 42: 7, 43: 0, 44: 5, 45: 9, 46: 4, 47: 1, 49: 4, 50: 1, 51: 0, 52: 0,
    54: 3, 55: 3, 56: 3, 58: 0, 59: 1,
    60: 9, 61: 0, 62: 0, 63: 1, 64: 1, 65: 8, 66: 1, 68: 1, 69: 2, 70: 2, 71: 9,
    72: 0, 73: 7, 74: 3, 75: 8, 77: 2, 80: 0, 81: 0, 82: 1, 83: 9, 84: 9,
    87: 8, 88: 4, 89: 7, 93: 5, 96: 9, 107: 0, 108: 8, 112: 5, 113: 5,
}


# labels for ml/realcrops/_yt2_label_0.png (yt2_unique.npz indices)
YT2_LABELS = {
    1: 0, 2: 1, 3: 1, 4: 1, 6: 0, 8: 0, 9: 1, 10: 0, 11: 0, 12: 2, 14: 2, 15: 2,
    16: 0, 18: 7, 19: 7, 20: 0, 21: 5, 22: 0, 24: 7, 26: 1, 27: 2, 28: 2, 29: 8,
    31: 6, 32: 1, 33: 4, 34: 2, 35: 2, 36: 4, 39: 4, 42: 8, 44: 0, 45: 0, 46: 9,
    47: 5, 48: 0, 49: 3, 50: 0, 51: 5, 52: 6, 53: 1, 54: 5, 56: 9, 57: 8, 58: 2, 59: 0,
}


def load_yt():
    glyphs = []
    for npz, labels in (("yt_unique.npz", YT_LABELS), ("yt2_unique.npz", YT2_LABELS)):
        d = np.load(os.path.join(HERE, npz))
        glyphs += [(d["X"][i, 0], lab) for i, lab in labels.items()]
    return glyphs


def split(glyphs, frac=3):
    """stratified hold-out: ~1/frac per class where >=3 samples."""
    by = {}
    for a, c in glyphs:
        by.setdefault(c, []).append(a)
    tr, te = [], []
    for c, arrs in by.items():
        random.shuffle(arrs)
        if len(arrs) >= 3:
            n = max(1, len(arrs) // frac)
            te += [(a, c) for a in arrs[:n]]
            tr += [(a, c) for a in arrs[n:]]
        else:
            tr += [(a, c) for a in arrs]
    return tr, te, by


def augment(glyphs, k):
    X, y = [], []
    for arr, lab in glyphs:
        for a in aug(arr, k):
            X.append(a); y.append(lab)
    return np.stack(X)[:, None].astype(np.float32), np.array(y, np.int64)


def evaluate(net, dev, test, name):
    if not test:
        print(f"{name}: (no samples)")
        return
    Xt = torch.tensor(np.stack([a for a, _ in test])[:, None].astype(np.float32))
    yt = torch.tensor(np.array([c for _, c in test], np.int64))
    with torch.no_grad():
        pred = net(Xt.to(dev)).argmax(1).cpu()
    acc = (pred == yt).float().mean().item()
    per = {}
    for i in range(len(yt)):
        c = int(yt[i]); per.setdefault(c, [0, 0]); per[c][1] += 1; per[c][0] += int(pred[i] == yt[i])
    print(f"{name}: {(pred==yt).sum().item()}/{len(yt)} = {acc:.3f}  "
          f"per-class={ {c: f'{a}/{b}' for c,(a,b) in sorted(per.items())} }")


def main():
    user = load_real()
    yt = load_yt()
    yb = {}
    for _, c in yt:
        yb[c] = yb.get(c, 0) + 1
    print("YT labeled glyphs per class:", dict(sorted(yb.items())))

    user_tr, user_te, _ = split(user)
    yt_tr, yt_te, _ = split(yt)
    print(f"user: train={len(user_tr)} test={len(user_te)} | yt: train={len(yt_tr)} test={len(yt_te)}")

    d = np.load(os.path.join(HERE, "dataset.npz"))
    Xs, ys = d["X"], d["y"]
    uX, uy = augment(user_tr, 200)
    yX, yy = augment(yt_tr, 200)
    parts_X, parts_y = [Xs, uX, yX], [ys, uy, yy]
    if os.environ.get("GIGI_USE_PSEUDO"):
        ps = np.load(os.path.join(HERE, "pseudo.npz"))
        pX, py = augment(list(zip(ps["X"][:, 0], ps["y"])), 60)
        parts_X.append(pX); parts_y.append(py)
        print(f"+ pseudo-labels: {len(ps['y'])} glyphs -> {len(pX)} augmented")
    X = np.concatenate(parts_X); y = np.concatenate(parts_y)
    X = torch.tensor(X); y = torch.tensor(y)
    perm = torch.randperm(len(X)); X, y = X[perm], y[perm]
    print(f"total train tensors: {len(X)}")

    dev = "cuda" if torch.cuda.is_available() else "cpu"
    net = Net().to(dev)
    opt = torch.optim.Adam(net.parameters(), lr=1e-3)
    lossf = nn.CrossEntropyLoss()
    bs = 256
    for ep in range(12):
        net.train()
        idx = torch.randperm(len(X)); tot = 0.0
        for i in range(0, len(X), bs):
            b = idx[i:i + bs]
            xb, yb_ = X[b].to(dev), y[b].to(dev)
            opt.zero_grad(); loss = lossf(net(xb), yb_); loss.backward(); opt.step()
            tot += loss.item() * len(b)
        print(f"epoch {ep+1:2d} loss={tot/len(X):.4f}")

    net.eval()
    print()
    evaluate(net, dev, user_te, "USER-capture held-out (deployment domain)")
    evaluate(net, dev, yt_te, "YouTube held-out (rare-digit coverage)")

    net_cpu = net.to("cpu").eval()
    onnx_path = os.path.join(HERE, "digits.onnx")
    torch.onnx.export(net_cpu, torch.zeros(1, 1, 28, 28), onnx_path,
                      input_names=["input"], output_names=["logits"],
                      dynamic_axes={"input": {0: "batch"}, "logits": {0: "batch"}},
                      opset_version=18, verbose=False, dynamo=False)
    torch.save(net_cpu.state_dict(), os.path.join(HERE, "digits.pt"))
    print("\nexported", onnx_path, f"({os.path.getsize(onnx_path)} bytes)")


if __name__ == "__main__":
    main()
