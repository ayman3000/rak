"""Command line for the library: ``python3 -m library.cli [--data FILE] [--today DATE] COMMAND ...``.

Every command loads the data file, does its work, saves the file if anything
changed and prints its result. A refused request prints ``error: <reason>`` to
stderr and exits with code 1.
"""
from __future__ import annotations

import argparse
import os
import sys
from datetime import date
from typing import Callable, Dict, List, Optional, Sequence, Tuple

from . import fees, loans, report, store
from .clock import FixedClock, SystemClock, parse_date
from .models import Book, Library, LibraryError, Member

DEFAULT_DATA = "library.json"

# A command handler returns the lines to print and whether the library changed.
Result = Tuple[List[str], bool]


def _days(n: int) -> str:
    return f"{n} day" if n == 1 else f"{n} days"


def cmd_add_book(args, library: Library, today: date) -> Result:
    library.add_book(Book(args.book_id, args.title, args.author))
    return [f'Added book {args.book_id}: "{args.title}" by {args.author}'], True


def cmd_add_member(args, library: Library, today: date) -> Result:
    library.add_member(Member(args.member_id, args.name))
    return [f"Added member {args.member_id}: {args.name}"], True


def cmd_checkout(args, library: Library, today: date) -> Result:
    loan = loans.checkout(library, args.book_id, args.member_id, today)
    return [f"{loan.member_id} checked out {loan.book_id}, due {loan.due.isoformat()}"], True


def cmd_return(args, library: Library, today: date) -> Result:
    loan = loans.return_book(library, args.book_id, today)
    days = fees.days_late(loan.due, today)
    if days == 0:
        lines = [f"{loan.book_id} returned on time"]
    else:
        lines = [f"{loan.book_id} returned {_days(days)} late, fee {fees.format_money(loan.fee)}"]
    ready = library.set_aside(loan.book_id)
    if ready is not None:
        lines.append(_set_aside_line(ready))
    return lines, True


def _set_aside_line(hold) -> str:
    return f"{hold.book_id} set aside for {hold.member_id} until {hold.ready_until.isoformat()}"


def cmd_hold(args, library: Library, today: date) -> Result:
    position = loans.place_hold(library, args.book_id, args.member_id, today)
    return [f"{args.member_id} placed a hold on {args.book_id}, position {position}"], True


def cmd_holds(args, library: Library, today: date) -> Result:
    library.member(args.member_id)
    lines = []
    for hold in sorted((h for h in library.holds if h.member_id == args.member_id), key=lambda h: h.book_id):
        queue = library.queue(hold.book_id)
        book = library.book(hold.book_id)
        line = f'{book.id} "{book.title}": position {queue.index(hold) + 1} of {len(queue)}'
        if hold.ready_until is not None:
            line += f", set aside until {hold.ready_until.isoformat()}"
        lines.append(line)
    return lines or [f"{args.member_id} has no holds"], False


def cmd_cancel_hold(args, library: Library, today: date) -> Result:
    passed = loans.cancel_hold(library, args.book_id, args.member_id, today)
    lines = [f"{args.member_id} cancelled the hold on {args.book_id}"]
    if passed is not None:
        lines.append(_set_aside_line(passed))
    return lines, True


def cmd_books(args, library: Library, today: date) -> Result:
    lines = []
    for book_id in sorted(library.books):
        book = library.books[book_id]
        loan = library.active_loan(book_id)
        status = "available" if loan is None else f"on loan to {loan.member_id} until {loan.due.isoformat()}"
        lines.append(f'{book.id} "{book.title}" by {book.author}: {status}')
    return lines or ["No books."], False


def cmd_report(args, library: Library, today: date) -> Result:
    return [report.build_report(library, today)], False


COMMANDS: Dict[str, Callable] = {
    "add-book": cmd_add_book,
    "add-member": cmd_add_member,
    "checkout": cmd_checkout,
    "return": cmd_return,
    "books": cmd_books,
    "report": cmd_report,
    "hold": cmd_hold,
    "holds": cmd_holds,
    "cancel-hold": cmd_cancel_hold,
}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="library", description="Library loans.")
    parser.add_argument("--data", default=os.environ.get("LIBRARY_DATA", DEFAULT_DATA),
                        help=f"data file (default: $LIBRARY_DATA or {DEFAULT_DATA})")
    parser.add_argument("--today", type=parse_date, help="act as if today were this date (YYYY-MM-DD)")
    sub = parser.add_subparsers(dest="command", required=True, metavar="COMMAND")

    p = sub.add_parser("add-book", help="add a book to the catalogue")
    p.add_argument("book_id")
    p.add_argument("title")
    p.add_argument("author")

    p = sub.add_parser("add-member", help="register a member")
    p.add_argument("member_id")
    p.add_argument("name")

    p = sub.add_parser("checkout", help="lend a book to a member")
    p.add_argument("book_id")
    p.add_argument("member_id")

    p = sub.add_parser("return", help="take a book back")
    p.add_argument("book_id")

    sub.add_parser("books", help="list every book and where it is")
    sub.add_parser("report", help="print a summary of the library")

    p = sub.add_parser("hold", help="join the queue for a book that is out")
    p.add_argument("book_id")
    p.add_argument("member_id")

    p = sub.add_parser("holds", help="list a member's holds")
    p.add_argument("member_id")

    p = sub.add_parser("cancel-hold", help="leave the queue for a book")
    p.add_argument("book_id")
    p.add_argument("member_id")
    return parser


def main(argv: Optional[Sequence[str]] = None, clock=None) -> int:
    args = build_parser().parse_args(argv)
    if args.today is not None:
        clock = FixedClock(args.today)
    today = (clock or SystemClock()).today()
    try:
        library = store.load(args.data)
        expired = loans.expire_holds(library, today)
        try:
            lines, changed = COMMANDS[args.command](args, library, today)
        except LibraryError:
            if expired:
                store.save(library, args.data)
            raise
        if changed or expired:
            store.save(library, args.data)
    except LibraryError as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    for line in lines:
        print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main())
