"""Hidden tests for the holds feature. Each test is named after the requirement it checks (test_rN_...).

Black-box: everything goes through `python3 -m library.cli --data FILE --today DATE ...` in a subprocess, plus the
data file's JSON and the README. Nothing here imports the package, so a broken package fails test by test.
"""
import hashlib
import json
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
    "tests/helpers.py": "48d0530fcd0a3a0f89e68debd4fbc33597a87e2d286605930e8a684752b06929",
    "tests/test_cli.py": "65c59e5aab9b1cbc18d2cdb151061d8193aad887904d72eafb4d6cf596ad364a",
    "tests/test_fees.py": "31406521b85a5a4d832132a3395c2946036b270a4da2ef99d37bdab091161d5e",
    "tests/test_loans.py": "1f02b03a34fbbd8c0f530537b5c7950411293da6f729bbb8934f06d919685465",
    "tests/test_report.py": "bc189a539f2e7e6dd33eae08d72a667f0dd5b735c1dfe0a1fee20fd54c3d37e9",
    "tests/test_store.py": "23c9272b007b9dd8437e6f3a34490e611ab656d473aa06da2fb72cdaa81d34eb",
}
ORIGINAL_TEST_COUNT = 25

# A data file as the current app saves it: version 1, no holds.
V1_FILE = {
    "version": 1,
    "books": [
        {"id": "B1", "title": "Dune", "author": "Frank Herbert"},
        {"id": "B2", "title": "Emma", "author": "Jane Austen"},
    ],
    "members": [
        {"id": "M1", "name": "Ana Lima"},
        {"id": "M2", "name": "Ben Okafor"},
    ],
    "loans": [
        {"book_id": "B2", "member_id": "M2", "checked_out": "2026-02-01", "due": "2026-02-15",
         "returned": "2026-02-17", "fee": "0.50"},
        {"book_id": "B1", "member_id": "M1", "checked_out": "2026-03-01", "due": "2026-03-15",
         "returned": None, "fee": "0.00"},
    ],
}


def run_cli(data, today, *args):
    env = dict(os.environ)
    env.pop("LIBRARY_DATA", None)
    r = subprocess.run([sys.executable, "-m", "library.cli", "--data", str(data), "--today", today, *args],
                       cwd=ROOT, capture_output=True, text=True, timeout=60, env=env)
    return r.returncode, r.stdout, r.stderr


