#!/usr/bin/env python3
"""Generate the anonymised test fixtures used by the integration tests.

Everything in here is synthetic: no real names, addresses, shipment numbers or
barcodes are used. Run with `python3 scripts/generate_fixtures.py` to recreate
the files in `tests/fixtures/`. Only the Python standard library is needed.
"""

from __future__ import annotations

import struct
import zlib
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "tests" / "fixtures"


def esc(text: str) -> str:
    return text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def text(x: float, y: float, size: float, value: str) -> str:
    return f"BT /F1 {size} Tf 1 0 0 1 {x} {y} Tm ({esc(value)}) Tj ET\n"


def pdf_page_content(shipment: str, recipient: str) -> bytes:
    """A4 landscape page: receipt on the left, shipping label on the right."""
    commands = [
        "q 0.96 0.96 0.96 rg 35 35 390 525 re f Q\n",
        "0 0 0 rg\n",
        text(55, 520, 13, "Sendungsbeleg / Quittung"),
        text(55, 480, 9, f"Sendung: {shipment}"),
        text(55, 450, 9, "Dieser Abschnitt bleibt beim Absender."),
        text(55, 420, 9, "Keine echten Daten - Testmuster."),
    ]
    for i in range(12):
        commands.append(text(55, 380 - i * 22, 8, f"Belegzeile {i + 1}: Mustertext"))

    # The label itself: white block, DHL wordmark, address, barcode.
    commands.append("q 1 1 1 rg 470 25 340 545 re f Q\n")
    commands.append("0 0 0 rg\n")
    commands.append(text(488, 530, 20, "DHL"))
    commands.append(text(548, 530, 11, "PAKET"))
    commands.append(text(488, 495, 10, "Paket bis 5 kg"))
    commands.append(text(488, 460, 12, recipient))
    commands.append(text(488, 435, 10, "Musterstrasse 1"))
    commands.append(text(488, 410, 10, "12345 Musterstadt"))
    commands.append(text(488, 375, 9, f"Sendungsnummer: {shipment}"))
    commands.append(text(488, 345, 9, "Leitcode/Routingcode"))
    # Simulated 1D barcode: vertical bars, clipped to a fixed box.
    commands.append("q 490 80 300 230 re W n 0 0 0 rg\n")
    for i in range(70):
        width = 2 if i % 3 else 4
        commands.append(f"{490 + i * 4.3:.2f} 80 {width} 230 re f\n")
    commands.append("Q\n")
    commands.append(text(490, 55, 8, "TESTLABEL - NICHT VERWENDEN"))
    return "".join(commands).encode("ascii")


def make_pdf(path: Path) -> None:
    pages = [
        pdf_page_content("00000000000001", "Max Mustermann"),
        pdf_page_content("00000000000002", "Erika Musterfrau"),
    ]
    objects: list[bytes] = []

    def add(obj: bytes) -> int:
        objects.append(obj)
        return len(objects)

    font_id = add(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
    )
    pages_id = len(objects) + 1 + 2 * len(pages)  # placeholder, fixed below
    page_ids: list[int] = []
    content_ids: list[int] = []
    for content in pages:
        content_ids.append(add(f"<< /Length {len(content)} >>\nstream\n".encode() + content + b"endstream"))
    pages_id = add(b"")  # reserve id
    for content_id in content_ids:
        page_ids.append(
            add(
                f"<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 841.89 595.28] "
                f"/Resources << /Font << /F1 {font_id} 0 R >> >> /Contents {content_id} 0 R >>".encode()
            )
        )
    kids = " ".join(f"{pid} 0 R" for pid in page_ids)
    objects[pages_id - 1] = (
        f"<< /Type /Pages /Kids [{kids}] /Count {len(page_ids)} >>".encode()
    )
    catalog_id = add(f"<< /Type /Catalog /Pages {pages_id} 0 R >>".encode())

    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = [0]
    for index, obj in enumerate(objects, start=1):
        offsets.append(len(out))
        out += f"{index} 0 obj\n".encode() + obj + b"\nendobj\n"
    xref_at = len(out)
    out += f"xref\n0 {len(objects) + 1}\n".encode()
    out += b"0000000000 65535 f \n"
    for offset in offsets[1:]:
        out += f"{offset:010d} 00000 n \n".encode()
    out += (
        f"trailer\n<< /Size {len(objects) + 1} /Root {catalog_id} 0 R >>\n"
        f"startxref\n{xref_at}\n%%EOF\n"
    ).encode()
    path.write_bytes(out)


