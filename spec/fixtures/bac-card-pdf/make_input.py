"""Writes input.pdf: a synthetic BAC-style credit card statement (every name, number, merchant and amount is invented).

Standard library only, deterministic output. Layout follows the PDF the bank mails: a summary block on the first page
whose two columns share text lines, then the detail block (previous balance, the card's masked number, one line per
movement, the new balance) that runs onto a second page, which repeats the holder's name and the month on top.
Run: python3 spec/fixtures/bac-card-pdf/make_input.py [--drop-line <folder>]

With `--drop-line`, the last purchase is printed without its amount (as a damaged line would read): the movements no
longer add up to the balance, and the statement's check must say by how much.
"""
import sys
from pathlib import Path

FONT_SIZE = 8
CHAR_WIDTH = 0.6 * FONT_SIZE  # Courier: every glyph is 600/1000 em wide
PAGE_W, PAGE_H = 612, 792
ROWS_PER_PAGE = 8

TOP = [(40, "JANE DOE EXAMPLE"), (40, "APROBACION EN SITIO"), (40, "DICIEMBRE 2026")]
# (left column, right column) on one text line each, as the bank prints them.
SUMMARY = [
    ("RESUMEN DE ESTADO DE CUENTA DE TARJETA DE CRÉDITO", None),
    ("Información de la Cuenta", "Información de Pago"),
    ("N° Cuenta 4111-****-****-1111 Saldo $1,507.20", None),
    ("Producto PLATINUM EJEMPLO", "Pago Mínimo $55.00"),
    ("Límite $5,000.00", "Pago de Contado $1,507.20"),
    ("Disponible $3,492.80", "Fecha Límite de Pago de Contado 22/DIC/2026"),
    ("Fecha de Corte 03/12/2026", "Fecha Límite de Pago 22/DIC/2026"),
    ("Fecha de Corte Anterior 03/11/2026", None),
]
DETAIL_HEAD = [(40, "DETALLE DE CUENTA"), (40, "Fecha N° de Referencia Descripción Monto")]
PREVIOUS = "Saldo Anterior $250.00"
CARD = "************2222"
# (date, reference, merchant, amount as printed): purchases positive, credits with a trailing minus.
ROWS = [
    ("3/NOV/2026", "700000000001", "SUPERMERCADO EJEMPLO CIUDAD", "$84.15"),
    ("3/NOV/2026", "700000000002", "CAFE DE PRUEBA", "$4.50"),
    ("3/NOV/2026", "700000000003", "CAFE DE PRUEBA", "$4.50"),
    ("7/NOV/2026", "700000000004", "PROTECCION ROBO 000000*****0000", "$.45"),
    ("12/NOV/2026", "700000000005", "ELECTRONICA DEMO PANAMÁ", "$1,234.56"),
    ("15/NOV/2026", "7000000000006", "PAGO RECIBIDO...000", "$250.00-"),
    ("18/NOV/2026", "700000000007", "FARMACIA FICTICIA", "$19.99"),
    ("21/NOV/2026", "700000000008", "DEVOLUCION TIENDA MODELO", "$35.00-"),
    ("25/NOV/2026", "700000000009", "GASOLINERA INVENTADA", "$40.00"),
    ("30/NOV/2026", "700000000010", "RESTAURANTE SIMULADO", "$27.10"),
    ("2/DIC/2026", "700000000011", "LUZ DEMO (PS) 00000000", "$61.95"),
    ("3/DIC/2026", "700000000012", "SUPERMERCADO EJEMPLO CIUDAD", "$65.00"),
]
CLOSING = "SALDO $1,507.20"
FOOTER = [(40, "INFORMACIÓN RELEVANTE"), (40, "Tasa de interés por mes 2.00%")]


def escape(text: str) -> bytes:
    raw = text.encode("cp1252")
    return raw.replace(b"\\", b"\\\\").replace(b"(", b"\\(").replace(b")", b"\\)")


def show(x: float, y: float, text: str) -> bytes:
    return b"BT /F1 %d Tf %.2f %.2f Td (" % (FONT_SIZE, x, y) + escape(text) + b") Tj ET\n"


def right(x_end: float, y: float, text: str) -> bytes:
    return show(x_end - CHAR_WIDTH * len(text), y, text)


def movement(y: float, row) -> bytes:
    date, ref, merchant, amount = row
    out = show(40, y, date) + show(100, y, ref) + show(180, y, merchant)
    return out + (right(580, y, amount) if amount else b"")


def first_page(rows) -> bytes:
    out, y = b"", PAGE_H - 50
    for x, text in TOP:
        out += show(x, y, text)
        y -= 12
    y -= 6
    for left, right_text in SUMMARY:
        out += show(40, y, left)
        if right_text:
            out += show(330, y, right_text)
        y -= 12
    out += show(40, 60, "1 de 2")
    y -= 10
    for x, text in DETAIL_HEAD:
        out += show(x, y, text)
        y -= 12
    out += right(580, y, PREVIOUS[len("Saldo Anterior "):]) + show(40, y, "Saldo Anterior")
    y -= 12
    out += show(40, y, CARD)
    y -= 12
    for row in rows:
        out += movement(y, row)
        y -= 12
    return out


def second_page(rows) -> bytes:
    out, y = b"", PAGE_H - 50
    for x, text in TOP:
        out += show(x, y, text)
        y -= 12
    y -= 6
    for row in rows:
        out += movement(y, row)
        y -= 12
    out += show(40, y, "SALDO") + right(580, y, CLOSING[len("SALDO "):])
    y -= 18
    for x, text in FOOTER:
        out += show(x, y, text)
        y -= 12
    return out + show(40, 60, "2 de 2")


def build(rows) -> bytes:
    pages = [first_page(rows[:ROWS_PER_PAGE]), second_page(rows[ROWS_PER_PAGE:])]
    n_pages = len(pages)
    font_id = 3 + 2 * n_pages
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [%s] /Count %d >>"
        % (b" ".join(b"%d 0 R" % (3 + 2 * i) for i in range(n_pages)), n_pages),
    ]
    for i, stream in enumerate(pages):
        objects.append(
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 %d %d] /Resources << /Font << /F1 %d 0 R >> >> "
            b"/Contents %d 0 R >>" % (PAGE_W, PAGE_H, font_id, 4 + 2 * i)
        )
        objects.append(b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"endstream")
    widths = b" ".join([b"600"] * 224)
    objects.append(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding "
        b"/FirstChar 32 /LastChar 255 /Widths [" + widths + b"] >>"
    )
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for number, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % number + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    return bytes(out)


if __name__ == "__main__":
    rows, target = ROWS, Path(__file__).with_name("input.pdf")
    if sys.argv[1:2] == ["--drop-line"]:
        rows = ROWS[:-1] + [ROWS[-1][:3] + ("",)]
        target = Path(sys.argv[2]) / "input.pdf"
    target.write_bytes(build(rows))
    print(f"wrote {target} ({target.stat().st_size} bytes)")
