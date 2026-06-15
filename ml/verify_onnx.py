"""Sanity-check the exported digits.onnx via onnxruntime (the engine Rust `ort`
wraps): load it, run on all labeled real glyphs, and report accuracy + the
softmax confidence, so we know the deployable artifact behaves."""
import os
import numpy as np
import onnxruntime as ort
from final_train import load_real

HERE = os.path.dirname(__file__)
sess = ort.InferenceSession(os.path.join(HERE, "digits.onnx"),
                            providers=["CPUExecutionProvider"])
iname = sess.get_inputs()[0].name
print("onnx input:", iname, sess.get_inputs()[0].shape,
      "output:", sess.get_outputs()[0].name)

real = load_real()
X = np.stack([a for a, _ in real])[:, None].astype(np.float32)
y = np.array([c for _, c in real])

logits = sess.run(None, {iname: X})[0]
ex = np.exp(logits - logits.max(1, keepdims=True))
prob = ex / ex.sum(1, keepdims=True)
pred = logits.argmax(1)
conf = prob[np.arange(len(pred)), pred]

acc = (pred == y).mean()
print(f"onnx real accuracy (all labeled glyphs): {(pred==y).sum()}/{len(y)} = {acc:.3f}")
print(f"mean confidence on correct: {conf[pred==y].mean():.3f}")
per = {}
for i in range(len(y)):
    c = int(y[i]); per.setdefault(c, [0, 0]); per[c][1] += 1; per[c][0] += int(pred[i] == y[i])
print("per-class (correct/total):", {c: f"{a}/{b}" for c, (a, b) in sorted(per.items())})

# also confirm it predicts synthetic 9 (no real 9 exists) confidently
d = np.load(os.path.join(HERE, "dataset.npz"))
nines = d["X"][d["y"] == 9][:200]
ln = sess.run(None, {iname: nines})[0]
print(f"synthetic-9 recognized as 9: {(ln.argmax(1)==9).mean():.3f} (no real 9 available)")
