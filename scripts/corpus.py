"""Generate self-contained PDFs with byte offsets computed from the actual streams."""
from pathlib import Path
import zlib

ROOT = Path("target/bench")
CASES = {"text": [0], "scan": [0], "large": [499], "mixed": [0, 1, 2]}


def stream(data, attrs=""):
    return f"<< {attrs} /Length {len(data)} >>\nstream\n".encode() + data + b"\nendstream"


def document(name, sizes, image=None):
    objects = [b"<< /Type /Catalog /Pages 2 0 R >>", None]
    if image is None:
        objects.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
        resource = "/Font << /F 3 0 R >>"
    else:
        objects.append(stream(zlib.compress(image), "/Type /XObject /Subtype /Image "
                              "/Width 1200 /Height 1600 /ColorSpace /DeviceRGB "
                              "/BitsPerComponent 8 /Filter /FlateDecode"))
        resource = "/XObject << /Im 3 0 R >>"
    kids = []
    for i, (w, h) in enumerate(sizes):
        kids.append(f"{len(objects)+1} 0 R")
        objects.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] "
                       f"/Resources << {resource} >> /Contents {len(objects)+2} 0 R >>".encode())
        if image is None:
            lines = "".join(f"(Blink page {i+1} line {j} - Sample text 0123456789) Tj T* "
                            for j in range(1, (h-40)//16))
            content = f"BT /F 11 Tf 16 TL 24 {h-32} Td {lines} ET"
        else:
            content = f"q {w} 0 0 {h} 0 0 cm /Im Do Q"
        objects.append(stream(content.encode()))
    objects[1] = f"<< /Type /Pages /Count {len(kids)} /Kids [{' '.join(kids)}] >>".encode()
    pdf = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, obj in enumerate(objects, 1):
        offsets.append(len(pdf))
        pdf.extend(f"{i} 0 obj\n".encode() + obj + b"\nendobj\n")
    start = len(pdf)
    size = len(objects)+1
    pdf.extend(f"xref\n0 {size}\n0000000000 65535 f\r\n".encode())
    for offset in offsets:
        pdf.extend(f"{offset:010} 00000 n\r\n".encode())
    pdf.extend(f"trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n".encode())
    (ROOT / f"{name}.pdf").write_bytes(pdf)


def generate():
    ROOT.mkdir(parents=True, exist_ok=True)
    document("text", [(600, 800)] * 3)
    document("large", [(600, 800)] * 500)
    document("mixed", [(400, 800), (800, 400), (600, 600)])
    # Full-page RGB raster with deterministic paper texture and dark bars.
    raster = bytearray()
    for y in range(1600):
        for x in range(1200):
            shade = 32 if 80 < x < 1100 and y % 48 < 8 else 240
            v = shade + (x * y + x + y*y) % 16
            raster.extend((v, v-2, v-4))
    document("scan", [(600, 800)], raster)


if __name__ == "__main__":
    generate()
