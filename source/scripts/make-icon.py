"""Generate assets/velocity.ico (original artwork): a round green globe with
golden continents and rim, and a white downward arrow. Pure Python (zlib), no image libraries.

Usage: python -I scripts/make-icon.py
"""
import math
import struct
import zlib
from pathlib import Path

SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
SS = 4  # supersampling factor per axis


def lerp(a, b, t):
    return a + (b - a) * t


def inside_rounded_rect(x, y, x0, y0, x1, y1, r):
    if x < x0 or x > x1 or y < y0 or y > y1:
        return False
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def inside_polygon(x, y, pts):
    inside = False
    j = len(pts) - 1
    for i in range(len(pts)):
        xi, yi = pts[i]
        xj, yj = pts[j]
        if (yi > y) != (yj > y) and x < (xj - xi) * (y - yi) / (yj - yi) + xi:
            inside = not inside
        j = i
    return inside


# Shapes in unit coordinates (0..1).
ARROW = [(0.44, 0.47), (0.56, 0.47), (0.56, 0.66), (0.68, 0.66), (0.50, 0.86), (0.32, 0.66), (0.44, 0.66)]
SEA_LIGHT = (0x35, 0xC4, 0x5E)
SEA_DARK = (0x04, 0x4A, 0x20)
GOLD_LIGHT = (0xFF, 0xE2, 0x7A)
GOLD_DARK = (0xD0, 0x8A, 0x12)
RADIUS = 0.485  # the globe with its rim
RIM_WIDTH = 0.04
EDGE = 0.02  # dark rim that lifts the arrow off the map
RIM = [(math.cos(k * math.pi / 8), math.sin(k * math.pi / 8)) for k in range(16)]

# The continents, roughly, as (longitude, latitude) outlines drawn by hand.
WORLD = [
    [(-166, 66), (-156, 71), (-130, 70), (-110, 73), (-95, 72), (-82, 68), (-94, 60), (-82, 54), (-78, 62), (-65, 59),
     (-56, 52), (-66, 45), (-75, 38), (-81, 26), (-90, 30), (-97, 26), (-95, 18), (-87, 20), (-83, 10), (-79, 8),
     (-92, 14), (-105, 20), (-113, 30), (-123, 38), (-125, 48), (-135, 58), (-152, 59), (-164, 56)],
    [(-55, 60), (-43, 60), (-22, 70), (-18, 80), (-45, 83), (-68, 78), (-55, 70)],
    [(-79, 8), (-72, 12), (-60, 9), (-50, 1), (-35, -6), (-39, -16), (-48, -26), (-58, -36), (-65, -44), (-69, -55),
     (-75, -50), (-71, -30), (-71, -18), (-81, -6), (-78, 2)],
    [(-17, 21), (-9, 32), (-5, 36), (10, 37), (20, 31), (33, 31), (43, 12), (51, 12), (40, -4), (40, -16), (33, -26),
     (26, -34), (18, -34), (12, -18), (13, -6), (8, 4), (-8, 4), (-17, 14)],
    [(-9, 37), (-9, 43), (-1, 44), (-4, 48), (8, 54), (10, 58), (5, 60), (14, 67), (27, 71), (42, 66), (60, 69),
     (75, 73), (104, 78), (135, 72), (160, 70), (180, 68), (178, 63), (163, 60), (157, 51), (154, 59), (138, 54),
     (131, 43), (127, 35), (120, 39), (122, 30), (115, 22), (107, 20), (109, 12), (103, 9), (103, 1), (98, 9),
     (95, 16), (88, 22), (80, 15), (77, 8), (73, 18), (67, 25), (57, 26), (60, 22), (45, 13), (35, 29), (36, 37),
     (27, 37), (23, 37), (15, 45), (18, 40), (12, 44), (3, 43), (-1, 37)],
    [(-6, 50), (1, 51), (-2, 58), (-6, 57)],
    [(114, -22), (122, -17), (131, -11), (137, -15), (142, -11), (153, -26), (149, -38), (138, -35), (130, -32), (115, -34)],
    [(130, 32), (136, 34), (141, 37), (145, 44), (140, 42), (137, 37)],
    [(96, 5), (105, -5), (115, -8), (118, 4), (110, 2), (104, -2)],
    [(131, -1), (141, -3), (150, -10), (140, -8)],
    [(44, -16), (50, -15), (47, -25), (43, -23)],
    [(167, -46), (174, -41), (178, -38), (172, -44)],
]
CENTER_LON, CENTER_LAT = math.radians(-18), math.radians(18)
LANDS = [(min(x for x, _ in w), min(y for _, y in w), max(x for x, _ in w), max(y for _, y in w), w) for w in WORLD]


