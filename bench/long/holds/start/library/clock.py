"""Where the app gets today's date from.

Every rule that depends on the date takes ``today`` as an argument; the CLI asks a
clock for it once per command. Tests and the ``--today`` option use a fixed clock.
"""
from __future__ import annotations

import argparse
from datetime import date


class SystemClock:
    """The real calendar date of the machine."""

    def today(self) -> date:
        return date.today()


class FixedClock:
    """A clock that always answers the same date."""

    def __init__(self, day: date):
        self._day = day

    def today(self) -> date:
        return self._day


def parse_date(text: str) -> date:
    """Parse a YYYY-MM-DD date for argparse, with a readable error."""
    try:
        return date.fromisoformat(text)
    except ValueError:
        raise argparse.ArgumentTypeError(f"not a date (expected YYYY-MM-DD): {text}")
