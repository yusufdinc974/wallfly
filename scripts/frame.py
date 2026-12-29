"""Pulls one frame out of a recorded tour as a PNG, and fails if it is blank.

python scripts/frame.py frames.rgb 30 out.png
"""
import struct
import sys
import zlib

W, H = 1280, 720
path, number, out = sys.argv[1], int(sys.argv[2]), sys.argv[3]
with open(path, "rb") as f:
    f.seek(W * H * 3 * number)
    px = f.read(W * H * 3)
if len(px) != W * H * 3:
    sys.exit(f"frame {number} is not in {path}: the window size or length is off")


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


rows = b"".join(b"\0" + px[y * W * 3 : (y + 1) * W * 3] for y in range(H))
with open(out, "wb") as f:
    f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0)))
    f.write(chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b""))
kinds = len({px[i : i + 3] for i in range(0, len(px), 3 * 97)})
print(f"{kinds} different colours")
if kinds < 300:
    sys.exit("almost blank: the wall was not drawn")
