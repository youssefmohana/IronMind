"""Draws the fonts, icons and logo of the desktop into ui/assets/.

Only needed after changing them: the results are part of the source code.
    python tools/assets.py <folder with the DejaVu .ttf files, the Mono ones too>
"""
import math, os, sys
from struct import pack
from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "ui", "assets")
FONTS = sys.argv[1]
S = 8  # everything is drawn this much larger, then scaled down


def font(name, file, size, height, chars, baseline=None):
    """Height, count, then per character: code, offset, width, height, left, top,
    advance. Then the coverage of all characters, one byte per pixel. Characters
    that the font lacks are left out."""
    f = ImageFont.truetype(os.path.join(FONTS, file), size, layout_engine=ImageFont.Layout.BASIC)
    capital = -f.getbbox("H", anchor="ls")[1]
    if baseline is None:
        baseline = (height + capital + 1) // 2  # capitals end up in the middle
    missing = bytes(f.getmask("\U000F0000"))
    table, pixels = b"", b""
    for c in sorted(set(chars)):
        if c != " " and bytes(f.getmask(c)) == missing:
            continue
        x0, y0, x1, y1 = f.getbbox(c, anchor="ls")
        w, h = max(0, x1 - x0), max(0, y1 - y0)
        image = Image.new("L", (max(w, 1), max(h, 1)))
        ImageDraw.Draw(image).text((-x0, -y0), c, 255, font=f, anchor="ls")
        table += pack("<IIBBbbBxxx", ord(c), len(pixels), w, h, x0, baseline + y0, round(f.getlength(c)))
        pixels += image.tobytes() if w and h else b""
    count = len(table) // 16
    with open(os.path.join(OUT, name + ".font"), "wb") as out:
        out.write(pack("<HH", height, count) + table + pixels)
    print(name, count, "characters,", len(table) + len(pixels), "bytes")


def span(*ranges):
    return "".join(chr(c) for a, b in ranges for c in range(a, b + 1) if c not in range(0x7F, 0xA0) and c != 0xAD)


def gradient(size, top, bottom):
    image = Image.new("RGBA", (1, size))
    for y in range(size):
        t = y / (size - 1)
        image.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,))
    return image.resize((size, size))


WHITE = (255, 255, 255, 255)


class Pen:
    """Draws in units of a 56-pixel icon."""
    def __init__(self, image):
        self.d, self.k = ImageDraw.Draw(image), image.width / 56

    def at(self, *v):
        return [x * self.k for x in v]

    def line(self, points, width=4, fill=WHITE):
        p = [tuple(self.at(*q)) for q in points]
        w = width * self.k
        self.d.line(p, fill, round(w), joint="curve")
        for x, y in p:
            self.d.ellipse((x - w / 2, y - w / 2, x + w / 2, y + w / 2), fill)

    def dot(self, x, y, r, fill=WHITE):
        self.d.ellipse(self.at(x - r, y - r, x + r, y + r), fill)

    def box(self, x0, y0, x1, y1, r, fill=WHITE):
        self.d.rounded_rectangle(self.at(x0, y0, x1, y1), r * self.k, fill)

    def shape(self, points, fill=WHITE):
        self.d.polygon([tuple(self.at(*p)) for p in points], fill)


def terminal(p, back):
    p.line([(15, 20), (24, 28), (15, 36)], 4.5)
    p.line([(29, 37), (41, 37)], 4.5)

def chat(p, back):
    p.box(12, 14, 44, 37, 8)
    p.shape([(18, 34), (18, 45), (29, 36)])
    for x in (21, 28, 35):
        p.dot(x, 25.5, 2.6, back)

def files(p, back):
    p.box(11, 15, 28, 27, 4)
    p.box(11, 20, 45, 41, 4)
    p.box(11, 24, 45, 26, 0, back)

def editor(p, back):
    p.box(14, 12, 39, 44, 4)
    for y, x in ((20, 33), (26, 33), (32, 26)):
        p.line([(20, y), (x, y)], 2.4, back)
    p.line([(31, 42), (45, 28)], 9, back)
    p.line([(32, 41), (44, 29)], 5)

def monitor(p, back):
    p.line([(10, 30), (19, 30), (25, 16), (32, 41), (37, 28), (46, 28)], 4)

def lab(p, back):
    left, mid, right = [(14, 20), (14, 36)], [(28, 13), (28, 28), (28, 43)], [(42, 28)]
    for a, b in ((left, mid), (mid, right)):
        for q in a:
            for r in b:
                p.line([q, r], 1.8, (255, 255, 255, 170))
    for x, y in left + mid + right:
        p.dot(x, y, 4.6)

