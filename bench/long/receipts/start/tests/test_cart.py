import unittest

from shop.cart import CartError, Line, cart_total, load_cart

from .helpers import write_cart


class CartTests(unittest.TestCase):
    def test_load(self):
        lines = load_cart(write_cart(self))
        self.assertEqual(lines, [Line("Apple", 2, 50), Line("Bread", 1, 250)])
        self.assertEqual(cart_total(lines), 350)

    def test_bad_quantity(self):
        with self.assertRaises(CartError):
            load_cart(write_cart(self, "item,qty,price\nApple,two,0.50\n"))


if __name__ == "__main__":
    unittest.main()
