"""The printed receipt: one line per item and a total, 32 characters wide."""
from __future__ import annotations

from typing import List, Sequence

from .cart import CartError, Line, cart_total
from .money import DEFAULT_CURRENCY, currency_symbol, format_money

WIDTH = 32
PRICE_WIDTH = 8
RULE = "-" * WIDTH


def _row(label: str, price: str) -> str:
    room = WIDTH - PRICE_WIDTH
    if len(label) > room - 1:
        label = label[:room - 1]
    return label.ljust(room) + price.rjust(PRICE_WIDTH)


def render(lines: Sequence[Line], currency: str = DEFAULT_CURRENCY) -> str:
    """The receipt as text, without a final newline, prices shown in `currency` ('USD', 'EUR' or 'GBP').
    An empty cart raises CartError, an unknown currency UnknownCurrency."""
    currency_symbol(currency)  # refuse an unknown currency up front
    if not lines:
        raise CartError("the cart is empty")
    out: List[str] = ["Receipt", RULE]
    for line in lines:
        out.append(_row(f"{line.qty} x {line.name}", format_money(line.total_cents, currency)))
    out.append(RULE)
    out.append(_row("TOTAL", format_money(cart_total(lines), currency)))
    return "\n".join(out)