def bench(p, back):
    # A speed gauge: an arc of ticks and a needle near the top of the scale.
    for i in range(9):
        a = math.pi * (1 + i / 8)
        r0 = 13 if i % 2 == 0 else 15
        p.line([(28 + r0 * math.cos(a), 34 + r0 * math.sin(a)), (28 + 18 * math.cos(a), 34 + 18 * math.sin(a))], 2.6)
    a = math.pi * 1.78
    p.line([(28, 34), (28 + 14 * math.cos(a), 34 + 14 * math.sin(a))], 3.6)
    p.dot(28, 34, 4.4)
    p.line([(17, 42), (39, 42)], 2.6, (255, 255, 255, 170))

def music(p, back):
    p.shape([(22, 15), (42, 11), (42, 18), (22, 22)])
    p.line([(23.5, 17), (23.5, 39)], 3.2)
    p.line([(40.5, 13), (40.5, 35)], 3.2)
    for x, y in ((19, 39.5), (36, 35.5)):
        p.d.ellipse(p.at(x - 6, y - 4.8, x + 6, y + 4.8), WHITE)

def calculator(p, back):
    p.line([(14, 19), (24, 19)], 3.6); p.line([(19, 14), (19, 24)], 3.6)
    p.line([(33, 19), (42, 19)], 3.6)
    p.line([(15.5, 33.5), (22.5, 40.5)], 3.6); p.line([(22.5, 33.5), (15.5, 40.5)], 3.6)
    p.line([(33, 34), (42, 34)], 3.6); p.line([(33, 41), (42, 41)], 3.6)

def clock(p, back):
    p.dot(28, 28, 17); p.dot(28, 28, 13.4, back)
    p.line([(28, 19), (28, 28), (34.5, 32)], 3.4)

def gear(cx, cy, r, teeth=8, depth=0.23):
    """Outline of a gear."""
    out = []
    for i in range(teeth):
        for at, k in ((-0.30, 1 - depth), (-0.17, 1), (0.17, 1), (0.30, 1 - depth)):
            a = 2 * math.pi * (i + at) / teeth - math.pi / 2
            out.append((cx + r * k * math.cos(a), cy + r * k * math.sin(a)))
    return out

def system(p, back):
    p.shape(gear(28, 28, 18)); p.dot(28, 28, 6.2, back)


def deck(p, back):
    p.box(10, 11, 33, 33, 4); p.box(37, 11, 46, 20, 3); p.box(37, 24, 46, 33, 3)
    p.box(10, 37, 19, 46, 3); p.box(23, 37, 32, 46, 3); p.box(36, 37, 45, 46, 3)
    p.box(14, 15, 29, 29, 2, back); p.dot(21.5, 22, 3.5)


def review(p, back):
    p.line([(12, 16), (30, 16)]); p.line([(12, 26), (25, 26)]); p.line([(12, 36), (20, 36)])
    p.line([(26, 37), (33, 44), (46, 24)], 5)


def swarm(p, back):
    for x, y in [(28, 28), (28, 11), (13, 20), (13, 37), (28, 45), (43, 37), (43, 20)]:
        r = 7 if (x, y) == (28, 28) else 5
        if r == 5:
            p.line([(28, 28), (x, y)], 1.6)
        p.d.polygon([v for a in range(6) for v in p.at(x + r * math.sin(a * math.pi / 3), y - r * math.cos(a * math.pi / 3))], WHITE)


def apps(p, bg):  # four tiles, one of them held under a glass
    for x, y in ((14, 14), (31, 14), (14, 31)):
        p.d.rounded_rectangle(p.at(x, y, x + 12, y + 12), 3 * p.k, WHITE)
    p.d.ellipse(p.at(30, 30, 41, 41), outline=WHITE, width=round(3 * p.k))
    p.d.line(p.at(40, 40, 45, 45), WHITE, round(3.5 * p.k))


def builds(p, bg):  # a hammer
    p.d.rounded_rectangle(p.at(13, 13, 35, 23), 3 * p.k, WHITE)
    p.d.line(p.at(27, 22, 42, 45), WHITE, round(5 * p.k))


def guest(p, bg):  # a box that is closed on all sides
    p.d.line(p.at(28, 12, 43, 20, 43, 37, 28, 45, 13, 37, 13, 20, 28, 12), WHITE, round(3 * p.k), joint="curve")
    p.d.line(p.at(13, 20, 28, 28, 43, 20), WHITE, round(3 * p.k), joint="curve")
    p.d.line(p.at(28, 28, 28, 45), WHITE, round(3 * p.k))


APPS = [  # in the order of `App` in desktop.rs
    (terminal, (255, 138, 76), (214, 72, 30)),
    (chat, (167, 139, 250), (109, 74, 224)),
    (files, (74, 190, 252), (14, 134, 219)),
    (editor, (129, 148, 255), (72, 84, 222)),
    (monitor, (52, 211, 183), (13, 148, 136)),
    (lab, (251, 146, 92), (219, 70, 58)),
    (bench, (248, 113, 113), (200, 30, 60)),
    (music, (255, 122, 160), (232, 58, 105)),
    (calculator, (255, 190, 75), (240, 146, 14)),
    (clock, (112, 214, 133), (33, 158, 88)),
    (system, (160, 190, 230), (84, 110, 160)),
    (deck, (110, 235, 245), (20, 140, 170)),
    (review, (200, 175, 255), (120, 80, 220)),
    (swarm, (130, 230, 200), (20, 140, 120)),
    (apps, (150, 200, 255), (60, 110, 210)),
    (builds, (245, 200, 90), (190, 110, 20)),
    (guest, (255, 205, 130), (190, 120, 40)),
]


