"""Generates the ABDM-rs application icon (icon.png + app.ico).

Run from the repository root with Pillow installed:

    python crates/abdm-app/resources/generate_icon.py

The artwork is a rounded deep-blue (#14517a) tile with a white download arrow
dropping into a tray. The tile color matches the light-mode primary button.
It is drawn once at 1024 px and downsampled with Lanczos to every size embedded
in the .ico container (16-256 px).
"""

from pathlib import Path

from PIL import Image, ImageChops, ImageDraw

OUT_DIR = Path(__file__).resolve().parent
MASTER = 1024

# Brand background color; matches the light-mode primary button (#14517a).
BRAND_BLUE = (0x14, 0x51, 0x7A)


def brand_tile() -> Image.Image:
    return Image.new("RGB", (MASTER, MASTER), BRAND_BLUE)


def draw_master() -> Image.Image:
    margin = 28
    radius = 232

    mask = Image.new("L", (MASTER, MASTER), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [margin, margin, MASTER - margin, MASTER - margin], radius=radius, fill=255
    )

    canvas = Image.new("RGBA", (MASTER, MASTER), (0, 0, 0, 0))
    canvas.paste(brand_tile(), (0, 0), mask)

    glyph = Image.new("L", (MASTER, MASTER), 0)
    g = ImageDraw.Draw(glyph)

    def round_line(points, width):
        g.line(points, fill=255, width=width, joint="curve")
        r = width // 2
        for x, y in (points[0], points[-1]):
            g.ellipse([x - r, y - r, x + r, y + r], fill=255)

    # Arrow: vertical stem plus chevron head.
    round_line([(512, 214), (512, 572)], 92)
    round_line([(306, 432), (512, 638), (718, 432)], 92)

    # Tray: open-top U built on its own mask as an outer rounded box with the
    # top sliced off plus an inner rounded cutout, so the walls keep a
    # constant stroke width.
    tray = Image.new("L", (MASTER, MASTER), 0)
    t = ImageDraw.Draw(tray)
    tray_w = 84
    left, right, top, bottom = 236, 788, 594, 854  # centre lines and outer bottom
    corner = 116  # bottom corner radius at the stroke centre line
    half = tray_w // 2
    x0, x1 = left - half, right + half
    r_out, r_in = corner + half, corner - half
    outer_top = top - 300  # extend past the slice so only bottom corners round
    t.rounded_rectangle([x0, outer_top, x1, bottom], radius=r_out, fill=255)
    t.rectangle([0, 0, MASTER, top], fill=0)
    t.rounded_rectangle([x0 + tray_w, outer_top, x1 - tray_w, bottom - tray_w], radius=r_in, fill=0)
    for x in (left, right):
        t.ellipse([x - half, top - half, x + half, top + half], fill=255)
    glyph = ImageChops.lighter(glyph, tray)

    white = Image.new("RGBA", (MASTER, MASTER), (255, 255, 255, 255))
    canvas.paste(white, (0, 0), glyph)
    return canvas


def main() -> None:
    master = draw_master()
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]

    icon_png = master.resize((256, 256), Image.Resampling.LANCZOS)
    icon_png.save(OUT_DIR / "icon.png")

    # Pillow resamples the source for every requested frame; start from 256 so
    # all frames are produced from a single high-quality downscale.
    icon_png.save(OUT_DIR / "app.ico", format="ICO", sizes=[(s, s) for s in reversed(sizes)])


if __name__ == "__main__":
    main()
