import os, re, shutil, sys, tempfile, unittest
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ptycheck import Session

HERE = os.path.dirname(os.path.abspath(__file__))
# Built here, not taken from start/: "zeta/" sorts after "alpha.txt", so folders first is not alphabetical order.
TREE = {
    "alpha.txt": "alpha\n",
    "notes.txt": "".join(f"note line {i}\n" for i in range(1, 16)),
    "docs/a.txt": "first doc\n",
    "docs/b.txt": "second doc\n",
    "src/main.py": "print('hello')\n",
    "zeta/z.txt": "z\n",
}


class T(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        for path, text in TREE.items():
            os.makedirs(os.path.join(self.dir, os.path.dirname(path)), exist_ok=True)
            with open(os.path.join(self.dir, path), "w") as f:
                f.write(text)
        self.s = Session([sys.executable, os.path.join(HERE, "browse.py")], self.dir)
        self.assertTrue(self.s.wait_for(r"notes\.txt"), "the start folder is not listed:\n" + self.s.screen())

    def tearDown(self):
        self.s.close()
        shutil.rmtree(self.dir, ignore_errors=True)

    def row(self, name):
        """The screen row showing entry `name`, or None."""
        rx = re.compile(r"(?<![\w./-])" + re.escape(name) + r"(?![\w./-])" if not name.endswith("/") else
                        r"(?<![\w./-])" + re.escape(name) + r"(?![\w.-])")
        for i, line in enumerate(self.s.lines()):
            if i > 0 and rx.search(line):
                return i
        return None

    def marker_row(self):
        for i, line in enumerate(self.s.lines()):
            if i > 0 and re.match(r"\s*>", line):
                return i
        return None

    def go_to(self, name):
        target = self.row(name)
        self.assertIsNotNone(target, f"'{name}' is not listed:\n" + self.s.screen())
        for _ in range(30):
            at = self.marker_row()
            self.assertIsNotNone(at, "no '>' highlight on the screen:\n" + self.s.screen())
            if at == target:
                return
            self.s.key("down" if at < target else "up")
            if self.marker_row() == at:
                self.fail(f"the arrow keys did not move the '>' highlight toward '{name}':\n" + self.s.screen())
        self.fail(f"could not reach '{name}'")

    def top(self):
        return self.s.lines()[0]

    def test_r1_lists_folders_first(self):
        rows = {n: self.row(n) for n in ("docs/", "src/", "zeta/", "alpha.txt", "notes.txt")}
        for n, r in rows.items():
            self.assertIsNotNone(r, f"'{n}' is not listed:\n" + self.s.screen())
        self.assertLess(max(rows["docs/"], rows["src/"], rows["zeta/"]), min(rows["alpha.txt"], rows["notes.txt"]),
                        "folders are not listed before files:\n" + self.s.screen())

    def test_r2_enter_opens_folder(self):
        self.go_to("src/")
        self.s.key("enter")
        self.assertTrue(self.s.wait_for(r"main\.py"), "Enter on 'src/' did not open it:\n" + self.s.screen())
        self.assertIsNone(self.row("notes.txt"), "still listing the start folder:\n" + self.s.screen())
        self.assertRegex(self.top(), r"(\./)?src/?", "the top line does not show the path 'src':\n" + self.s.screen())

    def test_r3_backspace_goes_up_not_past_start(self):
        self.assertRegex(self.top(), r"\./", "the top line does not show './' at the start:\n" + self.s.screen())
        self.go_to("docs/")
        self.s.key("enter")
        self.assertTrue(self.s.wait_for(r"b\.txt"), "Enter on 'docs/' did not open it:\n" + self.s.screen())
        self.s.key("backspace")
        self.assertTrue(self.s.wait_for(r"notes\.txt"), "Backspace did not go back to the start folder:\n" + self.s.screen())
        self.assertNotRegex(self.top(), r"docs", "the top line still shows 'docs':\n" + self.s.screen())
        self.s.key("backspace")
        self.s.settle()
        self.assertIsNotNone(self.row("notes.txt"), "Backspace at the start folder left it:\n" + self.s.screen())
        self.assertRegex(self.top(), r"\./", "the top line does not show './' at the start:\n" + self.s.screen())
        self.assertEqual(self.s.close(b"q"), 0)

    def test_r4_enter_on_file_shows_lines(self):
        self.go_to("notes.txt")
        self.s.key("enter")
        self.assertTrue(self.s.wait_for(r"note line 1\b"), "Enter on 'notes.txt' did not show it:\n" + self.s.screen())
        screen = self.s.screen()
        for i in range(1, 11):
            self.assertRegex(screen, rf"note line {i}\b", f"line {i} not shown:\n" + screen)
        self.assertNotRegex(screen, r"note line 1[1-5]\b", "more than the first 10 lines shown:\n" + screen)
        self.s.send(" ")
        self.assertTrue(self.s.wait_for(r"docs/"), "a key did not go back to the list:\n" + self.s.screen())
        self.assertNotRegex(self.s.screen(), r"note line", "the file is still shown:\n" + self.s.screen())

    def test_r5_q_quits(self):
        self.assertEqual(self.s.close(b"q"), 0, "q did not quit with exit code 0")


if __name__ == "__main__":
    unittest.main()
