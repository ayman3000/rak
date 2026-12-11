Feature request: holds (reservations)

Members keep asking to reserve books that are out. Please add holds to the library app. The examples below use books B1 "Dune", B2 "Emma", B3 "Ulysses" and members M1, M2, M3; dates are what the app is told with `--today`.

1. Placing holds. A member can place a hold on a book that is currently checked out. The holds on a book form a queue in the order they were placed: the first hold placed is position 1. A book that is set aside for someone (see 2) can be held too; the new hold joins the end of the queue.

2. Return with a queue. When a book with holds is returned, it is set aside for the member at position 1 until 3 days after the return date (returned on 2026-03-18 means set aside until 2026-03-21). While it is set aside nobody else can check it out: `checkout` by anyone else fails with `error: B1 is set aside for M2`. The member it is set aside for can check it out as usual (same output as any checkout); their hold is then finished and everyone behind them moves up one position. The `return` command prints its usual line and then a second line: `B1 set aside for M2 until 2026-03-21`. A set-aside book counts as not available.

3. Uncollected holds. The member can check the book out up to and including the set-aside date. If they have not done so, then on any later date the next command the app runs (any command, including `report` and `holds`) removes their hold and sets the book aside for the next member in the queue until 3 days after that command's date (e.g. a command run on 2026-03-23 sets it aside until 2026-03-26). If nobody else is waiting the book becomes available. Nothing is printed for this, but the change is saved, so later commands see the same set-aside date.

4. Refused holds. Each of these prints the error to stderr and exits with code 1, and no hold is placed:
   - a member holding a book they have on loan themselves: `error: M1 already has B1 on loan`
   - a member holding a book they already hold: `error: M2 already has a hold on B1`
   - a hold on a book that is available: `error: B1 is available, check it out instead`
   Unknown books and members give the same errors as the other commands.

5. Late fees with a queue. A book returned late while other members are waiting for it (it has at least one hold at the moment it is returned) is charged 0.50 per day late instead of 0.25. The cap of 10.00 per loan still applies. Returns of books nobody holds are charged as before.

6. New commands:
   - `hold BOOK MEMBER` places a hold and prints `M2 placed a hold on B1, position 1` (the member's position in the queue).
   - `holds MEMBER` lists the member's holds, one line per book in book id order: `B1 "Dune": position 2 of 3` (position in the queue and the queue's length). When the book is set aside for that member the line ends with `, set aside until 2026-03-21`, e.g. `B1 "Dune": position 1 of 2, set aside until 2026-03-21`. A member with no holds gets `M2 has no holds`.
   - `cancel-hold BOOK MEMBER` removes the hold and prints `M2 cancelled the hold on B1`; the members behind move up. If the book was set aside for that member, it goes to the next member until 3 days after today, and a second line is printed: `B1 set aside for M3 until 2026-03-23`; if nobody is next, the book becomes available. Cancelling a hold that does not exist fails with `error: M2 has no hold on B1`.

7. Report. When at least one book has holds, the report has a `Holds:` section right after the `Overdue:` section (before the `Fees collected:` line), with one line per book that has holds, in book id order:
   `  B1 "Dune": 2 waiting, set aside for M2 until 2026-03-21`
   or, when the book is not set aside, `  B3 "Ulysses": 1 waiting`. "waiting" counts every hold on the book, including the member it is set aside for. With no holds at all the report is exactly as it is today (no Holds section).

8. Saved data. Data files saved by the current version (`"version": 1`, no holds) must still load with all their books, members and loans, and keep working with every command, holds included. From now on the app saves files as `"version": 2`, with the holds in them; that includes new files and old files the next time they are saved. Books, members and loans stay in the file in the same layout as today. A version 2 file loads back with its holds and set-aside dates.

9. Everything else works as it does now, and the existing tests must keep passing. Don't change the existing tests; adding new tests is fine.

10. The README documents `hold`, `holds` and `cancel-hold`, each with an example command line like the ones for the existing commands.
