import unittest

from shop.money import format_price, parse_price


class FormatPriceTests(unittest.TestCase):
    def test_whole_and_cents(self):
        self.assertEqual(format_price(1250), "$12.50")

    def test_small_amounts(self):
        self.assertEqual(format_price(5), "$0.05")
        self.assertEqual(format_price(0), "$0.00")

    def test_negative(self):
        self.assertEqual(format_price(-250), "$-2.50")

    def test_no_thousands_separator(self):
        self.assertEqual(format_price(123456), "$1234.56")


class ParsePriceTests(unittest.TestCase):
    def test_forms(self):
        self.assertEqual(parse_price("12"), 1200)
        self.assertEqual(parse_price("12.5"), 1250)
        self.assertEqual(parse_price("12.50"), 1250)

    def test_rejects_garbage(self):
        for text in ("", "abc", "1.234", "1,50"):
            with self.assertRaises(ValueError):
                parse_price(text)


if __name__ == "__main__":
    unittest.main()
