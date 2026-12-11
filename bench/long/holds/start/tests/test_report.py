import unittest
from datetime import date

from library import loans, report

from .helpers import DAY, sample_library


class ReportTests(unittest.TestCase):
    def test_empty_library(self):
        text = report.build_report(sample_library(), DAY)
        self.assertEqual(text, "\n".join([
            "Library report for 2026-03-01",
            "Books: 3 (0 on loan, 3 available)",
            "Members: 2",
            "On loan:",
            "  (none)",
            "Overdue:",
            "  (none)",
            "Fees collected: 0.00",
        ]))

    def test_loans_overdue_and_fees(self):
        library = sample_library()
        loans.checkout(library, "B1", "M1", DAY)
        loans.checkout(library, "B2", "M2", DAY)
        loans.return_book(library, "B2", date(2026, 3, 17))
        text = report.build_report(library, date(2026, 3, 17))
        self.assertEqual(text, "\n".join([
            "Library report for 2026-03-17",
            "Books: 3 (1 on loan, 2 available)",
            "Members: 2",
            "On loan:",
            '  B1 "Dune" -> M1 Ana Lima, due 2026-03-15',
            "Overdue:",
            '  B1 "Dune" -> M1, 2 days late, fee so far 0.50',
            "Fees collected: 0.50",
        ]))


if __name__ == "__main__":
    unittest.main()
