#!/usr/bin/env python3
"""Generate lightweight animated GIF assets for the GitHub README and profile.

Only needs Python 3 stdlib + ImageMagick (`convert`). Frames are written as PPM
into a temporary directory, then assembled and optimized into looping GIFs.
Run from the repository root: python3 scripts/make-animated-assets.py
"""

import math
import os
import shutil
import subprocess
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSETS = os.path.join(ROOT, "assets")


def write_ppm(path, width, height, pixel_fn):
    """Write a 24-bit P6 PPM; pixel_fn(x, y) -> (r, g, b) with 0..255 ints."""
    with open(path, "wb") as f:
        f.write(f"P6\n{width} {height}\n255\n".encode("ascii"))
        row = bytearray()
        for y in range(height):
            row.clear()
            for x in range(width):
                r, g, b = pixel_fn(x, y)
                row.extend((max(0, min(255, int(r))),
                            max(0, min(255, int(g))),
                            max(0, min(255, int(b)))))
            f.write(row)


def assemble_gif(frames, out_path, delay_cs=7, colors=96):
    subprocess.run(
        ["convert", "-delay", str(delay_cs), "-loop", "0"]
        + frames
        + [out_path],
        check=True,
    )
    print(f"  -> {os.path.relpath(out_path, ROOT)} "
          f"({os.path.getsize(out_path) // 1024} KB, {len(frames)} frames)")


def shimmer_banner(base_jpg, out_gif, size, frames=20, tint=(255, 220, 245)):
    """Animated diagonal glass light sweep + soft breathing glow over a base image."""
    w, h = size
    tmp = tempfile.mkdtemp(prefix="ym-shimmer-")
    try:
        base = os.path.join(tmp, "base.png")
        src = base_jpg if os.path.isabs(base_jpg) else os.path.join(ASSETS, base_jpg)
        subprocess.run(["convert", src, "-resize", f"{w}x{h}!", base], check=True)
        gif_frames = []
        for i in range(frames):
            phase = i / frames
            center = -450 + phase * (w + 950)
            tr, tg, tb = tint

            def sweep(x, y, center=center):
                u = (x + 0.32 * y) - center
                return 34.0 * math.exp(-(u / 130.0) ** 2)

            mask = os.path.join(tmp, f"m_{i:02d}.ppm")
            write_ppm(mask, w, h,
                      lambda x, y, s=sweep: (s(x, y), s(x, y), s(x, y)))

            frame = os.path.join(tmp, f"f_{i:02d}.gif")
            subprocess.run(
                ["convert", base, mask, "-compose", "Screen", "-composite",
                 "+dither", "-colors", "96", frame],
                check=True,
            )
            gif_frames.append(frame)
        assemble_gif(gif_frames, os.path.join(ASSETS, out_gif), delay_cs=7)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def lerp_color(t):
    """Neon pink -> violet -> electric blue gradient."""
    stops = [(255, 71, 120), (168, 85, 247), (72, 169, 255), (254, 212, 43)]
    t = max(0.0, min(0.9999, t)) * (len(stops) - 1)
    i = int(t)
    f = t - i
    a, b = stops[i], stops[i + 1]
    return tuple(a[k] * (1 - f) + b[k] * f for k in range(3))


