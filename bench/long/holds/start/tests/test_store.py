import json
import tempfile
import unittest
from datetime import date
from pathlib import Path

from library import loans, store

from .helpers import DAY, sample_library


class StoreTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.path = Path(self.folder.name) / "library.json"

    def tearDown(self):
        self.folder.cleanup()

    def test_missing_file_is_empty_library(self):
        library = store.load(self.path)
        self.assertEqual(library.books, {})
        self.assertEqual(library.loans, [])

    def test_round_trip(self):
        library = sample_library()
        loans.checkout(library, "B1", "M1", DAY)
        loans.return_book(library, "B1", date(2026, 3, 18))
        loans.checkout(library, "B2", "M2", DAY)
        store.save(library, self.path)
        again = store.load(self.path)
        self.assertEqual(again.books, library.books)
        self.assertEqual(again.members, library.members)
        self.assertEqual(again.loans, library.loans)

    def test_unknown_version_is_refused(self):
        self.path.write_text(json.dumps({"version": 99, "books": [], "members": [], "loans": []}))
        with self.assertRaisesRegex(store.StoreError, "unsupported data version: 99"):
            store.load(self.path)


if __name__ == "__main__":
    unittest.main()
