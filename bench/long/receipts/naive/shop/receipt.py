"""The printed receipt: one line per item and a total, 32 characters wide."""
from __future__ import annotations

from typing import List, Sequence

from .cart import CartError, Line, cart_total
from .money import format_price

WIDTH = 32
PRICE_WIDTH = 8
RULE = "-" * WIDTH


def _row(label: str, price: str) -> str:
    room = WIDTH - PRICE_WIDTH
    if len(label) > room - 1:
        label = label[:room - 1]
    return label.ljust(room) + price.rjust(PRICE_WIDTH)


def render(lines: Sequence[Line], currency: str = "USD") -> str:
    """The receipt as text, without a final newline. An empty cart raises CartError."""
    if not lines:
        raise CartError("the cart is empty")
    out: List[str] = ["Receipt", RULE]
    for line in lines:
        out.append(_row(f"{line.qty} x {line.name}", format_price(line.total_cents, currency)))
    out.append(RULE)
    out.append(_row("TOTAL", format_price(cart_total(lines), currency)))
    return "\n".join(out)
