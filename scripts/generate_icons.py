import os
import subprocess
import tempfile
import shutil
from PIL import Image, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ICONS_DIR = os.path.join(ROOT, "src-tauri", "icons")
os.makedirs(ICONS_DIR, exist_ok=True)


def render_svg_with_qlmanage(svg_path: str, out_png: str, size: int) -> bool:
    try:
        with tempfile.TemporaryDirectory() as tmpdir:
            subprocess.run(
                ["qlmanage", "-t", "-s", str(size), "-o", tmpdir, svg_path],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            generated = os.path.join(tmpdir, os.path.basename(svg_path) + ".png")
            if os.path.exists(generated):
                shutil.copyfile(generated, out_png)
                return True
    except Exception:
        pass
    return False


def draw_two_arrows_png(out_png: str, size: int, tray: bool = False):
    scale = 4
    S = size * scale
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)

    def pt(x, y):
        return (x / 1024.0 * S, y / 1024.0 * S)

    if not tray:
        # Squircle backdrop
        pad = int(74 / 1024.0 * S)
        radius = int(206 / 1024.0 * S)
        draw.rounded_rectangle([pad, pad, S - pad, S - pad], radius=radius, fill=(244, 247, 252, 255))
        draw.rounded_rectangle([pad, pad, S - pad, S - pad], radius=radius, outline=(210, 220, 235, 255), width=max(2, scale * 2))
        # Subtle rings
        cx = S / 2
        for r, alpha in [(320, 22), (226, 32)]:
            rr = r / 1024.0 * S
            draw.ellipse([cx - rr, cx - rr, cx + rr, cx + rr], outline=(0, 122, 255, alpha), width=max(1, scale))

        # Upper right arrow (Apple Blue)
        w = 64 / 1024.0 * S
        draw.rounded_rectangle([pt(234, 382), pt(760, 446)], radius=w / 2, fill=(10, 132, 255, 255))
        draw.line([pt(615, 248), pt(768, 414)], fill=(10, 132, 255, 255), width=int(w), joint="curve")
        # Lower left arrow (Graphite)
        draw.rounded_rectangle([pt(264, 578), pt(790, 642)], radius=w / 2, fill=(28, 28, 30, 255))
        draw.line([pt(409, 776), pt(256, 610)], fill=(28, 28, 30, 255), width=int(w), joint="curve")
    else:
        w = 78 / 1024.0 * S
        draw.rounded_rectangle([pt(140, 340), pt(840, 418)], radius=w / 2, fill=(0, 0, 0, 255))
        draw.line([pt(640, 175), pt(845, 379)], fill=(0, 0, 0, 255), width=int(w), joint="curve")
        draw.rounded_rectangle([pt(184, 606), pt(884, 684)], radius=w / 2, fill=(0, 0, 0, 255))
        draw.line([pt(384, 849), pt(179, 645)], fill=(0, 0, 0, 255), width=int(w), joint="curve")

    img = img.resize((size, size), Image.Resampling.LANCZOS)
    img.save(out_png, "PNG")


def ensure_square_rgba(path: str, size: int):
    im = Image.open(path).convert("RGBA")
    if im.size != (size, size):
        im = im.resize((size, size), Image.Resampling.LANCZOS)
    im.save(path, "PNG")


def main():
    logo_svg = os.path.join(ROOT, "assets", "brand", "logo.svg")
    tray_svg = os.path.join(ROOT, "assets", "brand", "tray-icon.svg")

    master_png = os.path.join(ICONS_DIR, "icon.png")
    if not render_svg_with_qlmanage(logo_svg, master_png, 1024):
        draw_two_arrows_png(master_png, 1024, tray=False)
    else:
        ensure_square_rgba(master_png, 1024)

    tray_png = os.path.join(ICONS_DIR, "tray-icon.png")
    tray_hi_png = os.path.join(ICONS_DIR, "_tray_hi.png")
    if render_svg_with_qlmanage(tray_svg, tray_hi_png, 512):
        im = Image.open(tray_hi_png).convert("RGBA")
        # Crop to bounding box if qlmanage left padding, or resize cleanly
        bbox = im.getbbox()
        if bbox:
            # Verify it fills most of canvas; if small, render via PIL
            bw = bbox[2] - bbox[0]
            if bw < im.width * 0.4:
                draw_two_arrows_png(tray_png, 44, tray=True)
            else:
                im.resize((44, 44), Image.Resampling.LANCZOS).save(tray_png, "PNG")
        else:
            draw_two_arrows_png(tray_png, 44, tray=True)
        if os.path.exists(tray_hi_png):
            os.remove(tray_hi_png)
    else:
        draw_two_arrows_png(tray_png, 44, tray=True)

    # Generate standard Tauri PNG sizes
    base = Image.open(master_png).convert("RGBA")
    for fname, sz in [("32x32.png", 32), ("128x128.png", 128), ("128x128@2x.png", 256)]:
        base.resize((sz, sz), Image.Resampling.LANCZOS).save(os.path.join(ICONS_DIR, fname), "PNG")

    # Generate Windows .ico for Tauri bundle completeness
    base.save(os.path.join(ICONS_DIR, "icon.ico"), format="ICO", sizes=[(16, 16), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])

    # Generate macOS .icns via iconutil
    with tempfile.TemporaryDirectory() as tmpdir:
        iconset = os.path.join(tmpdir, "QuickSharePlus.iconset")
        os.makedirs(iconset, exist_ok=True)
        for sz, names in [
            (16, ["icon_16x16.png"]),
            (32, ["icon_16x16@2x.png", "icon_32x32.png"]),
            (64, ["icon_32x32@2x.png"]),
            (128, ["icon_128x128.png"]),
            (256, ["icon_128x128@2x.png", "icon_256x256.png"]),
            (512, ["icon_256x256@2x.png", "icon_512x512.png"]),
            (1024, ["icon_512x512@2x.png"]),
        ]:
            resized = base.resize((sz, sz), Image.Resampling.LANCZOS)
            for name in names:
                resized.save(os.path.join(iconset, name), "PNG")

        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", os.path.join(ICONS_DIR, "icon.icns")], check=True)

    print("Generated icons in", ICONS_DIR)


if __name__ == "__main__":
    main()
