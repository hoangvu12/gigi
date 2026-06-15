"""Synthesize 'junk' (non-digit) samples for a reject class: the shapes the
segmenter actually emits from non-game / transition frames — diagonal plate-edge
slashes, solid blobs, corner triangles, speckle noise, and partial/clipped glyphs.
Same representation as digits: 28x28, black ink (0) on white (255), float 0..1.
Output: junk_synth.npz (X)."""
import os, random
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

random.seed(99); np.random.seed(99)
HERE = os.path.dirname(__file__)
SIZE = 28
N = 3000
BAHN = os.path.join(os.environ["WINDIR"], "Fonts", "bahnschrift.ttf")


def blank():
    return Image.new("L", (SIZE, SIZE), 255)


def slash():
    im = blank(); d = ImageDraw.Draw(im)
    w = random.randint(2, 6)
    if random.random() < 0.5:
        d.line([(random.randint(-4, 10), random.randint(-4, 6)),
                (random.randint(18, 32), random.randint(22, 32))], fill=0, width=w)
    else:
        d.line([(random.randint(18, 32), random.randint(-4, 6)),
                (random.randint(-4, 10), random.randint(22, 32))], fill=0, width=w)
    return im


def blob():
    im = blank(); d = ImageDraw.Draw(im)
    x0, y0 = random.randint(-6, 10), random.randint(-6, 10)
    x1, y1 = x0 + random.randint(16, 34), y0 + random.randint(16, 34)
    (d.rectangle if random.random() < 0.5 else d.ellipse)([x0, y0, x1, y1], fill=0)
    return im


def triangle():
    im = blank(); d = ImageDraw.Draw(im)
    cx, cy = random.choice([(0, 0), (SIZE, 0), (0, SIZE), (SIZE, SIZE)])
    s = random.randint(14, 30)
    d.polygon([(cx, cy), (cx + (s if cx == 0 else -s), cy), (cx, cy + (s if cy == 0 else -s))], fill=0)
    return im


def speckle():
    a = (np.random.random((SIZE, SIZE)) < random.uniform(0.04, 0.18)).astype(np.float32)
    return Image.fromarray(((1 - a) * 255).astype("uint8"))


def partial():
    """a digit clipped/shifted so only a fragment shows (ambiguous)."""
    f = ImageFont.truetype(BAHN, random.randint(40, 130))
    big = Image.new("L", (SIZE * 2, SIZE * 2), 255)
    d = ImageDraw.Draw(big)
    d.text((random.randint(-30, 5), random.randint(-30, 5)), str(random.randint(0, 9)), font=f, fill=0)
    # take an off-center crop that cuts the glyph
    ox, oy = random.randint(SIZE - 8, SIZE + 8), random.randint(SIZE - 8, SIZE + 8)
    return big.crop((ox, oy, ox + SIZE, oy + SIZE))


def thinline():
    im = blank(); d = ImageDraw.Draw(im)
    if random.random() < 0.5:
        y = random.randint(4, 24); d.line([(0, y), (SIZE, y + random.randint(-3, 3))], fill=0, width=random.randint(1, 3))
    else:
        x = random.randint(4, 24); d.line([(x, 0), (x + random.randint(-3, 3), SIZE)], fill=0, width=random.randint(1, 3))
    return im


GENS = [slash, slash, blob, blob, triangle, speckle, partial, partial, thinline]


def main():
    X = []
    for _ in range(N):
        im = random.choice(GENS)()
        if random.random() < 0.5:
            im = im.filter(ImageFilter.GaussianBlur(random.uniform(0.2, 1.2)))
        X.append(np.asarray(im, np.float32) / 255.0)
    X = np.stack(X)[:, None].astype(np.float32)
    np.savez_compressed(os.path.join(HERE, "junk_synth.npz"), X=X)
    print(f"wrote junk_synth.npz: {X.shape}")
    # peek
    peek = Image.new("L", (10 * SIZE, 8 * SIZE), 128)
    for i in range(80):
        peek.paste(Image.fromarray((X[i, 0] * 255).astype("uint8")), ((i % 10) * SIZE, (i // 10) * SIZE))
    peek.save(os.path.join(HERE, "realcrops", "_junk_peek.png"))
    print("wrote _junk_peek.png")


if __name__ == "__main__":
    main()
