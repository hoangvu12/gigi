"""Emit a parity fixture so the Rust `tract` backend can be checked against a
reference ONNX runtime (onnxruntime) on identical inputs. Runs digits11.onnx over
the real yt6 glyph pool and writes, little-endian:

    u32 count, then per glyph: 784 * f32 (the 28x28 0..1 image) + u32 argmax

Consume it from Rust:
    $env:GIGI_PARITY_BIN="<abs>\ml\parity.bin"
    cargo test -p gigi-core --features ocr-onnx -- --ignored parity
"""
import os, struct
import numpy as np
import onnxruntime as ort

HERE = os.path.dirname(__file__)
X = np.load(os.path.join(HERE, "yt6_unique.npz"))["X"].astype(np.float32)  # [N,1,28,28]

sess = ort.InferenceSession(os.path.join(HERE, "digits11.onnx"),
                            providers=["CPUExecutionProvider"])
iname = sess.get_inputs()[0].name
logits = sess.run(None, {iname: X})[0]          # [N, 11]
preds = logits.argmax(1).astype(np.uint32)

out = os.path.join(HERE, "parity.bin")
with open(out, "wb") as f:
    f.write(struct.pack("<I", len(X)))
    for i in range(len(X)):
        f.write(X[i, 0].astype("<f4").tobytes())  # 784 f32, row-major
        f.write(struct.pack("<I", int(preds[i])))
print(f"wrote {out}: {len(X)} glyphs, pred dist={np.bincount(preds, minlength=11).tolist()}")
