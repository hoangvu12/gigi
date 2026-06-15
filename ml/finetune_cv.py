"""Honest test of the research-prescribed path: synthetic pretrain + small real
fine-tune. 5-fold stratified CV over the real captured digits, comparing the
synthetic-only base model against the same base fine-tuned on the real train fold.
Reuses the saved base (digits.pt) so we don't retrain synthetic each fold."""
import os, random
import numpy as np
import torch
import torch.nn as nn
from train import Net, REAL_LABELS

random.seed(0); np.random.seed(0); torch.manual_seed(0)
HERE = os.path.dirname(__file__)

# junk crops confirmed by viewing _misclassified.png (plate-edge slash / double digit)
JUNK = {12, 15, 17}


def aug(x):
    """light real-domain augmentation: shift + blur-ish noise on a 28x28 tensor."""
    import torch.nn.functional as F
    # random translate up to 2px
    dx, dy = random.randint(-2, 2), random.randint(-2, 2)
    x = torch.roll(x, shifts=(dy, dx), dims=(-2, -1))
    if random.random() < 0.5:
        x = x + torch.randn_like(x) * 0.05
    return x.clamp(0, 1)


def main():
    real = np.load(os.path.join(HERE, "real_unlabeled.npz"))
    rX = torch.tensor(real["X"])
    idxs, labels = [], []
    for i in range(len(rX)):
        gt = REAL_LABELS.get(i)
        if gt is None or i in JUNK:
            continue
        idxs.append(i); labels.append(gt)
    idxs = np.array(idxs); labels = np.array(labels)
    X = rX[idxs]; y = torch.tensor(labels)
    print(f"clean real samples: {len(idxs)}  classes: {dict(sorted({c:int((labels==c).sum()) for c in set(labels)}.items()))}")

    # stratified 5-fold
    K = 5
    folds = [[] for _ in range(K)]
    by_cls = {}
    for j, c in enumerate(labels):
        by_cls.setdefault(c, []).append(j)
    for c, js in by_cls.items():
        random.shuffle(js)
        for n, j in enumerate(js):
            folds[n % K].append(j)

    base_state = torch.load(os.path.join(HERE, "digits.pt"))

    base_correct = ft_correct = total = 0
    for k in range(K):
        test = folds[k]
        train = [j for kk in range(K) if kk != k for j in folds[kk]]
        Xte, yte = X[test], y[test]
        Xtr, ytr = X[train], y[train]

        # base (synthetic-only) eval
        net = Net(); net.load_state_dict(base_state); net.eval()
        with torch.no_grad():
            bp = net(Xte).argmax(1)
        bc = (bp == yte).sum().item()

        # fine-tune on real train fold
        net = Net(); net.load_state_dict(base_state); net.train()
        opt = torch.optim.Adam(net.parameters(), lr=3e-4)
        lossf = nn.CrossEntropyLoss()
        for ep in range(60):
            perm = torch.randperm(len(Xtr))
            xb = torch.stack([aug(Xtr[p]) for p in perm])
            yb = ytr[perm]
            opt.zero_grad()
            loss = lossf(net(xb), yb)
            loss.backward(); opt.step()
        net.eval()
        with torch.no_grad():
            fp = net(Xte).argmax(1)
        fc = (fp == yte).sum().item()

        base_correct += bc; ft_correct += fc; total += len(test)
        print(f"fold {k+1}: base {bc}/{len(test)}  finetuned {fc}/{len(test)}")

    print(f"\nbase (synthetic-only)  real acc: {base_correct}/{total} = {base_correct/total:.3f}")
    print(f"synthetic + real f-t    real acc: {ft_correct}/{total} = {ft_correct/total:.3f}")


if __name__ == "__main__":
    main()
