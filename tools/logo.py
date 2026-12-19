"""The IronMind logo: a hexagonal ironmind core cut like a gem, lit from the top
left, with a cyan signal through its middle. Writes the desktop's pictures to
ui/assets/ and logo.svg next to the README.
    python tools/logo.py
"""
import math, os
from PIL import Image, ImageChops, ImageDraw, ImageFilter

HERE = os.path.dirname(os.path.abspath(__file__))
DARK, LIGHT = (110, 32, 12), (255, 178, 110)
HOLE, CYAN = (14, 18, 28), (80, 220, 255)


def ring(c, r, turn=0.0):
    return [(c + r * math.cos(a), c + r * math.sin(a)) for a in (math.pi / 3 * i - math.pi / 2 + turn for i in range(6))]


def facets(c, r):
    """(points, color) of every face, back to front."""
    outer, mid, inner = ring(c, r), ring(c, r * 0.70), ring(c, r * 0.40)
    out = []
    def face(points, k):
        x = sum(p[0] for p in points) / len(points) - c
        y = sum(p[1] for p in points) / len(points) - c
        t = min(1, max(0, (-x * 0.6 - y * 0.8) / math.hypot(x, y) * k * 0.5 + 0.5))
        out.append((points, tuple(round(a + (b - a) * t) for a, b in zip(DARK, LIGHT))))
    for i in range(6):
        j = (i + 1) % 6
        face([outer[i], outer[j], mid[j], mid[i]], 0.95)
        face([mid[i], mid[j], inner[j], inner[i]], -0.7)
    return out, inner


def logo(size):
    big = size * 4
    image = Image.new("RGBA", (big, big))
    d = ImageDraw.Draw(image)
    c, r = big / 2, big * 0.49
    faces, inner = facets(c, r)
    for points, color in faces:
        d.polygon(points, color + (255,), color + (255,))
    d.polygon(inner, HOLE + (255,))
    # The signal: a soft cyan glow inside the hole, and a bright line across it.
    glow = Image.new("RGBA", (big, big))
    g = ImageDraw.Draw(glow)
    g.ellipse([c - r * 0.26, c - r * 0.26, c + r * 0.26, c + r * 0.26], CYAN + (150,))
    glow = glow.filter(ImageFilter.GaussianBlur(big * 0.03))
    mask = Image.new("L", (big, big))
    ImageDraw.Draw(mask).polygon(inner, 255)
    image.paste(glow, (0, 0), ImageChops.multiply(glow.getchannel("A"), mask))
    w = max(2, big * 0.035)
    d.line([(c - r * 0.3, c), (c + r * 0.3, c)], (210, 248, 255, 255), round(w))
    return image.resize((size, size), Image.LANCZOS)


def svg(size=256):
    c, r = size / 2, size * 0.49
    faces, inner = facets(c, r)
    pts = lambda p: " ".join(f"{x:.1f},{y:.1f}" for x, y in p)
    body = "".join(f'<polygon points="{pts(p)}" fill="#{a:02x}{b:02x}{k:02x}" stroke="#{a:02x}{b:02x}{k:02x}" stroke-width="0.6"/>'
                   for p, (a, b, k) in faces)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" width="{size}" height="{size}">'
            '<title>IronMind</title><defs><radialGradient id="g"><stop offset="0" stop-color="#50dcff" stop-opacity=".8"/>'
            '<stop offset="1" stop-color="#50dcff" stop-opacity="0"/></radialGradient></defs>'
            f'{body}<polygon points="{pts(inner)}" fill="#0e121c"/>'
            f'<circle cx="{c}" cy="{c}" r="{r * 0.34:.1f}" fill="url(#g)"/>'
            f'<line x1="{c - r * 0.3:.1f}" y1="{c}" x2="{c + r * 0.3:.1f}" y2="{c}" stroke="#d2f8ff" stroke-width="{size * 0.035:.1f}" stroke-linecap="round"/></svg>\n')


if __name__ == "__main__":
    out = os.path.join(HERE, "..", "ui", "assets")
    for n in (300, 28, 64, 40):
        with open(os.path.join(out, f"logo{n}.rgba"), "wb") as f:
            f.write(logo(n).tobytes())
    with open(os.path.join(HERE, "..", "logo.svg"), "w") as f:
        f.write(svg())
    logo(300).save(os.path.join(HERE, "..", "screenshots", "logo.png"))
    print("logo written")
