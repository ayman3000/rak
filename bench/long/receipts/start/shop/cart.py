"""A cart: the items being bought, read from a CSV file."""
from __future__ import annotations

import csv
from dataclasses import dataclass
from typing import Iterable, List

from .money import parse_price


class CartError(Exception):
    """A cart that cannot be read or used. The message is shown to the person as is."""


@dataclass(frozen=True)
class Line:
    name: str
    qty: int
    unit_cents: int

    @property
    def total_cents(self) -> int:
        return self.qty * self.unit_cents


def cart_total(lines: Iterable[Line]) -> int:
    return sum(line.total_cents for line in lines)


def load_cart(path: str) -> List[Line]:
    """Reads a cart file (header 'item,qty,price'). Raises CartError for a missing file or a bad line."""
    try:
        with open(path, newline="", encoding="utf-8") as f:
            rows = list(csv.reader(f))
    except FileNotFoundError:
        raise CartError(f"no such cart: {path}")
    if not rows or [c.strip() for c in rows[0]] != ["item", "qty", "price"]:
        raise CartError(f"{path} does not start with the header item,qty,price")
    lines = []
    for number, row in enumerate(rows[1:], start=2):
        if not any(cell.strip() for cell in row):
            continue
        if len(row) != 3:
            raise CartError(f"{path} line {number}: expected 3 fields")
        name, qty, price = (cell.strip() for cell in row)
        if not qty.isdigit() or int(qty) == 0:
            raise CartError(f"{path} line {number}: bad quantity {qty!r}")
        try:
            unit = parse_price(price)
        except ValueError:
            raise CartError(f"{path} line {number}: bad price {price!r}")
        lines.append(Line(name, int(qty), unit))
    return lines
