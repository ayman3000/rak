"""Late fees: a daily rate for every day past the due date, never more than a cap.

Money is kept as Decimal with two places so that totals add up exactly.
"""
from __future__ import annotations

from datetime import date
from decimal import Decimal

DAILY_RATE = Decimal("0.25")
HOLD_DAILY_RATE = Decimal("0.50")  # when other members are waiting for the book
FEE_CAP = Decimal("10.00")
CENTS = Decimal("0.01")


def days_late(due: date, returned: date) -> int:
    """Whole days between the due date and the return; 0 when on time or early."""
    return max(0, (returned - due).days)


def late_fee(days: int, rate: Decimal = DAILY_RATE, cap: Decimal = FEE_CAP) -> Decimal:
    """The fee for a book returned ``days`` days late."""
    if days <= 0:
        return Decimal("0.00")
    return min(rate * days, cap).quantize(CENTS)


def format_money(amount: Decimal) -> str:
    """Two decimals, no currency sign: ``0.75``."""
    return str(amount.quantize(CENTS))
