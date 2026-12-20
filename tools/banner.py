"""The README banner: the logo, the name and what IronMind is, over the desktop's
own wallpaper, blurred. Needs the DejaVu fonts (in WSL: /usr/share/fonts/truetype/dejavu).
    python tools/banner.py <folder with DejaVuSans.ttf>
Writes docs/assets/banner.png.
"""
import os, sys
from PIL import Image, ImageDraw, ImageFilter, ImageFont

from logo import logo  # tools/logo.py

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
W, H = 1600, 420


def main(fonts):
    font = lambda name, size: ImageFont.truetype(os.path.join(fonts, name), size)
    # The desktop's wallpaper, from a screenshot, darkened and blurred.
    shot = Image.open(os.path.join(ROOT, "screenshots", "desktop.png")).convert("RGB")
    back = shot.crop((0, 40, shot.width, 40 + shot.width * H // W)).resize((W, H), Image.LANCZOS)
    back = back.filter(ImageFilter.GaussianBlur(18)).point(lambda v: v * 0.55)
    image = back.convert("RGBA")
    shade = Image.new("RGBA", (W, H))
    d = ImageDraw.Draw(shade)
    for x in range(W):  # darker on the left, behind the text
        d.line([(x, 0), (x, H)], fill=(8, 10, 20, int(150 * (1 - x / W))))
    image.alpha_composite(shade)

    image.alpha_composite(logo(260), (90, (H - 260) // 2))
    d = ImageDraw.Draw(image)
    x = 400
    d.text((x, 92), "IronMind", font=font("DejaVuSans-Bold.ttf", 104), fill=(255, 255, 255))
    d.text((x + 4, 222), "An operating system for AI and security work,", font=font("DejaVuSans.ttf", 34), fill=(222, 228, 240))
    d.text((x + 4, 266), "on its own kernel, written in Rust.", font=font("DejaVuSans.ttf", 34), fill=(222, 228, 240))
    d.text((x + 4, 330), "By Youssef A. Mehanna", font=font("DejaVuSans-Bold.ttf", 24), fill=(80, 220, 255))
    # A cyan line along the bottom, like the desktop's top bar.
    d.rectangle([0, H - 4, W, H], fill=(80, 220, 255, 140))

    out = os.path.join(ROOT, "docs", "assets")
    os.makedirs(out, exist_ok=True)
    image.convert("RGB").save(os.path.join(out, "banner.png"), optimize=True)


if __name__ == "__main__":
    main(sys.argv[1])
