"""Per-class confusion matrix for digits11.onnx on the labeled REAL glyph pools.
Tells us exactly which digit classes are weak / what they get confused with, so
accuracy work targets real failure modes instead of guesses. yt6 is fully held
out (never trained); the rest overlaps training, so read yt6 as the honest signal
and the combined matrix as the systematic-confusion signal."""
import os, json
import numpy as np
import onnxruntime as ort
from final_train import load_real
from yt_train import YT_LABELS, YT2_LABELS

HERE = os.path.dirname(__file__)
JUNK = 10
MODEL = os.environ.get("GIGI_MODEL", "digits11.onnx")
print(f"model: {MODEL}")
sess = ort.InferenceSession(os.path.join(HERE, MODEL),
                            providers=["CPUExecutionProvider"])
iname = sess.get_inputs()[0].name


def predict(arr):
    logits = sess.run(None, {iname: arr[None, None].astype(np.float32)})[0][0]
    return int(logits.argmax())


def yt_manual():
    g = []
    for npz, labels in (("yt_unique.npz", YT_LABELS), ("yt2_unique.npz", YT2_LABELS)):
        d = np.load(os.path.join(HERE, npz))
        g += [(d["X"][i, 0], lab) for i, lab in labels.items()]
    return g


def yt6():
    lp = os.path.join(HERE, "yt6_labels.json")
    labels = {int(k): v for k, v in json.load(open(lp)).items()}
    d = np.load(os.path.join(HERE, "yt6_unique.npz"))["X"]
    return [(d[i, 0], lab) for i, lab in labels.items() if lab is not None]


def report(name, glyphs):
    glyphs = [(a, c) for a, c in glyphs if c != JUNK]   # digits only
    if not glyphs:
        print(f"\n{name}: no samples"); return
    cm = np.zeros((10, 11), np.int64)   # rows=true 0-9, cols=pred 0-10(junk)
    for arr, c in glyphs:
        cm[c, predict(arr)] += 1
    total = cm.sum(); correct = sum(cm[i, i] for i in range(10))
    print(f"\n=== {name}: {correct}/{total} = {correct/total:.3f} ===")
    print("true\\pred " + " ".join(f"{j:>4}" for j in range(10)) + "  jnk   acc   n")
    for i in range(10):
        n = cm[i].sum()
        if n == 0:
            continue
        acc = cm[i, i] / n
        cells = " ".join((f"{cm[i,j]:>4}" if cm[i, j] else "   .") for j in range(10))
        flag = "  <-- WEAK" if acc < 0.9 else ""
        print(f"  {i}      {cells} {cm[i,10]:>4}  {acc:.2f} {n:>3}{flag}")


report("yt6 @1080p (HELD OUT)", yt6())
report("your captures + YouTube manual (overlaps train)", load_real() + yt_manual())
