import unittest

from shop.cart import Line
from shop.money import UnknownCurrency, format_money, format_price
from shop.receipt import render

LINES = [Line("Apple", 2, 50), Line("Bread", 1, 250)]


class CurrencyTests(unittest.TestCase):
    def test_format_money(self):
        self.assertEqual(format_money(1250), "$12.50")
        self.assertEqual(format_money(1250, "EUR"), "€12.50")
        self.assertEqual(format_money(1250, "GBP"), "£12.50")

    def test_format_price_stays_plain(self):
        self.assertEqual(format_price(1250), "12.50")

    def test_receipt_symbols(self):
        rows = render(LINES, "GBP").split("\n")
        self.assertEqual(rows[2], "2 x Apple                  £1.00")
        self.assertEqual(rows[5], "TOTAL                      £3.50")
        self.assertTrue(render(LINES).split("\n")[5].endswith("$3.50"))

    def test_unknown_currency(self):
        with self.assertRaises(UnknownCurrency):
            render(LINES, "XYZ")


if __name__ == "__main__":
    unittest.main()
