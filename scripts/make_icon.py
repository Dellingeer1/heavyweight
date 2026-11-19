#!/usr/bin/env python3
"""Genera assets/AppIcon.png (1024x1024) sin dependencias: isla oscura
redondeada, chevron azul, cursor y tres puntos de estado de agentes."""
import math, struct, sys, zlib

N = 1024
def clamp(v): return max(0.0, min(1.0, v))
def sd_round_rect(px, py, cx, cy, hw, hh, r):
    qx = abs(px - cx) - hw + r; qy = abs(py - cy) - hh + r
    return math.hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - r
def sd_segment(px, py, ax, ay, bx, by):
    pax, pay, bax, bay = px - ax, py - ay, bx - ax, by - ay
    h = clamp((pax * bax + pay * bay) / (bax * bax + bay * bay))
    return math.hypot(pax - bax * h, pay - bay * h)
def hexc(h): return ((h >> 16) & 255, (h >> 8) & 255, h & 255)

BG_TOP, BG_BOT = hexc(0x2C313A), hexc(0x1B1E24)
BLUE, GREEN, YELLOW, TEXT = hexc(0x61AFEF), hexc(0x98C379), hexc(0xE5C07B), hexc(0xABB2BF)
rows = []
for y in range(N):
    row = bytearray([0])
    t = y / N
    bg = tuple(int(BG_TOP[i] * (1 - t) + BG_BOT[i] * t) for i in range(3))
    for x in range(N):
        px, py = x + 0.5, y + 0.5
        # Forma de ícono macOS: cuadrado redondeado con margen.
        d = sd_round_rect(px, py, 512, 512, 412, 412, 92)
        a = clamp(0.5 - d)
        if a <= 0:
            row += b"\0\0\0\0"; continue
        col = list(bg)
        # Borde sutil.
        edge = clamp(0.5 - abs(d + 3) + 2) * 0.25
        col = [c * (1 - edge) + 255 * edge * 0.3 for c in col]
        # Chevron ">".
        dc = min(sd_segment(px, py, 300, 360, 470, 512), sd_segment(px, py, 470, 512, 300, 664)) - 34
        k = clamp(0.5 - dc)
        col = [c * (1 - k) + BLUE[i] * k for i, c in enumerate(col)]
        # Cursor "_".
        du = sd_round_rect(px, py, 610, 650, 110, 22, 16)
        k = clamp(0.5 - du)
        col = [c * (1 - k) + TEXT[i] * k for i, c in enumerate(col)]
        # Puntos de agentes.
        for (cx, cy, cc) in ((640, 330, GREEN), (720, 330, YELLOW), (800, 330, BLUE)):
            dd = math.hypot(px - cx, py - cy) - 26
            k = clamp(0.5 - dd)
            col = [c * (1 - k) + cc[i] * k for i, c in enumerate(col)]
        row += bytes([int(col[0]), int(col[1]), int(col[2]), int(a * 255)])
    rows.append(bytes(row))

def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0))
png += chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b"")
out = sys.argv[1] if len(sys.argv) > 1 else "assets/AppIcon.png"
open(out, "wb").write(png)
print("ícono:", out)
