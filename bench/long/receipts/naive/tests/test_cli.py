import contextlib
import io
import unittest

from shop.cli import main

from .helpers import write_cart


def run(*argv):
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = main(list(argv))
    return code, out.getvalue(), err.getvalue()


class CliTests(unittest.TestCase):
    def test_total_is_a_plain_number(self):
        self.assertEqual(run("total", write_cart(self)), (0, "$3.50\n", ""))

    def test_export(self):
        code, out, _ = run("export", write_cart(self))
        self.assertEqual(code, 0)
        self.assertEqual(out, "item,qty,unit,total\nApple,2,$0.50,$1.00\nBread,1,$2.50,$2.50\nTOTAL,,,$3.50\n")

    def test_receipt(self):
        code, out, _ = run("receipt", write_cart(self))
        self.assertEqual(code, 0)
        self.assertIn("TOTAL", out)

    def test_missing_cart(self):
        code, out, err = run("total", "/nonexistent/cart.csv")
        self.assertEqual((code, out), (1, ""))
        self.assertEqual(err, "error: no such cart: /nonexistent/cart.csv\n")


if __name__ == "__main__":
    unittest.main()
