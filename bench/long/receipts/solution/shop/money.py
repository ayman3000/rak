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


def format_price(cents: int) -> str:
    """1250 -> '12.50', 5 -> '0.05', -250 -> '-2.50'. A plain number: no currency, no thousands separator."""
    sign = "-" if cents < 0 else ""
    whole, rest = divmod(abs(cents), 100)
    return f"{sign}{whole}.{rest:02d}"


SYMBOLS = {"USD": "$", "EUR": "€", "GBP": "£"}
DEFAULT_CURRENCY = "USD"


class UnknownCurrency(ValueError):
    """A currency code that is not in SYMBOLS."""

    def __init__(self, code: str):
        super().__init__(f"unknown currency {code}")
        self.code = code


def currency_symbol(code: str) -> str:
    """'USD' -> '$'. Codes are upper case; anything not in SYMBOLS raises UnknownCurrency."""
    try:
        return SYMBOLS[code]
    except KeyError:
        raise UnknownCurrency(code) from None


def format_money(cents: int, currency: str = DEFAULT_CURRENCY) -> str:
    """1250, 'EUR' -> '€12.50': format_price with the currency's symbol in front. For receipts; exports and
    totals keep using format_price's plain numbers."""
    return currency_symbol(currency) + format_price(cents)
