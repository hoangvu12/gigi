"""Train a tiny CNN digit classifier on the synthetic Bahnschrift dataset and
validate on REAL captured Valorant HUD digits. Export to ONNX for the Rust `ort`
backend. Input: (1,1,28,28) float32 0..1 black-ink-on-white. Output: logits[10]."""
import os
import numpy as np
import torch
import torch.nn as nn

HERE = os.path.dirname(__file__)
torch.manual_seed(0)

# Ground-truth labels for ml/realcrops/_real_indexed.png (None = plate-edge junk,
# excluded from the classifier test set — that's a segmentation concern).
REAL_LABELS = {
    0: 1, 1: None, 2: 2, 3: 1, 4: 0, 5: 0, 6: None, 7: 3, 8: 2, 9: 1,
    10: 0, 11: 0, 12: 0, 13: None, 14: 8, 15: 0, 16: None, 17: 2, 18: 3, 19: 3,
    20: 1, 21: 0, 22: 0, 23: None, 24: 2, 25: 4, 26: 8, 27: 7, 28: None, 29: None,
    30: 0, 31: 0, 32: 0, 33: 1, 34: 0, 35: None, 36: 0, 37: 2, 38: 1, 39: 0,
    40: 0, 41: None, 42: 0, 43: 1, 44: 3, 45: 0, 46: 0, 47: 0, 48: 0, 49: 0,
    50: 1, 51: 0, 52: 0, 53: None,
}


class Net(nn.Module):
    def __init__(self):
        super().__init__()
        self.c1 = nn.Conv2d(1, 16, 3, padding=1)
        self.c2 = nn.Conv2d(16, 32, 3, padding=1)
        self.fc1 = nn.Linear(32 * 7 * 7, 64)
        self.fc2 = nn.Linear(64, 10)
        self.pool = nn.MaxPool2d(2)
        self.relu = nn.ReLU()
        self.drop = nn.Dropout(0.25)

    def forward(self, x):
        x = self.pool(self.relu(self.c1(x)))   # 28->14
        x = self.pool(self.relu(self.c2(x)))   # 14->7
        x = x.flatten(1)
        x = self.drop(self.relu(self.fc1(x)))
        return self.fc2(x)


def main():
    d = np.load(os.path.join(HERE, "dataset.npz"))
    X, y = torch.tensor(d["X"]), torch.tensor(d["y"])
    n = len(X)
    perm = torch.randperm(n)
    X, y = X[perm], y[perm]
    nval = n // 10
    Xtr, ytr = X[nval:], y[nval:]
    Xva, yva = X[:nval], y[:nval]

    dev = "cuda" if torch.cuda.is_available() else "cpu"
    net = Net().to(dev)
    opt = torch.optim.Adam(net.parameters(), lr=1e-3)
    lossf = nn.CrossEntropyLoss()
    bs = 256
    for ep in range(12):
        net.train()
        idx = torch.randperm(len(Xtr))
        tot = 0.0
        for i in range(0, len(Xtr), bs):
            b = idx[i:i + bs]
            xb, yb = Xtr[b].to(dev), ytr[b].to(dev)
            opt.zero_grad()
            out = net(xb)
            loss = lossf(out, yb)
            loss.backward()
            opt.step()
            tot += loss.item() * len(b)
        # synthetic val acc
        net.eval()
        with torch.no_grad():
            pv = net(Xva.to(dev)).argmax(1).cpu()
            acc = (pv == yva).float().mean().item()
        print(f"epoch {ep+1:2d}  loss={tot/len(Xtr):.4f}  synth_val_acc={acc:.4f}")

    # ---- REAL validation ----
    real = np.load(os.path.join(HERE, "real_unlabeled.npz"))
    rX = torch.tensor(real["X"])
    net.eval()
    with torch.no_grad():
        rp = net(rX.to(dev)).argmax(1).cpu().numpy()
    correct = total = 0
    confusion = {}
    for i, pred in enumerate(rp):
        gt = REAL_LABELS.get(i)
        if gt is None:
            continue
        total += 1
        ok = (pred == gt)
        correct += ok
        if not ok:
            confusion[i] = (gt, int(pred))
    print(f"\nREAL digit accuracy: {correct}/{total} = {correct/total:.3f}")
    if confusion:
        print("misclassified (idx: gt->pred):", confusion)
    else:
        print("no misclassifications on real digits")

    # diagnostic montage: misclassified real crops labeled gt->pred
    try:
        from PIL import Image, ImageDraw, ImageFont
        cell = 28 + 16
        n = len(confusion)
        if n:
            cols = min(n, 9)
            rows = (n + cols - 1) // cols
            canv = Image.new("RGB", (cols * cell, rows * cell), (60, 60, 60))
            dd = ImageDraw.Draw(canv)
            try:
                ff = ImageFont.truetype(os.path.join(os.environ["WINDIR"], "Fonts", "consola.ttf"), 11)
            except Exception:
                ff = ImageFont.load_default()
            for k, (i, (gt, pr)) in enumerate(confusion.items()):
                tile = Image.fromarray((rX[i, 0].numpy() * 255).astype("uint8"))
                x = (k % cols) * cell
                y = (k // cols) * cell
                canv.paste(tile.convert("RGB"), (x + 2, y + 2))
                dd.text((x + 2, y + 30), f"{gt}>{pr}", fill=(255, 80, 80), font=ff)
            canv.save(os.path.join(HERE, "realcrops", "_misclassified.png"))
            print("wrote _misclassified.png")
    except Exception as e:
        print("viz skipped:", e)

    # per-class real coverage
    seen = {}
    for i in range(len(rp)):
        gt = REAL_LABELS.get(i)
        if gt is not None:
            seen[gt] = seen.get(gt, 0) + 1
    print("real test coverage per class:", dict(sorted(seen.items())))

    # ---- export ONNX ----
    net_cpu = net.to("cpu").eval()
    dummy = torch.zeros(1, 1, 28, 28)
    onnx_path = os.path.join(HERE, "digits.onnx")
    torch.onnx.export(
        net_cpu, dummy, onnx_path,
        input_names=["input"], output_names=["logits"],
        dynamic_axes={"input": {0: "batch"}, "logits": {0: "batch"}},
        opset_version=18, verbose=False, dynamo=False,
    )
    print("exported", onnx_path, f"({os.path.getsize(onnx_path)} bytes)")
    torch.save(net_cpu.state_dict(), os.path.join(HERE, "digits.pt"))


if __name__ == "__main__":
    main()
