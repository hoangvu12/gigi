"""Final digit model: synthetic (all 10, balanced) + REAL captured glyphs grounding
the true Valorant font. Hold out a stratified real test set (classes with enough
samples) for an honest accuracy read. Export digits.onnx for the Rust `ort` backend.

Real labels assigned by viewing ml/realcrops/_big_a.png + _big_b.png (session) and
_real_indexed.png (first session). None/omitted = plate-edge junk or ambiguous."""
import os, random
import numpy as np
import torch
import torch.nn as nn
from PIL import Image, ImageFilter
from train import Net, REAL_LABELS  # first-session crops + labels (has 7,8)

random.seed(7); np.random.seed(7); torch.manual_seed(7)
HERE = os.path.dirname(__file__)

# labels for ml/realcrops/_big_{a,b}.png (session_unique.npz indices)
SESSION_LABELS = {
    0: 0, 1: 0, 2: 4, 3: 1, 5: 0, 6: 1, 8: 4, 10: 3, 12: 2, 13: 2, 14: 8,
    16: 6, 17: 8, 18: 4, 19: 3, 21: 5, 22: 3, 23: 4, 24: 0, 29: 4, 36: 0,
    37: 1, 42: 3, 47: 3, 51: 4, 52: 4, 54: 0, 55: 0, 56: 1, 59: 0, 60: 0,
    63: 1, 64: 1, 65: 2, 66: 3, 67: 4, 68: 4, 71: 4, 72: 4, 73: 4, 75: 4,
}


def aug(arr, k):
    """Return k augmented copies of a 28x28 float arr (0..1, black ink on white)."""
    out = []
    for _ in range(k):
        im = Image.fromarray((arr * 255).astype("uint8"))
        ang = random.uniform(-8, 8)
        im = im.rotate(ang, resample=Image.BILINEAR, fillcolor=255)
        if random.random() < 0.5:
            im = im.filter(ImageFilter.MaxFilter(3) if random.random() < 0.5 else ImageFilter.MinFilter(3))
        if random.random() < 0.6:
            im = im.filter(ImageFilter.GaussianBlur(random.uniform(0.2, 1.2)))
        a = np.asarray(im, np.float32) / 255.0
        dx, dy = random.randint(-2, 2), random.randint(-2, 2)
        a = np.roll(a, (dy, dx), (0, 1))
        if random.random() < 0.4:
            a = np.clip(a + np.random.randn(*a.shape) * 0.05, 0, 1)
        out.append(a)
    return out


def load_real():
    """Combine labeled real glyphs from both capture sessions."""
    glyphs = []  # (arr, label)
    s = np.load(os.path.join(HERE, "session_unique.npz"))
    for i, lab in SESSION_LABELS.items():
        glyphs.append((s["X"][i, 0], lab))
    r = np.load(os.path.join(HERE, "real_unlabeled.npz"))
    for i in range(len(r["X"])):
        lab = REAL_LABELS.get(i)
        if lab is not None and i not in (12, 15, 17):  # known junk
            glyphs.append((r["X"][i, 0], lab))
    return glyphs


def main():
    real = load_real()
    by_cls = {}
    for arr, lab in real:
        by_cls.setdefault(lab, []).append(arr)
    print("real unique glyphs per class:", {c: len(v) for c, v in sorted(by_cls.items())})

    # stratified split: hold out ~1/3 for test where class has >=4 samples
    train_real, test_real = [], []
    for c, arrs in by_cls.items():
        random.shuffle(arrs)
        if len(arrs) >= 4:
            n_te = max(1, len(arrs) // 3)
            test_real += [(a, c) for a in arrs[:n_te]]
            train_real += [(a, c) for a in arrs[n_te:]]
        else:
            train_real += [(a, c) for a in arrs]  # too few to test
    print(f"real train glyphs={len(train_real)} test glyphs={len(test_real)}")

    # synthetic
    d = np.load(os.path.join(HERE, "dataset.npz"))
    Xs, ys = d["X"], d["y"]

    # augment real train heavily to give it weight against 25k synthetic
    AUG_PER = 200
    rx, ry = [], []
    for arr, lab in train_real:
        for a in aug(arr, AUG_PER):
            rx.append(a); ry.append(lab)
    rx = np.stack(rx)[:, None].astype(np.float32)
    ry = np.array(ry, np.int64)
    print(f"augmented real train: {rx.shape}")

    X = np.concatenate([Xs, rx])
    y = np.concatenate([ys, ry])
    X = torch.tensor(X); y = torch.tensor(y)
    perm = torch.randperm(len(X)); X, y = X[perm], y[perm]

    dev = "cuda" if torch.cuda.is_available() else "cpu"
    net = Net().to(dev)
    opt = torch.optim.Adam(net.parameters(), lr=1e-3)
    lossf = nn.CrossEntropyLoss()
    bs = 256
    for ep in range(12):
        net.train()
        idx = torch.randperm(len(X))
        tot = 0.0
        for i in range(0, len(X), bs):
            b = idx[i:i + bs]
            xb, yb = X[b].to(dev), y[b].to(dev)
            opt.zero_grad()
            loss = lossf(net(xb), yb)
            loss.backward(); opt.step()
            tot += loss.item() * len(b)
        print(f"epoch {ep+1:2d} loss={tot/len(X):.4f}")

    # ---- evaluate on held-out REAL ----
    net.eval()
    if test_real:
        Xte = torch.tensor(np.stack([a for a, _ in test_real])[:, None].astype(np.float32))
        yte = torch.tensor(np.array([c for _, c in test_real], np.int64))
        with torch.no_grad():
            pred = net(Xte.to(dev)).argmax(1).cpu()
        acc = (pred == yte).float().mean().item()
        print(f"\nHELD-OUT REAL accuracy: {(pred==yte).sum().item()}/{len(yte)} = {acc:.3f}")
        wrong = [(int(yte[i]), int(pred[i])) for i in range(len(yte)) if pred[i] != yte[i]]
        print("misclassified (gt->pred):", wrong if wrong else "none")
        per = {}
        for i in range(len(yte)):
            c = int(yte[i]); per.setdefault(c, [0, 0])
            per[c][1] += 1; per[c][0] += int(pred[i] == yte[i])
        print("per-class real test (correct/total):", {c: f"{a}/{b}" for c, (a, b) in sorted(per.items())})

    # ---- export ONNX ----
    net_cpu = net.to("cpu").eval()
    onnx_path = os.path.join(HERE, "digits.onnx")
    torch.onnx.export(net_cpu, torch.zeros(1, 1, 28, 28), onnx_path,
                      input_names=["input"], output_names=["logits"],
                      dynamic_axes={"input": {0: "batch"}, "logits": {0: "batch"}},
                      opset_version=18, verbose=False, dynamo=False)
    torch.save(net_cpu.state_dict(), os.path.join(HERE, "digits.pt"))
    print("exported", onnx_path, f"({os.path.getsize(onnx_path)} bytes)")


if __name__ == "__main__":
    main()
