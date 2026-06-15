"""11-class digit model: 0-9 + 'junk' (class 10) so non-digit crops are rejected
instead of producing false digits. Sources: synthetic digits, your captures,
YouTube manual labels, optional pseudo-labels (stage 2), synthetic+real junk.
Honest tests: held-out your-captures, held-out junk, and (if labeled) yt6 @1080p.
GIGI_USE_PSEUDO=1 includes pseudo_digits.npz. Exports digits11.onnx."""
import os, random, json
import numpy as np
import torch
import torch.nn as nn
from final_train import load_real, aug
from yt_train import YT_LABELS, YT2_LABELS

random.seed(5); np.random.seed(5); torch.manual_seed(5)
HERE = os.path.dirname(__file__)
JUNK = 10


class Net11(nn.Module):
    def __init__(self, ncls=11):
        super().__init__()
        self.c1 = nn.Conv2d(1, 16, 3, padding=1)
        self.c2 = nn.Conv2d(16, 32, 3, padding=1)
        self.fc1 = nn.Linear(32 * 7 * 7, 64)
        self.fc2 = nn.Linear(64, ncls)
        self.pool = nn.MaxPool2d(2); self.relu = nn.ReLU(); self.drop = nn.Dropout(0.25)

    def forward(self, x):
        x = self.pool(self.relu(self.c1(x)))
        x = self.pool(self.relu(self.c2(x)))
        x = x.flatten(1)
        x = self.drop(self.relu(self.fc1(x)))
        return self.fc2(x)


def yt_manual():
    g = []
    for npz, labels in (("yt_unique.npz", YT_LABELS), ("yt2_unique.npz", YT2_LABELS)):
        d = np.load(os.path.join(HERE, npz))
        g += [(d["X"][i, 0], lab) for i, lab in labels.items()]
    return g


