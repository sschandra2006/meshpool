#!/usr/bin/env python3
"""Generate a clean custom MeshPool multi-size .ico file (pure stdlib, zero deps)."""

from __future__ import annotations

import math
import struct
import zlib
from pathlib import Path


def png_chunk(chunk_type: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(chunk_type + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + chunk_type + data + struct.pack(">I", crc)


def render_icon_png(size: int) -> bytes:
    # Dark navy rounded square with glowing cyan triangle mesh + central node
    cx = cy = (size - 1) / 2.0
    r_outer = size * 0.44
    pts = [
        (cx, cy - size * 0.24),
        (cx - size * 0.23, cy + size * 0.17),
        (cx + size * 0.23, cy + size * 0.17),
    ]

    def dist_to_seg(px: float, py: float, a: tuple[float, float], b: tuple[float, float]) -> float:
        vx, vy = b[0] - a[0], b[1] - a[1]
        wx, wy = px - a[0], py - a[1]
        l2 = vx * vx + vy * vy
        t = 0.0 if l2 == 0 else max(0.0, min(1.0, (wx * vx + wy * vy) / l2))
        proj_x, proj_y = a[0] + t * vx, a[1] + t * vy
        return math.hypot(px - proj_x, py - proj_y)

    raw = bytearray()
    for y in range(size):
        raw.append(0)
        for x in range(size):
            # Rounded square signed mask
            dx = max(abs(x - cx) - size * 0.28, 0.0)
            dy = max(abs(y - cy) - size * 0.28, 0.0)
            d_box = math.hypot(dx, dy)
            if d_box > size * 0.16:
                raw.extend((0, 0, 0, 0))
                continue
            r, g, b, a = 11, 20, 38, 255
            # Subtle border ring
            if d_box > size * 0.13:
                r, g, b = 36, 95, 145
            # Mesh edges
            edges = [(pts[0], pts[1]), (pts[1], pts[2]), (pts[2], pts[0])]
            d_edge = min(dist_to_seg(x, y, p1, p2) for p1, p2 in edges)
            if d_edge < max(1.1, size * 0.045):
                r, g, b = 56, 189, 248
            # Glowing node dots
            for nx, ny in pts:
                dn = math.hypot(x - nx, y - ny)
                if dn < max(1.8, size * 0.10):
                    r, g, b = 52, 211, 153
            # Center hub dot
            if math.hypot(x - cx, y - (cy + size * 0.04)) < max(1.5, size * 0.075):
                r, g, b = 226, 245, 255
            raw.extend((r, g, b, a))

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), 9)
    return b"\x89PNG\r\n\x1a\n" + png_chunk(b"IHDR", ihdr) + png_chunk(b"IDAT", idat) + png_chunk(b"IEND", b"")


def write_ico(out_path: Path, sizes: list[int]) -> None:
    images = [render_icon_png(s) for s in sizes]
    header = struct.pack("<HHH", 0, 1, len(images))
    entries = bytearray()
    offset = 6 + 16 * len(images)
    for s, png in zip(sizes, images):
        w = 0 if s >= 256 else s
        entries.extend(struct.pack("<BBBBHHII", w, w, 0, 0, 1, 32, len(png), offset))
        offset += len(png)
    out_path.write_bytes(header + bytes(entries) + b"".join(images))


def main() -> int:
    out = Path(__file__).resolve().parent / "meshpool.ico"
    write_ico(out, [16, 32, 48, 64])
    print(f"[gen-icon] wrote {out} ({out.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