def rotated_top_label_content() -> bytes:
    """A4 portrait page, label rotated 90° CCW in the upper half, receipt below."""
    commands = [
        "0 0 0 rg\n",
        # Cut line between label and receipt (thin, isolated line).
        "0.6 w 20 420 m 575 420 l S\n",
        # Label text runs upward in PDF coordinates (90° CCW on the rendered page).
        text_rotated(42, 440, 18, "2 kg Paket"),
        text_rotated(70, 440, 11, "DHL Online Frankierung"),
        text_rotated(100, 440, 10, "Max Mustermann"),
        text_rotated(130, 440, 10, "Musterstrasse 1"),
        text_rotated(160, 440, 10, "12345 Musterstadt"),
        text_rotated(200, 440, 9, "Sendungsnummer: 00000000000003"),
        text_rotated(240, 440, 9, "Leitcode/Routingcode"),
    ]
    # Dense barcode-like bars in the upper half.
    for i in range(45):
        commands.append(f"{300 + i * 5} 460 3 330 re f\n")
    # Receipt in the lower half, normal horizontal text.
    commands.append(text(40, 380, 12, "Sendungsinformation - fuer Ihre Unterlagen"))
    for i in range(14):
        commands.append(text(40, 350 - i * 20, 8, f"Belegzeile {i + 1}: Mustertext"))
    return "".join(commands).encode("ascii")


def text_rotated(x: float, y: float, size: float, value: str) -> str:
    """Text rotated 90° CCW: glyphs advance along +y."""
    return (
        f"BT /F1 {size} Tf 0 1 -1 0 {x} {y} Tm ({esc(value)}) Tj ET\n"
    )


def make_rotated_pdf(path: Path) -> None:
    content = rotated_top_label_content()
    objects: list[bytes] = []

    def add(obj: bytes) -> int:
        objects.append(obj)
        return len(objects)

    font_id = add(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
    )
    content_id = add(
        f"<< /Length {len(content)} >>\nstream\n".encode() + content + b"endstream"
    )
    pages_id = add(b"")
    page_id = add(
        f"<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 595.28 841.89] "
        f"/Resources << /Font << /F1 {font_id} 0 R >> >> /Contents {content_id} 0 R >>".encode()
    )
    objects[pages_id - 1] = f"<< /Type /Pages /Kids [{page_id} 0 R] /Count 1 >>".encode()
    catalog_id = add(f"<< /Type /Catalog /Pages {pages_id} 0 R >>".encode())

    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = [0]
    for index, obj in enumerate(objects, start=1):
        offsets.append(len(out))
        out += f"{index} 0 obj\n".encode() + obj + b"\nendobj\n"
    xref_at = len(out)
    out += f"xref\n0 {len(objects) + 1}\n".encode()
    out += b"0000000000 65535 f \n"
    for offset in offsets[1:]:
        out += f"{offset:010d} 00000 n \n".encode()
    out += (
        f"trailer\n<< /Size {len(objects) + 1} /Root {catalog_id} 0 R >>\n"
        f"startxref\n{xref_at}\n%%EOF\n"
    ).encode()
    path.write_bytes(out)


def png_chunk(kind: bytes, data: bytes) -> bytes:
    return (
        struct.pack(">I", len(data))
        + kind
        + data
        + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    )


def make_png(path: Path, width: int = 1754, height: int = 1240) -> None:
    """Landscape image with a receipt on the left and a label on the right."""
    rows = bytearray()
    for y in range(height):
        rows.append(0)  # PNG filter: none
        for x in range(width):
            dark = False
            if 60 <= x <= 820 and 100 <= y <= 1140:
                # Receipt: horizontal text-like lines.
                dark = 100 <= y <= 1000 and (y - 100) % 38 < 12 and x % 9 < 6
            if 900 <= x <= 1700 and 70 <= y <= 1170:
                # Label: address lines on top, barcode bars at the bottom.
                if 100 <= y <= 620:
                    dark = (y - 100) % 46 < 14 and x % 11 < 7
                if 700 <= y <= 1120:
                    dark = (x - 900) % 9 < 6
            rows.append(0 if dark else 255)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0)  # grayscale
    png = (
        b"\x89PNG\r\n\x1a\n"
        + png_chunk(b"IHDR", ihdr)
        + png_chunk(b"IDAT", zlib.compress(bytes(rows), 9))
        + png_chunk(b"IEND", b"")
    )
    path.write_bytes(png)


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    make_pdf(OUT / "multi_page_label.pdf")
    make_rotated_pdf(OUT / "rotated_top_label.pdf")
    make_png(OUT / "right_side_label.png")
    for file in sorted(OUT.glob("*")):
        print(f"{file.name}: {file.stat().st_size} bytes")
