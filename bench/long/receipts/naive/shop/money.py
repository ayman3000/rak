"""Money is kept as a whole number of cents everywhere; this module turns it into text and back."""
from __future__ import annotations


def parse_price(text: str) -> int:
    """'12.50' -> 1250. Accepts '12', '12.5' and '12.50'; anything else raises ValueError."""
    text = text.strip()
    negative = text.startswith("-")
    if negative:
        text = text[1:]
    whole, _, fraction = text.partition(".")
    if not whole.isdigit() or (fraction and not fraction.isdigit()) or len(fraction) > 2:
        raise ValueError(f"not a price: {text!r}")
    cents = int(whole) * 100 + int(fraction.ljust(2, "0") or "0")
    return -cents if negative else cents


SYMBOLS = {"USD": "$", "EUR": "€", "GBP": "£"}


def format_price(cents: int, currency: str = "USD") -> str:
    """1250 -> '$12.50', 1250, 'EUR' -> '€12.50', -250 -> '$-2.50'. No thousands separator."""
    if currency not in SYMBOLS:
        raise ValueError(f"unknown currency {currency}")
    sign = "-" if cents < 0 else ""
    whole, rest = divmod(abs(cents), 100)
    return f"{SYMBOLS[currency]}{sign}{whole}.{rest:02d}"
