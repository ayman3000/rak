import unittest

from shop.cart import CartError, Line
from shop.receipt import WIDTH, render

LINES = [Line("Apple", 2, 50), Line("Bread", 1, 250)]


class ReceiptTests(unittest.TestCase):
    def test_layout(self):
        rows = render(LINES).split("\n")
        self.assertEqual(rows[0], "Receipt")
        self.assertEqual(rows[1], "-" * WIDTH)
        self.assertTrue(rows[2].startswith("2 x Apple "))
        self.assertTrue(rows[2].endswith("1.00"))
        self.assertTrue(rows[3].startswith("1 x Bread "))
        self.assertEqual(rows[4], "-" * WIDTH)
        self.assertTrue(rows[5].startswith("TOTAL "))
        self.assertTrue(rows[5].endswith("3.50"))
        self.assertEqual(len(rows), 6)

    def test_every_row_is_full_width(self):
        for row in render(LINES).split("\n")[1:]:
            self.assertEqual(len(row), WIDTH, row)

    def test_long_names_are_cut(self):
        rows = render([Line("A very long name for a sandwich", 1, 399)]).split("\n")
        self.assertEqual(len(rows[2]), WIDTH)
        self.assertTrue(rows[2].endswith("3.99"))

    def test_empty_cart(self):
        with self.assertRaises(CartError):
            render([])


if __name__ == "__main__":
    unittest.main()
