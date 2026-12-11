import unittest
from datetime import date, timedelta
from decimal import Decimal

from library import loans
from library.models import Book, LibraryError

from .helpers import DAY, sample_library


class CheckoutTests(unittest.TestCase):
    def setUp(self):
        self.library = sample_library()

    def test_checkout_sets_due_date(self):
        loan = loans.checkout(self.library, "B1", "M1", DAY)
        self.assertEqual(loan.due, date(2026, 3, 15))
        self.assertFalse(loans.is_available(self.library, "B1"))

    def test_book_already_on_loan(self):
        loans.checkout(self.library, "B1", "M1", DAY)
        with self.assertRaisesRegex(LibraryError, "B1 is already on loan"):
            loans.checkout(self.library, "B1", "M2", DAY)

    def test_unknown_book_and_member(self):
        with self.assertRaisesRegex(LibraryError, "no such book: B9"):
            loans.checkout(self.library, "B9", "M1", DAY)
        with self.assertRaisesRegex(LibraryError, "no such member: M9"):
            loans.checkout(self.library, "B1", "M9", DAY)

    def test_loan_limit(self):
        self.library.add_book(Book("B4", "Beloved", "Toni Morrison"))
        for book_id in ("B1", "B2", "B3"):
            loans.checkout(self.library, book_id, "M1", DAY)
        with self.assertRaisesRegex(LibraryError, "M1 already has 3 books on loan"):
            loans.checkout(self.library, "B4", "M1", DAY)

    def test_no_borrowing_while_overdue(self):
        loans.checkout(self.library, "B1", "M1", DAY)
        with self.assertRaisesRegex(LibraryError, "M1 has overdue books"):
            loans.checkout(self.library, "B2", "M1", DAY + timedelta(days=20))


class ReturnTests(unittest.TestCase):
    def setUp(self):
        self.library = sample_library()
        loans.checkout(self.library, "B1", "M1", DAY)

    def test_return_on_time(self):
        loan = loans.return_book(self.library, "B1", date(2026, 3, 15))
        self.assertEqual(loan.fee, Decimal("0.00"))
        self.assertTrue(loans.is_available(self.library, "B1"))

    def test_return_late_charges_fee(self):
        loan = loans.return_book(self.library, "B1", date(2026, 3, 18))
        self.assertEqual(loan.fee, Decimal("0.75"))

    def test_return_book_not_on_loan(self):
        with self.assertRaisesRegex(LibraryError, "B2 is not on loan"):
            loans.return_book(self.library, "B2", DAY)

    def test_overdue_list(self):
        loans.checkout(self.library, "B2", "M2", DAY + timedelta(days=1))
        late = loans.overdue_loans(self.library, date(2026, 3, 20))
        self.assertEqual([loan.book_id for loan in late], ["B1", "B2"])


if __name__ == "__main__":
    unittest.main()
