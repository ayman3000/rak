"""The lending rules: who may borrow what, for how long, and what a late return costs."""
from __future__ import annotations

from datetime import date, timedelta
from typing import List, Optional

from . import fees
from .models import Hold, Library, LibraryError, Loan

LOAN_DAYS = 14
MAX_LOANS = 3
HOLD_DAYS = 3  # how long a returned book waits for the member at the front of the queue


def is_available(library: Library, book_id: str) -> bool:
    """True when the book exists, nobody has it and it is not set aside."""
    library.book(book_id)
    return library.active_loan(book_id) is None and library.set_aside(book_id) is None


def checkout(library: Library, book_id: str, member_id: str, today: date) -> Loan:
    """Lend a book to a member for LOAN_DAYS days.

    A member may have at most MAX_LOANS books out and may not borrow while any of
    their books is overdue.
    """
    book = library.book(book_id)
    member = library.member(member_id)
    if library.active_loan(book.id) is not None:
        raise LibraryError(f"{book.id} is already on loan")
    ready = library.set_aside(book.id)
    if ready is not None and ready.member_id != member.id:
        raise LibraryError(f"{book.id} is set aside for {ready.member_id}")
    current = library.loans_of(member.id)
    if len(current) >= MAX_LOANS:
        raise LibraryError(f"{member.id} already has {MAX_LOANS} books on loan")
    if any(loan.is_overdue(today) for loan in current):
        raise LibraryError(f"{member.id} has overdue books")
    loan = Loan(book.id, member.id, checked_out=today, due=today + timedelta(days=LOAN_DAYS))
    library.loans.append(loan)
    if ready is not None:
        library.holds.remove(ready)
    return loan


def return_book(library: Library, book_id: str, today: date) -> Loan:
    """Take a book back and charge the late fee, if any. Returns the closed loan."""
    library.book(book_id)
    loan = library.active_loan(book_id)
    if loan is None:
        raise LibraryError(f"{book_id} is not on loan")
    waiting = library.queue(book_id)
    rate = fees.HOLD_DAILY_RATE if waiting else fees.DAILY_RATE
    loan.returned = today
    loan.fee = fees.late_fee(fees.days_late(loan.due, today), rate=rate)
    if waiting:
        waiting[0].ready_until = today + timedelta(days=HOLD_DAYS)
    return loan


def place_hold(library: Library, book_id: str, member_id: str, today: date) -> int:
    """Queue a member for a book that is out or set aside. Returns their position."""
    book = library.book(book_id)
    member = library.member(member_id)
    loan = library.active_loan(book.id)
    if loan is not None and loan.member_id == member.id:
        raise LibraryError(f"{member.id} already has {book.id} on loan")
    if library.hold_of(book.id, member.id) is not None:
        raise LibraryError(f"{member.id} already has a hold on {book.id}")
    if is_available(library, book.id):
        raise LibraryError(f"{book.id} is available, check it out instead")
    library.holds.append(Hold(book.id, member.id, placed=today))
    return len(library.queue(book.id))


def _pass_on(library: Library, book_id: str, today: date) -> Optional[Hold]:
    """Set the book aside for whoever is now first in the queue, if anyone."""
    waiting = library.queue(book_id)
    if not waiting:
        return None
    waiting[0].ready_until = today + timedelta(days=HOLD_DAYS)
    return waiting[0]


def cancel_hold(library: Library, book_id: str, member_id: str, today: date) -> Optional[Hold]:
    """Remove a member's hold. Returns the hold the book was passed on to, if it was set aside."""
    library.book(book_id)
    library.member(member_id)
    hold = library.hold_of(book_id, member_id)
    if hold is None:
        raise LibraryError(f"{member_id} has no hold on {book_id}")
    library.holds.remove(hold)
    if hold.ready_until is not None:
        return _pass_on(library, book_id, today)
    return None


def expire_holds(library: Library, today: date) -> bool:
    """Drop set-aside holds nobody collected in time and pass the books on. True if anything changed."""
    changed = False
    for hold in list(library.holds):
        if hold.ready_until is not None and today > hold.ready_until:
            library.holds.remove(hold)
            _pass_on(library, hold.book_id, today)
            changed = True
    return changed


def overdue_loans(library: Library, today: date) -> List[Loan]:
    """Loans still out past their due date, oldest due date first."""
    late = [loan for loan in library.active_loans() if loan.is_overdue(today)]
    return sorted(late, key=lambda loan: (loan.due, loan.book_id))
