"""Generates assets/icon-256.png and assets/icon.ico (PNG-compressed ICO frames).

The mark is an "A" built from a mountain peak (the aerie) with an egg where the crossbar would be.
Run:  python scripts/gen_icon.py      (needs Pillow)
"""
import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw

S = 4  # supersampling
N = 256 * S


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


def build() -> Image.Image:
    top, bottom = (36, 72, 168), (14, 28, 70)
    grad = Image.new("RGB", (N, N))
    gd = ImageDraw.Draw(grad)
    for y in range(N):
        gd.line([(0, y), (N, y)], fill=lerp(top, bottom, y / (N - 1)))
    mask = Image.new("L", (N, N), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, N - 1, N - 1], radius=58 * S, fill=255)
    img = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    img.paste(grad, (0, 0), mask)

    d = ImageDraw.Draw(img)
    w = 30 * S
    pts = [(62 * S, 196 * S), (128 * S, 58 * S), (194 * S, 196 * S)]
    d.line(pts, fill=(240, 246, 255, 255), width=w, joint="curve")
    for p in (pts[0], pts[2]):
        r = w // 2
        d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], fill=(240, 246, 255, 255))
    r = w // 2
    d.ellipse([pts[1][0] - r, pts[1][1] - r, pts[1][0] + r, pts[1][1] + r], fill=(240, 246, 255, 255))
    # the egg
    cx, cy, rx, ry = 128 * S, 150 * S, 23 * S, 29 * S
    d.ellipse([cx - rx, cy - ry, cx + rx, cy + ry], fill=(245, 184, 61, 255))
    return img.resize((256, 256), Image.LANCZOS)


def ico(frames):
    blobs = []
    for im in frames:
        b = io.BytesIO()
        im.save(b, format="PNG")
        blobs.append((im.width, b.getvalue()))
    head = struct.pack("<HHH", 0, 1, len(blobs))
    offset = 6 + 16 * len(blobs)
    entries = b""
    body = b""
    for size, data in blobs:
        entries += struct.pack(
            "<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset + len(body)
        )
        body += data
    return head + entries + body


if __name__ == "__main__":
    out = Path(__file__).resolve().parent.parent / "assets"
    out.mkdir(exist_ok=True)
    base = build()
    base.save(out / "icon-256.png", optimize=True)
    frames = [base.resize((s, s), Image.LANCZOS) for s in (256, 64, 48, 32, 16)]
    (out / "icon.ico").write_bytes(ico(frames))
    print("wrote", out)