def icon(draw, top, bottom, size):
    """A dark glass tile with the drawing as a glowing line in the app's color."""
    big = size * S
    back = gradient(big, (27, 30, 48), (9, 10, 19))
    # Light of the app's color rising from below.
    wash = Image.new("RGBA", (big, big))
    ImageDraw.Draw(wash).ellipse((-big * 0.3, big * 0.55, big * 1.3, big * 1.5), bottom + (110,))
    back.alpha_composite(wash.filter(ImageFilter.GaussianBlur(big / 7)))
    glyph = Image.new("RGBA", (big, big))
    draw(Pen(glyph), (0, 0, 0, 0))
    shape = glyph.getchannel("A")
    bright = tuple(min(255, c + (255 - c) * 2 // 3) for c in top)
    glow = Image.new("RGBA", (big, big), top + (255,))
    glow.putalpha(shape.filter(ImageFilter.GaussianBlur(big / 16)).point(lambda a: min(255, a * 2)))
    back.alpha_composite(glow)
    neon = gradient(big, bright, top)
    neon.putalpha(shape)
    back.alpha_composite(neon)
    # A thin rim, bright at the top.
    r = big * 0.25
    mask, inner = Image.new("L", (big, big)), Image.new("L", (big, big))
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, big - 1, big - 1), r, 255)
    edge = max(1, big // 34)
    ImageDraw.Draw(inner).rounded_rectangle((edge, edge, big - 1 - edge, big - 1 - edge), r - edge, 255)
    rim = gradient(big, top, bottom)
    fade = gradient(big, (230,) * 3, (70,) * 3).getchannel("R")
    rim.putalpha(ImageChops.multiply(ImageChops.subtract(mask, inner), fade))
    back.alpha_composite(rim)
    back.putalpha(mask)
    return back.resize((size, size), Image.LANCZOS)


from logo import logo  # tools/logo.py


def save(name, *images):
    with open(os.path.join(OUT, name), "wb") as out:
        for i in images:
            out.write(i.tobytes())


text = span((0x20, 0x17F), (0x370, 0x3FF), (0x400, 0x45F), (0x2010, 0x2026), (0x2190, 0x2195)) + "€™−√∞≈≠≤≥✓✗▶●○♪♫⌫�"
text = "".join(c for c in text if c not in "͸͹΀΁΂΃΋΍΢")
# Arabic: letters, vowel marks, digits and punctuation, and every joined shape
# (presentation forms B), which `ui::arabic` picks from.
arabic = span((0x60C, 0x60C), (0x61B, 0x61B), (0x61F, 0x61F), (0x621, 0x652), (0x660, 0x66D), (0xFE70, 0xFEFC))
text += arabic
font("regular", "DejaVuSans.ttf", 14, 16, text)
font("bold", "DejaVuSans-Bold.ttf", 14, 16, text)
font("small", "DejaVuSans.ttf", 12, 14, text)
font("large", "DejaVuSans-Bold.ttf", 21, 26, span((0x20, 0x17F)) + "−×÷…" + arabic)
font("huge", "DejaVuSans-Bold.ttf", 42, 48, span((0x20, 0x7E)) + "−")
# For the terminal: every character 9 pixels wide, with lines and blocks that
# join up from one row to the next.
mono = span((0x20, 0x17F), (0x370, 0x3FF), (0x400, 0x45F), (0x2010, 0x2027), (0x2030, 0x203A), (0x2190, 0x21FF),
            (0x2200, 0x22FF), (0x2500, 0x25FF)) + "€™✓✗❯➜⚡�" + arabic
font("mono", "DejaVuSansMono.ttf", 15, 18, mono, baseline=14)
font("monobold", "DejaVuSansMono-Bold.ttf", 15, 18, mono, baseline=14)
save("icons56.rgba", *(icon(*a, 56) for a in APPS))
save("icons24.rgba", *(icon(*a, 24) for a in APPS))
save("logo300.rgba", logo(300))
save("logo28.rgba", logo(28))
save("logo64.rgba", logo(64))
save("logo40.rgba", logo(40))

if len(sys.argv) > 2:  # a picture of everything, to look at
    sheet = Image.new("RGBA", (1400, 400), (24, 26, 40, 255))
    for i, a in enumerate(APPS):
        sheet.alpha_composite(icon(*a, 56), (10 + i * 60, 10))
        sheet.alpha_composite(icon(*a, 24), (10 + i * 60, 80))
    sheet.alpha_composite(logo(300), (1090, 5))
    sheet.alpha_composite(logo(28), (10, 120))
    sheet.save(sys.argv[2])
