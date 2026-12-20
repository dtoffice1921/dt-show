"""Draws the DT Show app icon and writes AppIcon.icns plus a 256 px PNG.

Run from the repo root: python3 macos/make_icon.py  (needs Pillow).
"""
from PIL import Image, ImageDraw, ImageFilter

S = 1024


def lerp(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def draw(size=S):
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    # Shadow under the tile (macOS icon grid: 824 px tile, 100 px margin).
    shadow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle((100, 118, 924, 942), 186, fill=(0, 0, 0, 110))
    img.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(18)))

    # Tile: vertical gradient, warm orange to deep red.
    grad = Image.new("RGBA", (S, S))
    top, bottom = (255, 122, 69), (196, 30, 42)
    for y in range(S):
        t = max(0.0, min(1.0, (y - 100) / 824))
        ImageDraw.Draw(grad).line([(0, y), (S, y)], fill=lerp(top, bottom, t) + (255,))
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle((100, 100, 924, 924), 186, fill=255)
    img.paste(grad, (0, 0), mask)

    d = ImageDraw.Draw(img)
    # Soft highlight on the upper half of the tile.
    hl = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    ImageDraw.Draw(hl).rounded_rectangle((100, 100, 924, 512), 186, fill=(255, 255, 255, 28))
    hl = hl.filter(ImageFilter.GaussianBlur(60))
    img.alpha_composite(Image.composite(hl, Image.new("RGBA", (S, S)), mask))

    # Projection screen with a play triangle.
    d.rounded_rectangle((222, 262, 802, 640), 40, fill=(255, 255, 255, 255))
    d.rounded_rectangle((246, 286, 778, 616), 24, fill=(28, 30, 38, 255))
    cx, cy = 512, 451
    d.polygon([(cx - 58, cy - 82), (cx - 58, cy + 82), (cx + 88, cy)], fill=(255, 106, 61, 255))
    # Stand.
    d.rounded_rectangle((494, 640, 530, 742), 12, fill=(255, 255, 255, 235))
    d.rounded_rectangle((382, 734, 642, 772), 19, fill=(255, 255, 255, 235))
    return img if size == S else img.resize((size, size), Image.LANCZOS)


if __name__ == "__main__":
    base = draw()
    base.save("macos/AppIcon-1024.png")
    base.resize((256, 256), Image.LANCZOS).save("assets/icon-256.png")
    base.save(
        "macos/AppIcon.icns",
        format="ICNS",
        append_images=[base.resize((n, n), Image.LANCZOS) for n in (16, 32, 64, 128, 256, 512)],
    )
