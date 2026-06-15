"""Cross-check my (Claude) yt12 labels against a CNN. My labels are an INDEPENDENT
ground truth, so accuracy here = honest held-out digit accuracy on a few-hundred
sample set (vs yt6's 41). Disagreements list = tiles to re-examine (my error or the
CNN's). Run: GIGI_MODEL=digits11.onnx python cross_check.py"""
import os, json
import numpy as np
import onnxruntime as ort

HERE = os.path.dirname(__file__)
JUNK = 10
MODEL = os.environ.get("GIGI_MODEL", "digits11.onnx")
sess = ort.InferenceSession(os.path.join(HERE, MODEL), providers=["CPUExecutionProvider"])
iname = sess.get_inputs()[0].name


def predict(arr):
    logits = sess.run(None, {iname: arr[None, None].astype(np.float32)})[0][0]
    e = np.exp(logits - logits.max()); p = e / e.sum()
    return int(p.argmax()), float(p.max())


def main():
    labels = {int(k): v for k, v in json.load(open(os.path.join(HERE, "yt12_labels.json"))).items()}
    X = np.load(os.path.join(HERE, "yt12_unique.npz"))["X"]
    print(f"model={MODEL}  labeled={len(labels)}  digits={sum(v!=JUNK for v in labels.values())}  junk={sum(v==JUNK for v in labels.values())}")

    cm = np.zeros((10, 11), np.int64)
    disagree = []
    for i, lab in labels.items():
        if lab == JUNK:
            continue
        pred, conf = predict(X[i, 0])
        cm[lab, pred] += 1
        if pred != lab:
            disagree.append((i, lab, pred, round(conf, 2)))
    total = cm.sum(); correct = sum(cm[i, i] for i in range(10))
    print(f"\nDIGIT accuracy (CNN argmax == my label): {correct}/{total} = {correct/total:.3f}")
    print("true\\pred " + " ".join(f"{j:>4}" for j in range(10)) + "  jnk   acc   n")
    for i in range(10):
        n = cm[i].sum()
        if n == 0:
            continue
        cells = " ".join((f"{cm[i,j]:>4}" if cm[i, j] else "   .") for j in range(10))
        flag = "  <-- WEAK" if cm[i, i] / n < 0.9 else ""
        print(f"  {i}      {cells} {cm[i,10]:>4}  {cm[i,i]/n:.2f} {n:>3}{flag}")

    # junk recall: of my-junk tiles, how many the CNN also rejects (pred==JUNK)
    jt = [i for i, l in labels.items() if l == JUNK]
    jrej = sum(predict(X[i, 0])[0] == JUNK for i in jt)
    print(f"\nJUNK: CNN rejects {jrej}/{len(jt)} = {jrej/len(jt):.3f} of my-junk tiles")
    print(f"\nDISAGREEMENTS ({len(disagree)}) [idx, mine, cnn, cnn_conf] -- re-examine:")
    for d in disagree:
        print("  ", d)


if __name__ == "__main__":
    main()
