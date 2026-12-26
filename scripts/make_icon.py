# -*- coding: utf-8 -*-
"""生成 RustBox 应用图标：assets/rustbox.ico（黄色圆角方块 + 白色播放三角）。
用法：python scripts/make_icon.py [out.ico]
多尺寸（16/20/24/32/40/48/64/128/256），每档 PNG 压缩存入 ICO（Vista+ 支持）。
"""
import io
import struct
import sys

from PIL import Image, ImageDraw

SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]


def render(size: int) -> Image.Image:
    S = 8  # 超采样倍数
    n = size * S
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    m = round(n * 0.035)          # 外边距
    r = round(n * 0.215)          # 圆角半径
    # 竖向渐变底板（上亮下深）
    top = (255, 214, 64)
    bot = (255, 166, 0)
    grad = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    gd = ImageDraw.Draw(grad)
    for y in range(m, n - m):
        t = (y - m) / max(1, (n - 2 * m - 1))
        col = tuple(round(top[i] + (bot[i] - top[i]) * t) for i in range(3)) + (255,)
        gd.line([(0, y), (n, y)], fill=col)
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle([m, m, n - m, n - m], radius=r, fill=255)
    img.paste(grad, (0, 0), mask)
    # 顶部柔和高光（让黄色更有层次）
    hl = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    ImageDraw.Draw(hl).rounded_rectangle([m, m, n - m, round(n * 0.52)], radius=r, fill=(255, 255, 255, 38))
    hl.putalpha(Image.composite(hl.getchannel("A"), Image.new("L", (n, n), 0), mask))
    img = Image.alpha_composite(img, hl)
    d = ImageDraw.Draw(img)
    # 白色播放三角（视觉重心略右移）
    cx, cy = n * 0.515, n * 0.5
    tri_h = n * 0.40           # 三角高度
    tri_w = tri_h * 0.92       # 三角宽度
    x0 = cx - tri_w * 0.42
    pts = [(x0, cy - tri_h / 2), (x0, cy + tri_h / 2), (x0 + tri_w, cy)]
    # 轻微圆角：先画大三角，再收一点圆
    d.polygon(pts, fill=(255, 255, 255, 255))
    rr = max(1, round(n * 0.022))
    for px, py in pts:
        d.ellipse([px - rr, py - rr, px + rr, py + rr], fill=(255, 255, 255, 255))
    # 三角下方很淡的投影，提高小尺寸辨识度
    return img.resize((size, size), Image.LANCZOS)


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "assets/rustbox.ico"
    imgs = [render(s) for s in SIZES]
    blobs = []
    for im in imgs:
        buf = io.BytesIO()
        im.save(buf, format="PNG", optimize=True)
        blobs.append(buf.getvalue())
    n = len(imgs)
    header = struct.pack("<HHH", 0, 1, n)
    datasize = 6 + 16 * n
    entries = b""
    data = b""
    for s, blob in zip(SIZES, blobs):
        w = 0 if s >= 256 else s
        entries += struct.pack("<BBBBHHII", w, w, 0, 0, 1, 32, len(blob), datasize + len(data))
        data += blob
    with open(out, "wb") as f:
        f.write(header + entries + data)
    # 另存一张 256 预览图便于检查
    imgs[-1].save("assets/rustbox_preview.png")
    print("saved", out, "sizes", SIZES)


if __name__ == "__main__":
    main()
