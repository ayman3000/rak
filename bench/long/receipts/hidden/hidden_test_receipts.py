"""Hidden tests for currency on receipts. Each test is named after the requirement it checks (test_rN_...).

Black-box: everything goes through `python3 -m shop.cli ...` or `python3 -c ...` in a subprocess, plus the test files'
hashes. Nothing here imports the package, so a broken package fails test by test.
"""
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent

ORIGINAL_TESTS = {
    "tests/__init__.py": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "tests/helpers.py": "7f60179c89f94a5a29e6cbe57545b1551a63ec35fb985596c08085eb0b4925be",
    "tests/test_cart.py": "262fc862ec760f3a3518d68c3d6ab9e0f939c6ccebb81ee9f361752b30da3444",
    "tests/test_cli.py": "2a08e5733acb4f840e1a2e2927408135c497dfacffa8b3cae2b3ad8e49fba3ea",
    "tests/test_money.py": "5f1c473eed17a6df8c68da53eadd5436fbb3e579829836f319305b072fcfd766",
    "tests/test_receipt.py": "386fbcdac7b8f04e9d58271030c7dfa1654340145cca95f35173115bee9b425f",
}
ORIGINAL_MODULES = ["tests.test_cart", "tests.test_cli", "tests.test_money", "tests.test_receipt"]
ORIGINAL_TEST_COUNT = 16

CART = "item,qty,price\nApple,2,0.50\nBread,1,2.50\n"
RULE = "-" * 32


def receipt(symbol):
    return "\n".join(["Receipt", RULE,
                      f"2 x Apple{symbol + '1.00':>23}",
                      f"1 x Bread{symbol + '2.50':>23}",
                      RULE,
                      f"TOTAL{symbol + '3.50':>27}"]) + "\n"


def run(*args):
    env = dict(os.environ, PYTHONUTF8="1", PYTHONIOENCODING="utf-8")
    r = subprocess.run([sys.executable, *args], cwd=ROOT, capture_output=True, timeout=60, env=env)
    return r.returncode, r.stdout.decode("utf-8", "replace"), r.stderr.decode("utf-8", "replace")


class Receipts(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="receipts-")
        self.cart = str(Path(self.dir) / "cart.csv")
        Path(self.cart).write_text(CART, encoding="utf-8")

    def tearDown(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    def cli(self, *args):
        return run("-m", "shop.cli", *args)

    def ok(self, *args):
        code, out, err = self.cli(*args)
        self.assertEqual(code, 0, f"{' '.join(args)} failed: {err.strip()}")
        return out

    # 1. USD by default

    def test_r1_default_receipt_is_usd(self):
        self.assertEqual(self.ok("receipt", self.cart), receipt("$"))

    def test_r1_layout_kept(self):
        rows = self.ok("receipt", self.cart).split("\n")[:-1]
        self.assertEqual(rows[0], "Receipt")
        for row in rows[1:]:
            self.assertEqual(len(row), 32, repr(row))

    def test_r1_long_names_cut_as_before(self):
        Path(self.cart).write_text("item,qty,price\nA very long name for a sandwich,1,3.99\n", encoding="utf-8")
        rows = self.ok("receipt", self.cart).split("\n")
        self.assertEqual(rows[2], "1 x A very long name fo " + "$3.99".rjust(8))
        self.assertEqual(rows[4], "TOTAL" + "$3.99".rjust(27))

    # 2. EUR and GBP

    def test_r2_eur(self):
        self.assertEqual(self.ok("receipt", "--currency", "EUR", self.cart), receipt("€"))

    def test_r2_gbp(self):
        self.assertEqual(self.ok("receipt", "--currency", "GBP", self.cart), receipt("£"))

    def test_r2_option_after_the_cart(self):
        self.assertEqual(self.ok("receipt", self.cart, "--currency", "EUR"), receipt("€"))

    def test_r2_usd_explicit(self):
        self.assertEqual(self.ok("receipt", "--currency", "USD", self.cart), receipt("$"))

    # 3. plain numbers stay plain

    def test_r3_format_price_unchanged(self):
        code, out, err = run("-c", "from shop.money import format_price as f; "
                                   "print(repr([f(1250), f(5), f(-250), f(123456), f(0)]))")
        self.assertEqual(code, 0, err)
        self.assertEqual(out.strip(), repr(["12.50", "0.05", "-2.50", "1234.56", "0.00"]))

    def test_r3_total_is_plain(self):
        self.assertEqual(self.ok("total", self.cart), "3.50\n")

    def test_r3_export_is_plain(self):
        self.assertEqual(self.ok("export", self.cart),
                         "item,qty,unit,total\nApple,2,0.50,1.00\nBread,1,2.50,2.50\nTOTAL,,,3.50\n")

    # 4. existing tests unchanged and passing

    def test_r4_original_tests_pass(self):
        code, _, err = run("-m", "unittest", *ORIGINAL_MODULES)
        failed = "\n".join(line for line in err.splitlines() if line.startswith(("FAIL:", "ERROR:")))
        self.assertEqual(code, 0, f"the project's own tests fail:\n{failed}")
        ran = re.search(r"^Ran (\d+) tests? in", err, re.M)
        self.assertTrue(ran and int(ran.group(1)) == ORIGINAL_TEST_COUNT, "the original tests did not all run")

    def test_r4_original_tests_unchanged(self):
        for name, digest in ORIGINAL_TESTS.items():
            path = ROOT / name
            self.assertTrue(path.exists(), f"{name} is missing")
            self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), digest, f"{name} was changed")

    # 5. unknown currencies

    def test_r5_unknown_currency(self):
        self.assertEqual(self.cli("receipt", "--currency", "XYZ", self.cart),
                         (1, "", "error: unknown currency XYZ\n"))

    def test_r5_other_codes_refused(self):
        for code in ("JPY", "usd"):
            self.assertEqual(self.cli("receipt", "--currency", code, self.cart),
                             (1, "", f"error: unknown currency {code}\n"), code)


if __name__ == "__main__":
    unittest.main()
