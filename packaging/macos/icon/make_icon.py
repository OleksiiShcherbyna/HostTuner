#!/usr/bin/env python3
"""Draws the Tunewright icon (a tuning fork on a rounded square) as icon-1024.png.

    python3 packaging/macos/icon/make_icon.py        # needs Pillow
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

S = 2048            # drawn large, then scaled down for smooth edges
OUT = 1024


def background():
    top, bottom = (36, 99, 235), (13, 148, 136)      # blue to teal
    vertical = Image.linear_gradient("L").resize((S, S))
    horizontal = vertical.rotate(90)
    t = Image.blend(vertical, horizontal, 0.35)
    return Image.composite(Image.new("RGB", (S, S), bottom), Image.new("RGB", (S, S), top), t)


def main():
    margin = int(S * 0.098)                           # the Apple icon grid leaves room for a shadow
    box = (margin, margin, S - margin, S - margin)
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle(box, radius=int((S - 2 * margin) * 0.225), fill=255)

    canvas = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    shadow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    shadow.paste((0, 0, 0, 90), mask=mask.filter(ImageFilter.GaussianBlur(S * 0.012)))
    canvas.alpha_composite(shadow, (0, int(S * 0.012)))
    canvas.paste(background(), mask=mask)

    d = ImageDraw.Draw(canvas)
    white = (255, 255, 255, 255)
    cx = S // 2
    w = int(S * 0.058)                                # stroke width of the fork
    gap = int(S * 0.115)                              # half the distance between the prongs
    top_y, bend_y = int(S * 0.23), int(S * 0.52)
    for sign in (-1, 1):                              # two prongs with rounded ends
        x = cx + sign * gap
        d.rounded_rectangle((x - w // 2, top_y, x + w // 2, bend_y + w), radius=w // 2, fill=white)
    # The U-shaped bottom joining the prongs.
    r = gap
    d.arc((cx - r - w // 2, bend_y - r + w, cx + r + w // 2, bend_y + r + w), 0, 180, fill=white, width=w)
    d.rounded_rectangle((cx - w // 2, bend_y + r + w // 2, cx + w // 2, int(S * 0.77)), radius=w // 2, fill=white)
    d.ellipse((cx - int(w * 0.8), int(S * 0.76), cx + int(w * 0.8), int(S * 0.76) + int(w * 1.6)), fill=white)

    # Sound waves on both sides.
    for sign in (-1, 1):
        for i, alpha in enumerate((235, 170, 105)):
            rr = int(S * (0.20 + 0.075 * i))
            x0 = cx + sign * int(S * 0.0) - rr
            box_ = (x0, int(S * 0.32) - rr + int(S * 0.05), x0 + 2 * rr, int(S * 0.32) + rr + int(S * 0.05))
            start, end = (-50, 50) if sign > 0 else (130, 230)
            d.arc(box_, start, end, fill=(255, 255, 255, alpha), width=int(w * 0.62))

    out = canvas.resize((OUT, OUT), Image.LANCZOS)
    out.save(Path(__file__).with_name("icon-1024.png"))
    print("wrote icon-1024.png")


main()
