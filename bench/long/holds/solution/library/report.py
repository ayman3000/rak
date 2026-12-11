"""The plain-text summary printed by ``library report``."""
from __future__ import annotations

from datetime import date
from decimal import Decimal
from typing import List

from . import fees, loans
from .models import Library


def _days(n: int) -> str:
    return f"{n} day" if n == 1 else f"{n} days"


def build_report(library: Library, today: date) -> str:
    """The whole report as one string, without a trailing newline."""
    lines: List[str] = [f"Library report for {today.isoformat()}"]

    out = library.active_loans()
    total = len(library.books)
    lines.append(f"Books: {total} ({len(out)} on loan, {total - len(out)} available)")
    lines.append(f"Members: {len(library.members)}")

    lines.append("On loan:")
    for loan in sorted(out, key=lambda loan: loan.book_id):
        book = library.book(loan.book_id)
        member = library.member(loan.member_id)
        lines.append(f'  {book.id} "{book.title}" -> {member.id} {member.name}, due {loan.due.isoformat()}')
    if not out:
        lines.append("  (none)")

    lines.append("Overdue:")
    late = loans.overdue_loans(library, today)
    for loan in late:
        book = library.book(loan.book_id)
        days = fees.days_late(loan.due, today)
        so_far = fees.format_money(fees.late_fee(days))
        lines.append(f'  {book.id} "{book.title}" -> {loan.member_id}, {_days(days)} late, fee so far {so_far}')
    if not late:
        lines.append("  (none)")

    held = sorted({hold.book_id for hold in library.holds})
    if held:
        lines.append("Holds:")
        for book_id in held:
            book = library.book(book_id)
            line = f'  {book.id} "{book.title}": {len(library.queue(book_id))} waiting'
            ready = library.set_aside(book_id)
            if ready is not None:
                line += f", set aside for {ready.member_id} until {ready.ready_until.isoformat()}"
            lines.append(line)

    collected = sum((loan.fee for loan in library.loans if not loan.active), Decimal("0.00"))
    lines.append(f"Fees collected: {fees.format_money(collected)}")
    return "\n".join(lines)
