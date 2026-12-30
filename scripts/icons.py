#!/usr/bin/env python3
"""Every icon of moi's app, from its two drawings: src/web/icon-day.png and icon-night.png, the television
of the opening where its planet and stars are there, each a square of 906 with room around it.

    python3 scripts/icons.py      (needs Pillow)

On a Home Screen it is the night drawing on plain black, in the picture itself, because iOS makes black of
what is transparent. A browser's tab has the mark alone, by day or by night.
ARCHITECTURE.md § The app (The look)."""
from pathlib import Path

from PIL import Image

WEB = Path(__file__).resolve().parent.parent / "src" / "web"
DAY, NIGHT = (Image.open(WEB / f"icon-{k}.png").convert("RGBA") for k in ("day", "night"))


def scaled(picture, side):
    """Smaller, without a dark seam: what is transparent has no colour to give."""
    return picture.convert("RGBa").resize((side, side), Image.LANCZOS).convert("RGBA")


def on_black(side, share):
    """The night drawing on a black square, `share` of its width."""
    ground, own = Image.new("RGBA", (side, side), (0, 0, 0, 255)), round(side * share)
    ground.alpha_composite(scaled(NIGHT, own), ((side - own) // 2, (side - own) // 2))
    return ground.convert("RGB").quantize(128, dither=Image.Dither.NONE)


def tab(drawing, side=64):
    """The mark alone, in a square with 4 % of room."""
    mark = drawing.crop(drawing.getchannel("A").point(lambda a: 255 * (a > 8)).getbbox())
    whole = round(max(mark.size) / 0.92)
    square = Image.new("RGBA", (whole, whole))
    square.paste(mark, ((whole - mark.width) // 2, (whole - mark.height) // 2))
    return scaled(square, side)


for side in (180, 192, 512):
    on_black(side, 0.84).save(WEB / f"icon-{side}.png", optimize=True)
on_black(512, 0.66).save(WEB / "icon-512-maskable.png", optimize=True)
tab(DAY).save(WEB / "tab-day.png", optimize=True)
tab(NIGHT).save(WEB / "tab-night.png", optimize=True)
