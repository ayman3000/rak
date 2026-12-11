import io
import json
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

from library import cli


class CliTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.data = str(Path(self.folder.name) / "library.json")

    def tearDown(self):
        self.folder.cleanup()

    def run_cli(self, *argv, today="2026-03-01"):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = cli.main(["--data", self.data, "--today", today, *argv])
        return code, out.getvalue(), err.getvalue()

    def setup_library(self):
        self.run_cli("add-book", "B1", "Dune", "Frank Herbert")
        self.run_cli("add-book", "B2", "Emma", "Jane Austen")
        self.run_cli("add-member", "M1", "Ana Lima")

    def test_add_book_and_member(self):
        self.assertEqual(self.run_cli("add-book", "B1", "Dune", "Frank Herbert"),
                         (0, 'Added book B1: "Dune" by Frank Herbert\n', ""))
        self.assertEqual(self.run_cli("add-member", "M1", "Ana Lima"), (0, "Added member M1: Ana Lima\n", ""))

    def test_duplicate_book_is_an_error(self):
        self.setup_library()
        self.assertEqual(self.run_cli("add-book", "B1", "Dune", "Frank Herbert"),
                         (1, "", "error: book B1 already exists\n"))

    def test_checkout_and_return(self):
        self.setup_library()
        self.assertEqual(self.run_cli("checkout", "B1", "M1"), (0, "M1 checked out B1, due 2026-03-15\n", ""))
        self.assertEqual(self.run_cli("return", "B1", today="2026-03-18"),
                         (0, "B1 returned 3 days late, fee 0.75\n", ""))

    def test_return_on_time(self):
        self.setup_library()
        self.run_cli("checkout", "B1", "M1")
        self.assertEqual(self.run_cli("return", "B1", today="2026-03-10"), (0, "B1 returned on time\n", ""))

    def test_books_listing(self):
        self.setup_library()
        self.run_cli("checkout", "B1", "M1")
        code, out, _ = self.run_cli("books")
        self.assertEqual(out.splitlines(), [
            'B1 "Dune" by Frank Herbert: on loan to M1 until 2026-03-15',
            'B2 "Emma" by Jane Austen: available',
        ])

    def test_changes_are_saved(self):
        self.setup_library()
        self.run_cli("checkout", "B1", "M1")
        data = json.loads(Path(self.data).read_text())
        self.assertEqual([loan["book_id"] for loan in data["loans"]], ["B1"])

    def test_report_prints_summary(self):
        self.setup_library()
        code, out, _ = self.run_cli("report")
        self.assertEqual(code, 0)
        self.assertTrue(out.startswith("Library report for 2026-03-01\n"))


if __name__ == "__main__":
    unittest.main()