def split(glyphs, frac=4):
    by = {}
    for a, c in glyphs:
        by.setdefault(c, []).append(a)
    tr, te = [], []
    for c, arrs in by.items():
        random.shuffle(arrs)
        n = max(1, len(arrs) // frac) if len(arrs) >= 4 else 0
        te += [(a, c) for a in arrs[:n]]; tr += [(a, c) for a in arrs[n:]]
    return tr, te


def augset(glyphs, k):
    X, y = [], []
    for arr, lab in glyphs:
        for a in aug(arr, k):
            X.append(a); y.append(lab)
    return np.stack(X)[:, None].astype(np.float32), np.array(y, np.int64)


def augset_balanced(glyphs, target):
    """Augment to ~`target` samples PER CLASS, so rare classes (aug more) and
    common classes (aug less) end up balanced. Counters the self-training trap
    where confused classes (1,2) get few pseudo-labels and easy ones (0) flood."""
    by = {}
    for arr, lab in glyphs:
        by.setdefault(int(lab), []).append(arr)
    X, y = [], []
    for lab, arrs in by.items():
        k = max(1, round(target / len(arrs)))
        for arr in arrs:
            for a in aug(arr, k):
                X.append(a); y.append(lab)
    return np.stack(X)[:, None].astype(np.float32), np.array(y, np.int64)


def load_yt6_test():
    """yt6 held-out test: labels in yt6_labels.json {index: digit}."""
    lp = os.path.join(HERE, "yt6_labels.json")
    if not os.path.exists(lp):
        return []
    labels = {int(k): v for k, v in json.load(open(lp)).items()}
    d = np.load(os.path.join(HERE, "yt6_unique.npz"))["X"]
    return [(d[i, 0], lab) for i, lab in labels.items() if lab is not None]


def evaluate(net, dev, test, name, junk_cls=JUNK):
    if not test:
        print(f"{name}: (no samples)"); return
    Xt = torch.tensor(np.stack([a for a, _ in test])[:, None].astype(np.float32))
    yt = torch.tensor(np.array([c for _, c in test], np.int64))
    with torch.no_grad():
        pred = net(Xt.to(dev)).argmax(1).cpu()
    acc = (pred == yt).float().mean().item()
    # for digit tests, also report how many got sucked into junk
    to_junk = int((pred == junk_cls).sum()) if (yt != junk_cls).all() else None
    per = {}
    for i in range(len(yt)):
        c = int(yt[i]); per.setdefault(c, [0, 0]); per[c][1] += 1; per[c][0] += int(pred[i] == yt[i])
    extra = f" (digits->junk: {to_junk})" if to_junk is not None else ""
    print(f"{name}: {(pred==yt).sum().item()}/{len(yt)} = {acc:.3f}{extra}")
    print("   per-class:", {c: f"{a}/{b}" for c, (a, b) in sorted(per.items())})


def main():
    use_pseudo = bool(os.environ.get("GIGI_USE_PSEUDO"))
    # ---- digit sources ----
    user_tr, user_te = split(load_real())
    ytm_tr, ytm_te = split(yt_manual())
    d = np.load(os.path.join(HERE, "dataset.npz"))
    parts_X = [d["X"]]; parts_y = [d["y"]]
    for g, k in ((user_tr, 200), (ytm_tr, 200)):
        gX, gy = augset(g, k); parts_X.append(gX); parts_y.append(gy)
    if use_pseudo and os.path.exists(os.path.join(HERE, "pseudo_digits.npz")):
        ps = np.load(os.path.join(HERE, "pseudo_digits.npz"))
        # Balanced + bounded: ~2500/class instead of 40x raw (which floods class 0
        # and lets imbalanced, partly-noisy pseudo drown the clean synthetic set).
        pX, py = augset_balanced(list(zip(ps["X"][:, 0], ps["y"])), 2500)
        parts_X.append(pX); parts_y.append(py)
        print(f"+ pseudo digits: {len(ps['y'])} raw -> {len(pX)} aug, "
              f"dist={ {c: int((py==c).sum()) for c in range(10)} }")
    # Claude-VERIFIED hard-class labels (6/9/4/7) — correct labels on exactly the
    # classes self-training pseudo can't fix; aug heavily so they own those classes.
    if os.path.exists(os.path.join(HERE, "verified_digits.npz")):
        v = np.load(os.path.join(HERE, "verified_digits.npz"))
        vX, vy = augset_balanced(list(zip(v["X"][:, 0], v["y"])), 3000)
        parts_X.append(vX); parts_y.append(vy)
        print(f"+ verified digits: {len(v['y'])} raw -> {len(vX)} aug, "
              f"dist={ {c: int((vy==c).sum()) for c in range(10)} }")
    # ---- junk class ----
    js = np.load(os.path.join(HERE, "junk_synth.npz"))["X"][:, 0]
    jr = np.load(os.path.join(HERE, "junk_real.npz"))["X"][:, 0]
    vj = np.load(os.path.join(HERE, "verified_junk.npz"))["X"][:, 0] \
        if os.path.exists(os.path.join(HERE, "verified_junk.npz")) else np.zeros((0, 28, 28), np.float32)
    junk_all = [(a, JUNK) for a in js] + [(a, JUNK) for a in jr] + [(a, JUNK) for a in vj]
    junk_tr, junk_te = split(junk_all)
    jX, jy = augset(junk_tr, 8)
    parts_X.append(jX); parts_y.append(jy)
    print(f"junk: synth={len(js)} real={len(jr)} -> train {len(jX)}, test {len(junk_te)}")

    X = torch.tensor(np.concatenate(parts_X)); y = torch.tensor(np.concatenate(parts_y))
    perm = torch.randperm(len(X)); X, y = X[perm], y[perm]
    print(f"total train tensors: {len(X)}")

    dev = "cuda" if torch.cuda.is_available() else "cpu"
    net = Net11().to(dev)
    opt = torch.optim.Adam(net.parameters(), lr=1e-3); lossf = nn.CrossEntropyLoss()
    bs = 256
    for ep in range(12):
        net.train(); idx = torch.randperm(len(X)); tot = 0.0
        for i in range(0, len(X), bs):
            b = idx[i:i + bs]; xb, yb = X[b].to(dev), y[b].to(dev)
            opt.zero_grad(); loss = lossf(net(xb), yb); loss.backward(); opt.step()
            tot += loss.item() * len(b)
        print(f"epoch {ep+1:2d} loss={tot/len(X):.4f}")

    net.eval(); print()
    evaluate(net, dev, user_te, "YOUR captures held-out")
    evaluate(net, dev, ytm_te, "YouTube manual held-out")
    evaluate(net, dev, load_yt6_test(), "yt6 @1080p held-out (NEVER trained)")
    evaluate(net, dev, junk_te, "JUNK held-out (recall)")

    net_cpu = net.to("cpu").eval()
    onnx_path = os.path.join(HERE, "digits11.onnx")
    torch.onnx.export(net_cpu, torch.zeros(1, 1, 28, 28), onnx_path,
                      input_names=["input"], output_names=["logits"],
                      dynamic_axes={"input": {0: "batch"}, "logits": {0: "batch"}},
                      opset_version=18, verbose=False, dynamo=False)
    torch.save(net_cpu.state_dict(), os.path.join(HERE, "digits11.pt"))
    print("\nexported", onnx_path, f"({os.path.getsize(onnx_path)} bytes)")


if __name__ == "__main__":
    main()
