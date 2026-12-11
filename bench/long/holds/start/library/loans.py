"""The lending rules: who may borrow what, for how long, and what a late return costs."""
from __future__ import annotations

from datetime import date, timedelta
from typing import List

from . import fees
from .models import Library, LibraryError, Loan

LOAN_DAYS = 14
MAX_LOANS = 3


def is_available(library: Library, book_id: str) -> bool:
    """True when the book exists and nobody has it."""
    library.book(book_id)
    return library.active_loan(book_id) is None


def checkout(library: Library, book_id: str, member_id: str, today: date) -> Loan:
    """Lend a book to a member for LOAN_DAYS days.

    A member may have at most MAX_LOANS books out and may not borrow while any of
    their books is overdue.
    """
    book = library.book(book_id)
    member = library.member(member_id)
    if library.active_loan(book.id) is not None:
        raise LibraryError(f"{book.id} is already on loan")
    current = library.loans_of(member.id)
    if len(current) >= MAX_LOANS:
        raise LibraryError(f"{member.id} already has {MAX_LOANS} books on loan")
    if any(loan.is_overdue(today) for loan in current):
        raise LibraryError(f"{member.id} has overdue books")
    loan = Loan(book.id, member.id, checked_out=today, due=today + timedelta(days=LOAN_DAYS))
    library.loans.append(loan)
    return loan


def return_book(library: Library, book_id: str, today: date) -> Loan:
    """Take a book back and charge the late fee, if any. Returns the closed loan."""
    library.book(book_id)
    loan = library.active_loan(book_id)
    if loan is None:
        raise LibraryError(f"{book_id} is not on loan")
    loan.returned = today
    loan.fee = fees.late_fee(fees.days_late(loan.due, today))
    return loan


def overdue_loans(library: Library, today: date) -> List[Loan]:
    """Loans still out past their due date, oldest due date first."""
    late = [loan for loan in library.active_loans() if loan.is_overdue(today)]
    return sorted(late, key=lambda loan: (loan.due, loan.book_id))