def waveform(out_gif, w=720, h=64, bars=36, frames=20):
    """Pulsing neon audio equalizer wave (README / profile separator)."""
    tmp = tempfile.mkdtemp(prefix="ym-wave-")
    try:
        gif_frames = []
        for i in range(frames):
            phase = i / frames
            bar_w = w // bars
            gap = max(3, bar_w // 3)

            def pixel(x, y, phase=phase):
                idx = x // bar_w
                local_x = x % bar_w
                if idx >= bars or local_x < gap or local_x >= bar_w - gap:
                    return (6, 7, 10)
                cx = (idx + 0.5) / bars
                amp = (0.32
                       + 0.34 * (0.5 + 0.5 * math.sin(2 * math.pi * (cx * 2.5 - phase)))
                       + 0.20 * (0.5 + 0.5 * math.sin(2 * math.pi * (cx * 6 + phase * 2))))
                half = amp * (h / 2 - 6)
                dy = abs(y - h / 2)
                r, g, b = lerp_color(cx)
                if dy <= half:
                    edge = min(1.0, (half - dy) / 3 + 0.5)
                    return (r * edge + 6 * (1 - edge),
                            g * edge + 7 * (1 - edge),
                            b * edge + 10 * (1 - edge))
                glow = 0.16 * math.exp(-((dy - half) / 7.0) ** 2)
                return (r * glow + 6, g * glow + 7, b * glow + 10)

            path = os.path.join(tmp, f"f_{i:02d}.ppm")
            write_ppm(path, w, h, pixel)
            frame = os.path.join(tmp, f"f_{i:02d}.gif")
            subprocess.run(["convert", path, "+dither", "-colors", "64", frame], check=True)
            gif_frames.append(frame)
        assemble_gif(gif_frames, os.path.join(ASSETS, out_gif), delay_cs=5, colors=64)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def orb(out_gif, size=200, frames=24):
    """Rotating chromatic Liquid Glass ring with a glowing play button."""
    tmp = tempfile.mkdtemp(prefix="ym-orb-")
    try:
        gif_frames = []
        c = size / 2
        for i in range(frames):
            phase = i / frames
            angle = 2 * math.pi * phase
            pulse = 0.5 + 0.5 * math.sin(2 * math.pi * phase)
            nx = math.cos(angle)
            ny = math.sin(angle)

            def pixel(x, y):
                dx, dy = x - c, y - c
                dist = math.hypot(dx, dy)
                ux, uy = (dx / dist if dist else 1.0), (dy / dist if dist else 0.0)
                dot = ux * nx + uy * ny

                r, g, b = 6.0, 7.0, 10.0
                # Outer chromatic ring with rotating highlight
                ring = math.exp(-((dist - 86.0) / 8.5) ** 2)
                if ring > 0.002:
                    cr, cg, cb = lerp_color((dot + 1) / 2)
                    spec = 0.35 + 0.65 * max(0.0, dot) ** 3
                    r += cr * ring * (0.55 + 0.45 * spec)
                    g += cg * ring * (0.55 + 0.45 * spec)
                    b += cb * ring * (0.55 + 0.45 * spec)
                # Frosted inner glass disc
                disc = max(0.0, 1.0 - (dist / 78.0) ** 4)
                r += 30 * disc
                g += 24 * disc
                b += 46 * disc
                # Glow behind the play triangle
                glow = math.exp(-((dist - 26.0) / 28.0) ** 2) * (0.4 + 0.35 * pulse)
                r += 255 * glow
                g += 71 * glow
                b += 120 * glow
                # Play triangle: |x| bound relative to y
                tx, ty = dx, dy
                if -24 <= ty <= 24 and -16 <= tx <= 16:
                    bound = (ty + 24) / 48.0 * 16.0
                    if -16 <= tx <= bound:
                        r, g, b = 250, 232, 240
                return (r, g, b)

            path = os.path.join(tmp, f"f_{i:02d}.ppm")
            write_ppm(path, size, size, pixel)
            frame = os.path.join(tmp, f"f_{i:02d}.gif")
            subprocess.run(["convert", path, "+dither", "-colors", "96", frame], check=True)
            gif_frames.append(frame)
        assemble_gif(gif_frames, os.path.join(ASSETS, out_gif), delay_cs=5, colors=96)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def release_banner(out_gif, version="1.0.7", subtitle="исправленная логика"):
    """Animated release banner with crisp Cyrillic title over the glass artwork."""
    tmp = tempfile.mkdtemp(prefix="ym-release-")
    try:
        base = os.path.join(tmp, "labeled.png")
        font = "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"
        font_reg = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
        # Glow layer (blurred separately so the artwork stays sharp)
        glow = os.path.join(tmp, "glow.png")
        subprocess.run(
            ["convert", "-size", "1200x400", "xc:none",
             "-font", font, "-pointsize", "56", "-gravity", "center",
             "-fill", "rgba(255,71,120,0.8)", "-annotate", "+0-24", "ЗВУКОЛЁТ",
             "-blur", "0x10", glow],
            check=True,
        )
        subprocess.run(
            ["convert", os.path.join(ASSETS, "banner.jpg"),
             "-resize", "1200x400!", glow, "-compose", "Screen", "-composite",
             "-font", font, "-pointsize", "56", "-gravity", "center",
             "-fill", "white", "-annotate", "+0-24", "ЗВУКОЛЁТ",
             "-font", font_reg, "-pointsize", "24", "-gravity", "center",
             "-fill", "#ff8fb0", "-annotate", "+0+38", f"v{version}  ·  {subtitle}",
             "-font", font_reg, "-pointsize", "16", "-gravity", "center",
             "-fill", "#c9d4e8", "-annotate", "+0+74", "Rust + Liquid Glass  ·  Android",
             base],
            check=True,
        )
        shimmer_banner(base, out_gif, (1200, 400), frames=14, tint=(255, 220, 245))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    print("Generating animated GitHub assets...")
    shimmer_banner("banner.jpg", "banner.gif", (960, 320))
    shimmer_banner("profile-banner.jpg", "profile-banner.gif", (960, 240),
                   tint=(255, 200, 230))
    waveform("waveform.gif")
    orb("orb.gif")
    release_banner("release-v1.0.7.gif", "1.0.7", "исправленная логика")
    print("Done.")