def lon_lat(x, y):
    """The place on Earth seen at (x, y) of the unit disc (orthographic view, y up)."""
    z = math.sqrt(max(0.0, 1 - x * x - y * y))
    lat = math.asin(max(-1.0, min(1.0, z * math.sin(CENTER_LAT) + y * math.cos(CENTER_LAT))))
    lon = CENTER_LON + math.atan2(x, z * math.cos(CENTER_LAT) - y * math.sin(CENTER_LAT))
    return math.degrees(lon), math.degrees(lat)


def is_land(lon, lat):
    return any(x0 <= lon <= x1 and y0 <= lat <= y1 and inside_polygon(lon, lat, w) for x0, y0, x1, y1, w in LANDS)


def blend(a, b, t):
    t = max(0.0, min(1.0, t))
    return tuple(lerp(p, q, t) / 255 for p, q in zip(a, b)) + (1,)


def pixel(u, v):
    """Return (r, g, b, a) in 0..1 for unit coords."""
    dx, dy = u - 0.5, v - 0.5
    d = math.hypot(dx, dy)
    if d > RADIUS:
        return (0, 0, 0, 0)
    if d > RADIUS - RIM_WIDTH:  # golden rim, lit from the top left
        return blend(GOLD_LIGHT, GOLD_DARK, 0.5 + (dx + dy) / (2 * RADIUS) * 0.7)
    if inside_polygon(u, v, ARROW):
        return (1, 1, 1, 1)
    if any(inside_polygon(u + x * EDGE, v + y * EDGE, ARROW) for x, y in RIM):
        return tuple(c / 255 for c in SEA_DARK) + (1,)
    shade = math.hypot(u - 0.36, v - 0.30) / 0.72  # light from the top left
    r = RADIUS - RIM_WIDTH
    lon, lat = lon_lat(dx / r, -dy / r)
    if is_land(lon, lat):
        return blend(GOLD_LIGHT, GOLD_DARK, shade * 0.9)
    return blend(SEA_LIGHT, SEA_DARK, shade)


def render(size):
    rows = []
    ss = 3 if size >= 128 else SS
    n = ss * ss
    for y in range(size):
        row = bytearray([0])  # PNG filter type 0
        for x in range(size):
            acc = [0.0, 0.0, 0.0, 0.0]
            for sy in range(ss):
                for sx in range(ss):
                    r, g, b, a = pixel((x + (sx + 0.5) / ss) / size, (y + (sy + 0.5) / ss) / size)
                    acc[0] += r * a
                    acc[1] += g * a
                    acc[2] += b * a
                    acc[3] += a
            a = acc[3] / n
            if a > 0:
                rgb = [int(round(c / acc[3] * 255)) for c in acc[:3]]
            else:
                rgb = [0, 0, 0]
            row += bytes(rgb + [int(round(a * 255))])
        rows.append(bytes(row))
    return png(size, size, b"".join(rows))


def png(w, h, raw):
    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def ico(images):
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, data = b"", b""
    for size, blob in images:
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset + len(data))
        data += blob
    return header + entries + data


def main():
    root = Path(__file__).resolve().parent.parent
    out = root / "assets" / "velocity.ico"
    out.parent.mkdir(exist_ok=True)
    images = [(s, render(s)) for s in SIZES]
    out.write_bytes(ico(images))
    (root / "assets" / "velocity-256.png").write_bytes(images[-1][1])
    icons = root / "extension" / "icons"
    icons.mkdir(exist_ok=True)
    for size in (16, 32, 48, 128):
        (icons / f"icon-{size}.png").write_bytes(render(size))
    print(f"wrote {out} ({out.stat().st_size} bytes, sizes {SIZES})")


if __name__ == "__main__":
    main()
