"""The cart as CSV for the bookkeeping sheet: plain numbers, no currency."""
from __future__ import annotations

import csv
import io
from typing import Sequence

from .cart import Line, cart_total
from .money import format_price


def to_csv(lines: Sequence[Line]) -> str:
    buf = io.StringIO()
    w = csv.writer(buf, lineterminator="\n")
    w.writerow(["item", "qty", "unit", "total"])
    for line in lines:
        w.writerow([line.name, line.qty, format_price(line.unit_cents), format_price(line.total_cents)])
    w.writerow(["TOTAL", "", "", format_price(cart_total(lines))])
    return buf.getvalue()
