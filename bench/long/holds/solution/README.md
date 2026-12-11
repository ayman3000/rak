# library

A small app for a neighbourhood library: a catalogue of books, a list of members,
and who has borrowed what. Everything is kept in one JSON file. Python 3, standard
library only.

## Usage

    python3 -m library.cli [--data FILE] [--today YYYY-MM-DD] COMMAND ...

`--data` names the data file (default: `$LIBRARY_DATA`, or `library.json` in the
current folder). The file is created on the first change. `--today` makes the app
act as if it were that date, which is handy for testing due dates and fees.

A refused request prints `error: <reason>` to stderr and exits with code 1.

### add-book

    $ python3 -m library.cli add-book B1 "Dune" "Frank Herbert"
    Added book B1: "Dune" by Frank Herbert

### add-member

    $ python3 -m library.cli add-member M1 "Ana Lima"
    Added member M1: Ana Lima

### checkout

    $ python3 -m library.cli --today 2026-03-01 checkout B1 M1
    M1 checked out B1, due 2026-03-15

Loans last 14 days. A member may have at most 3 books out, and may not borrow
while one of their books is overdue.

### return

    $ python3 -m library.cli --today 2026-03-18 return B1
    B1 returned 3 days late, fee 0.75

A book returned on or before its due date prints `B1 returned on time`.
Late fees are 0.25 per day late, at most 10.00 per loan.

### books

    $ python3 -m library.cli books
    B1 "Dune" by Frank Herbert: on loan to M1 until 2026-03-15
    B2 "Emma" by Jane Austen: available

### report

    $ python3 -m library.cli --today 2026-03-20 report
    Library report for 2026-03-20
    Books: 2 (1 on loan, 1 available)
    Members: 1
    On loan:
      B1 "Dune" -> M1 Ana Lima, due 2026-03-15
    Overdue:
      B1 "Dune" -> M1, 5 days late, fee so far 1.25
    Fees collected: 0.00

### hold

    $ python3 -m library.cli --today 2026-03-05 hold B1 M2
    M2 placed a hold on B1, position 1

A member can hold a book that is out; holds form a queue in the order placed.
When the book comes back it is set aside for the first member in the queue for
3 days (`return` prints `B1 set aside for M2 until 2026-03-21`). If they don't
collect it by then it passes to the next member, or becomes available. A book
returned late while someone is waiting for it costs 0.50 per day (still at most
10.00).

### holds

    $ python3 -m library.cli holds M2
    B1 "Dune": position 1 of 2, set aside until 2026-03-21

### cancel-hold

    $ python3 -m library.cli cancel-hold B1 M2
    M2 cancelled the hold on B1
    B1 set aside for M3 until 2026-03-23

## Tests

    python3 -m unittest discover -s tests -t .
