import unittest
from datetime import date
from decimal import Decimal

from library import fees


class FeeTests(unittest.TestCase):
    def test_on_time_is_free(self):
        self.assertEqual(fees.days_late(date(2026, 3, 15), date(2026, 3, 15)), 0)
        self.assertEqual(fees.late_fee(0), Decimal("0.00"))

    def test_early_return_is_not_negative(self):
        self.assertEqual(fees.days_late(date(2026, 3, 15), date(2026, 3, 10)), 0)

    def test_daily_rate(self):
        self.assertEqual(fees.late_fee(3), Decimal("0.75"))

    def test_cap(self):
        self.assertEqual(fees.late_fee(100), Decimal("10.00"))


if __name__ == "__main__":
    unittest.main()