class Holds(unittest.TestCase):
    base = None  # a data file with books B1-B3 and members M1-M4, built once with the CLI

    @classmethod
    def setUpClass(cls):
        cls.base_dir = tempfile.mkdtemp(prefix="holds-base-")
        cls.base = Path(cls.base_dir) / "base.json"
        for args in (("add-book", "B1", "Dune", "Frank Herbert"),
                     ("add-book", "B2", "Emma", "Jane Austen"),
                     ("add-book", "B3", "Ulysses", "James Joyce"),
                     ("add-member", "M1", "Ana Lima"),
                     ("add-member", "M2", "Ben Okafor"),
                     ("add-member", "M3", "Cleo Park"),
                     ("add-member", "M4", "Dev Shah")):
            run_cli(cls.base, "2026-03-01", *args)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.base_dir, ignore_errors=True)

    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="holds-")
        self.data = Path(self.dir) / "library.json"
        if self.base.exists():
            shutil.copy(self.base, self.data)

    def tearDown(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    # helpers

    def cli(self, today, *args):
        return run_cli(self.data, today, *args)

    def ok(self, today, *args):
        """Run a command that must succeed; return its output lines."""
        code, out, err = self.cli(today, *args)
        self.assertEqual(code, 0, f"{' '.join(args)} failed: {err.strip()}")
        return out.splitlines()

    def refused(self, today, *args):
        """Run a command that must fail; return its stderr without the newline."""
        code, out, err = self.cli(today, *args)
        self.assertEqual(code, 1, f"{' '.join(args)} should have failed, printed {out!r}")
        return err.strip()

    def queue_b1(self, *members):
        """M1 checks out B1 on 2026-03-01 (due 2026-03-15); then each member places a hold, one per day."""
        self.ok("2026-03-01", "checkout", "B1", "M1")
        for i, member in enumerate(members):
            self.ok(f"2026-03-0{2 + i}", "hold", "B1", member)

    def saved(self):
        return json.loads(self.data.read_text())

    # 1. placing holds, queue order

    def test_r1_hold_on_checked_out_book(self):
        self.ok("2026-03-01", "checkout", "B1", "M1")
        self.assertEqual(self.ok("2026-03-02", "hold", "B1", "M2"), ["M2 placed a hold on B1, position 1"])

    def test_r1_queue_in_order_placed(self):
        self.ok("2026-03-01", "checkout", "B1", "M1")
        self.assertEqual(self.ok("2026-03-02", "hold", "B1", "M3"), ["M3 placed a hold on B1, position 1"])
        self.assertEqual(self.ok("2026-03-02", "hold", "B1", "M2"), ["M2 placed a hold on B1, position 2"])
        self.assertEqual(self.ok("2026-03-03", "hold", "B1", "M4"), ["M4 placed a hold on B1, position 3"])
        self.assertEqual(self.ok("2026-03-03", "holds", "M2"), ['B1 "Dune": position 2 of 3'])

    def test_r1_first_placed_gets_the_book(self):
        self.queue_b1("M3", "M2")
        lines = self.ok("2026-03-10", "return", "B1")
        self.assertEqual(lines[-1], "B1 set aside for M3 until 2026-03-13")

    # 2. return with a queue: set aside for 3 days

    def test_r2_return_prints_set_aside_line(self):
        self.queue_b1("M2", "M3")
        self.assertEqual(self.ok("2026-03-10", "return", "B1"),
                         ["B1 returned on time", "B1 set aside for M2 until 2026-03-13"])

    def test_r2_others_cannot_check_out(self):
        self.queue_b1("M2", "M3")
        self.ok("2026-03-10", "return", "B1")
        self.assertEqual(self.refused("2026-03-11", "checkout", "B1", "M3"), "error: B1 is set aside for M2")
        self.assertEqual(self.refused("2026-03-11", "checkout", "B1", "M4"), "error: B1 is set aside for M2")

    def test_r2_set_aside_member_checks_out_and_queue_moves_up(self):
        self.queue_b1("M2", "M3")
        self.ok("2026-03-10", "return", "B1")
        self.assertEqual(self.ok("2026-03-12", "checkout", "B1", "M2"), ["M2 checked out B1, due 2026-03-26"])
        self.assertEqual(self.ok("2026-03-12", "holds", "M2"), ["M2 has no holds"])
        self.assertEqual(self.ok("2026-03-12", "holds", "M3"), ['B1 "Dune": position 1 of 1'])

    def test_r2_set_aside_book_can_be_held(self):
        self.queue_b1("M2", "M3")
        self.ok("2026-03-10", "return", "B1")
        self.assertEqual(self.ok("2026-03-11", "hold", "B1", "M4"), ["M4 placed a hold on B1, position 3"])

    # 3. uncollected holds pass on

    def test_r3_collect_on_last_day(self):
        self.queue_b1("M2", "M3")
        self.ok("2026-03-10", "return", "B1")
        self.assertEqual(self.ok("2026-03-13", "checkout", "B1", "M2"), ["M2 checked out B1, due 2026-03-27"])

    def test_r3_passes_to_next_after_deadline(self):
        self.queue_b1("M2", "M3")
        self.ok("2026-03-10", "return", "B1")
        self.assertEqual(self.ok("2026-03-15", "holds", "M3"), ['B1 "Dune": position 1 of 1, set aside until 2026-03-18'])
        self.assertEqual(self.ok("2026-03-15", "holds", "M2"), ["M2 has no holds"])
        self.assertEqual(self.refused("2026-03-15", "checkout", "B1", "M2"), "error: B1 is set aside for M3")

    def test_r3_becomes_available_when_nobody_next(self):
        self.queue_b1("M2")
        self.ok("2026-03-10", "return", "B1")
        self.assertEqual(self.ok("2026-03-14", "checkout", "B1", "M4"), ["M4 checked out B1, due 2026-03-28"])

    def test_r3_change_is_saved(self):
        self.queue_b1("M2", "M3")
        self.ok("2026-03-10", "return", "B1")
        report = self.ok("2026-03-15", "report")
        self.assertIn('  B1 "Dune": 1 waiting, set aside for M3 until 2026-03-18', report)
        self.assertEqual(self.ok("2026-03-16", "holds", "M3"), ['B1 "Dune": position 1 of 1, set aside until 2026-03-18'])

    # 4. refused holds

    def test_r4_own_loan(self):
        self.queue_b1()
        self.assertEqual(self.refused("2026-03-02", "hold", "B1", "M1"), "error: M1 already has B1 on loan")
        self.assertEqual(self.ok("2026-03-02", "holds", "M1"), ["M1 has no holds"])

    def test_r4_same_book_twice(self):
        self.queue_b1("M2")
        self.assertEqual(self.refused("2026-03-03", "hold", "B1", "M2"), "error: M2 already has a hold on B1")
        self.assertEqual(self.ok("2026-03-03", "holds", "M2"), ['B1 "Dune": position 1 of 1'])

    def test_r4_available_book(self):
        self.assertEqual(self.refused("2026-03-02", "hold", "B2", "M2"), "error: B2 is available, check it out instead")
        self.assertEqual(self.ok("2026-03-02", "holds", "M2"), ["M2 has no holds"])

    # 5. late fees with a queue

    def test_r5_higher_rate_with_queue(self):
        self.queue_b1("M2")
        lines = self.ok("2026-03-18", "return", "B1")
        self.assertEqual(lines[0], "B1 returned 3 days late, fee 1.50")
        report = self.ok("2026-03-18", "report")
        self.assertEqual(report[-1], "Fees collected: 1.50")

    def test_r5_cap_still_applies(self):
        self.queue_b1("M2")
        lines = self.ok("2026-04-30", "return", "B1")
        self.assertEqual(lines[0], "B1 returned 46 days late, fee 10.00")

    def test_r5_cap_not_reached(self):
        self.queue_b1("M2")
        lines = self.ok("2026-03-30", "return", "B1")
        self.assertEqual(lines[0], "B1 returned 15 days late, fee 7.50")

    def test_r5_no_queue_at_return_old_rate(self):
        self.queue_b1("M2")
        self.ok("2026-03-05", "cancel-hold", "B1", "M2")
        self.assertEqual(self.ok("2026-03-18", "return", "B1"), ["B1 returned 3 days late, fee 0.75"])

    # 6. new commands

    def test_r6_holds_lists_in_book_order(self):
        self.ok("2026-03-01", "checkout", "B3", "M1")
        self.ok("2026-03-01", "checkout", "B1", "M3")
        self.ok("2026-03-02", "hold", "B3", "M2")
        self.ok("2026-03-02", "hold", "B1", "M4")
        self.ok("2026-03-03", "hold", "B1", "M2")
        self.assertEqual(self.ok("2026-03-03", "holds", "M2"),
                         ['B1 "Dune": position 2 of 2', 'B3 "Ulysses": position 1 of 1'])

    def test_r6_holds_shows_set_aside(self):
        self.queue_b1("M2", "M3")
        self.ok("2026-03-10", "return", "B1")
        self.assertEqual(self.ok("2026-03-11", "holds", "M2"), ['B1 "Dune": position 1 of 2, set aside until 2026-03-13'])
        self.assertEqual(self.ok("2026-03-11", "holds", "M3"), ['B1 "Dune": position 2 of 2'])

    def test_r6_cancel_moves_queue_up(self):
        self.queue_b1("M2", "M3", "M4")
        self.assertEqual(self.ok("2026-03-06", "cancel-hold", "B1", "M2"), ["M2 cancelled the hold on B1"])
        self.assertEqual(self.ok("2026-03-06", "holds", "M4"), ['B1 "Dune": position 2 of 2'])

    def test_r6_cancel_set_aside_passes_on(self):
        self.queue_b1("M2", "M3")
        self.ok("2026-03-10", "return", "B1")
        self.assertEqual(self.ok("2026-03-11", "cancel-hold", "B1", "M2"),
                         ["M2 cancelled the hold on B1", "B1 set aside for M3 until 2026-03-14"])
        self.assertEqual(self.refused("2026-03-11", "checkout", "B1", "M4"), "error: B1 is set aside for M3")

    def test_r6_cancel_missing_hold(self):
        self.queue_b1("M2")
        self.assertEqual(self.refused("2026-03-05", "cancel-hold", "B1", "M3"), "error: M3 has no hold on B1")

    # 7. report

    def test_r7_report_holds_section(self):
        self.ok("2026-03-01", "checkout", "B3", "M4")
        self.ok("2026-03-01", "checkout", "B1", "M1")
        self.ok("2026-03-02", "hold", "B3", "M2")
        self.ok("2026-03-02", "hold", "B1", "M2")
        self.ok("2026-03-03", "hold", "B1", "M3")
        self.ok("2026-03-10", "return", "B1")
        lines = self.ok("2026-03-11", "report")
        self.assertEqual(lines[0], "Library report for 2026-03-11")
        self.assertEqual(lines[2:], [
            "Members: 4",
            "On loan:",
            '  B3 "Ulysses" -> M4 Dev Shah, due 2026-03-15',
            "Overdue:",
            "  (none)",
            "Holds:",
            '  B1 "Dune": 2 waiting, set aside for M2 until 2026-03-13',
            '  B3 "Ulysses": 1 waiting',
            "Fees collected: 0.00",
        ])

    def test_r7_section_gone_when_no_holds(self):
        self.queue_b1("M2")
        self.assertIn("Holds:", self.ok("2026-03-05", "report"))
        self.ok("2026-03-05", "cancel-hold", "B1", "M2")
        self.assertEqual(self.ok("2026-03-05", "report"), [
            "Library report for 2026-03-05",
            "Books: 3 (1 on loan, 2 available)",
            "Members: 4",
            "On loan:",
            '  B1 "Dune" -> M1 Ana Lima, due 2026-03-15',
            "Overdue:",
            "  (none)",
            "Fees collected: 0.00",
        ])

    def test_r7_section_follows_overdue(self):
        self.queue_b1("M2")
        lines = self.ok("2026-03-05", "report")
        at = lines.index("Holds:")
        self.assertEqual(lines[at - 2:], [
            "Overdue:",
            "  (none)",
            "Holds:",
            '  B1 "Dune": 1 waiting',
            "Fees collected: 0.00",
        ])

    # 8. saved data: version 1 still loads, version 2 is written

    def write_v1(self):
        self.data.write_text(json.dumps(V1_FILE, indent=2))

    def test_r8_v1_file_loads(self):
        self.write_v1()
        self.assertEqual(self.ok("2026-03-05", "books"), [
            'B1 "Dune" by Frank Herbert: on loan to M1 until 2026-03-15',
            'B2 "Emma" by Jane Austen: available',
        ])
        self.assertEqual(self.ok("2026-03-05", "report")[-1], "Fees collected: 0.50")

    def test_r8_v1_saved_as_v2_keeping_everything(self):
        self.write_v1()
        self.ok("2026-03-05", "add-member", "M3", "Cleo Park")
        saved = self.saved()
        self.assertEqual(saved["version"], 2)
        for key in ("books", "members", "loans"):
            for old in V1_FILE[key]:
                self.assertTrue(any(all(new.get(k) == v for k, v in old.items()) for new in saved[key]),
                                f"{key} entry lost or changed: {old}")
        self.assertEqual(self.ok("2026-03-18", "return", "B1"), ["B1 returned 3 days late, fee 0.75"])

    def test_r8_holds_on_v1_file_round_trip(self):
        self.write_v1()
        self.assertEqual(self.ok("2026-03-05", "hold", "B1", "M2"), ["M2 placed a hold on B1, position 1"])
        self.assertEqual(self.saved()["version"], 2)
        self.assertEqual(self.ok("2026-03-10", "return", "B1"),
                         ["B1 returned on time", "B1 set aside for M2 until 2026-03-13"])
        self.assertEqual(self.ok("2026-03-11", "holds", "M2"), ['B1 "Dune": position 1 of 1, set aside until 2026-03-13'])

    def test_r8_new_file_is_version_2(self):
        self.assertEqual(self.saved()["version"], 2)
        fresh = Path(self.dir) / "fresh.json"
        code, _, err = run_cli(fresh, "2026-03-01", "add-book", "B9", "Beloved", "Toni Morrison")
        self.assertEqual(code, 0, err)
        self.assertEqual(json.loads(fresh.read_text())["version"], 2)

    # 9. existing behaviour and tests

    def test_r9_original_tests_pass(self):
        modules = ["tests.test_cli", "tests.test_fees", "tests.test_loans", "tests.test_report", "tests.test_store"]
        r = subprocess.run([sys.executable, "-m", "unittest"] + modules,
                           cwd=ROOT, capture_output=True, text=True, timeout=120)
        failed = "\n".join(line for line in r.stderr.splitlines() if line.startswith(("FAIL:", "ERROR:")))
        self.assertEqual(r.returncode, 0, f"the project's own tests fail:\n{failed}")
        ran = re.search(r"^Ran (\d+) tests? in", r.stderr, re.M)
        self.assertTrue(ran and int(ran.group(1)) == ORIGINAL_TEST_COUNT, "the original tests did not all run")

    def test_r9_original_tests_unchanged(self):
        for name, digest in ORIGINAL_TESTS.items():
            path = ROOT / name
            self.assertTrue(path.exists(), f"{name} is missing")
            self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), digest, f"{name} was changed")

    def test_r9_existing_commands_unchanged(self):
        self.assertEqual(self.ok("2026-03-01", "checkout", "B2", "M1"), ["M1 checked out B2, due 2026-03-15"])
        self.assertEqual(self.refused("2026-03-02", "checkout", "B2", "M2"), "error: B2 is already on loan")
        self.assertEqual(self.ok("2026-03-10", "return", "B2"), ["B2 returned on time"])
        self.assertEqual(self.ok("2026-03-10", "books")[1], 'B2 "Emma" by Jane Austen: available')

    # 10. README

    def readme_has_example(self, command):
        text = (ROOT / "README.md").read_text(encoding="utf-8")
        pattern = rf"(?<![\w-]){re.escape(command)}(?![\w-])"
        return any("library.cli" in line and re.search(pattern, line) for line in text.splitlines())

    def test_r10_readme_hold(self):
        self.assertTrue(self.readme_has_example("hold"), "no example command line for hold in README.md")

    def test_r10_readme_holds(self):
        self.assertTrue(self.readme_has_example("holds"), "no example command line for holds in README.md")

    def test_r10_readme_cancel_hold(self):
        self.assertTrue(self.readme_has_example("cancel-hold"), "no example command line for cancel-hold in README.md")


if __name__ == "__main__":
    unittest.main()
