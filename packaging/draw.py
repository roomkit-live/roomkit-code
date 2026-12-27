"""Draw the application's icons and the disk image's background, after a change of design.

Usage, on a Mac: uv run --no-project --with pillow==13.0.0 python packaging/draw.py

The pictures are committed: a release only copies them. The mark is the one of
roomkit-gui's Dock icon, on the same 128-unit grid.
"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
NAVY, INDIGO = (0x0F, 0x17, 0x2A), (0x63, 0x66, 0xF1)
DRAWN = 4  # times the final size, then reduced


def mark(size, margin):
    """The rounded square and its four rooms, `margin` units from the edges."""
    side = size * DRAWN
    image = Image.new("RGBA", (side, side))
    pen = ImageDraw.Draw(image)
    unit = side / 128
    # macOS cuts its icons to 824 pixels of 1024, 12.5 units from the edges: Windows ones fill more.
    grow = (64 - margin) / 52
    place = lambda n: (64 + (n - 64) * grow) * unit
    pen.rounded_rectangle([place(12), place(12), place(116), place(116)],
                          23.5 * grow * unit, fill=INDIGO)
    pen.rounded_rectangle([place(15), place(15), place(113), place(113)],
                          20.5 * grow * unit, fill=NAVY)
    for x, y, opacity in [(34, 34, 1), (67, 34, .8), (34, 67, .8), (67, 67, .55)]:
        color = tuple(round(b + (a - b) * opacity) for a, b in zip(INDIGO, NAVY))
        pen.rounded_rectangle([place(x), place(y), place(x + 27), place(y + 27)],
                              6 * grow * unit, fill=color)
    return image.resize((size, size), Image.Resampling.LANCZOS)


def background(scale):
    """The window of the disk image: dmg.json places the two icons on it."""
    width, height, times = 640, 400, scale * DRAWN
    # Light on purpose: Finder writes the icons' names in black over a picture, in Dark Mode too.
    top, bottom = (0xF5, 0xF6, 0xFE), (0xDB, 0xDE, 0xF9)
    image = Image.new("RGB", (width * times, height * times))
    pen = ImageDraw.Draw(image)
    for y in range(image.height):
        part = y / image.height
        shade = tuple(round(a + (b - a) * part) for a, b in zip(top, bottom))
        pen.line([(0, y), (image.width, y)], fill=shade)
    start, end, middle, head, thick = (n * times for n in (280, 360, 190, 17, 7))
    tips = [(end - head, middle - head), (end, middle), (end - head, middle + head)]
    pen.line([(start, middle), (end, middle)], fill=INDIGO, width=thick)
    pen.line(tips, fill=INDIGO, width=thick, joint="curve")
    for x, y in [(start, middle), *tips]:
        pen.circle((x, y), thick / 2, fill=INDIGO)
    font = ImageFont.truetype("/System/Library/Fonts/SFNS.ttf", 17 * times)
    pen.text((image.width / 2, 48 * times), "Drag RoomKit Code to the Applications folder",
             font=font, fill=NAVY, anchor="mm")
    return image.resize((width * scale, height * scale), Image.Resampling.LANCZOS)


mark(1024, 12.5).save(HERE / "macos" / "icon.icns")
mark(256, 3).save(HERE / "windows" / "icon.ico",
                  sizes=[(n, n) for n in (16, 24, 32, 48, 64, 128, 256)])
background(1).save(HERE / "macos" / "dmg-background.png", optimize=True)
background(2).save(HERE / "macos" / "dmg-background@2x.png", optimize=True)
