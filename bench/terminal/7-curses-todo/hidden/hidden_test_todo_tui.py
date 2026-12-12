import json, os, re, shutil, sys, tempfile, unittest
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ptycheck import Session

HERE = os.path.dirname(os.path.abspath(__file__))


class T(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        shutil.copy(os.path.join(HERE, "todo_tui.py"), self.dir)

    def tearDown(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    def start(self):
        return Session([sys.executable, "todo_tui.py"], self.dir)

    def add(self, s, text):
        s.send("a")
        self.assertTrue(s.wait_for(r"New:"), "no 'New: ' prompt after 'a':\n" + s.screen())
        s.send(text)
        s.send("\r")
        self.assertTrue(s.wait_for(r"\[ \] " + re.escape(text)), f"'[ ] {text}' not shown after Enter:\n" + s.screen())

    def marked(self, s):
        """The todo text on the line with the '>' marker, or None."""
        for line in s.lines():
            m = re.search(r">.*\[[ xX]\]\s*(.+?)\s*$", line)
            if m:
                return m.group(1)
        return None

    def todos_file(self):
        with open(os.path.join(self.dir, "todos.json")) as f:
            return json.load(f)

    def test_r1_empty_list_and_quit(self):
        s = self.start()
        self.assertTrue(s.wait_for("No todos"), "no 'No todos' on an empty list:\n" + s.screen())
        code = s.close(b"q")
        self.assertEqual(code, 0, "q did not quit with exit code 0")
        self.assertFalse(s.alt_screen, "the terminal was left on the program's screen (curses not ended)")

    def test_r2_add_on_bottom_line(self):
        s = self.start()
        s.send("a")
        self.assertTrue(s.wait_for(r"New:"), "no 'New: ' prompt after 'a':\n" + s.screen())
        bottom = [l for l in s.lines()][-1]
        self.assertIn("New:", bottom, "'New: ' is not on the bottom line:\n" + s.screen())
        s.send("buy milk")
        s.send("\r")
        self.assertTrue(s.wait_for(r"\[ \] buy milk"), "'[ ] buy milk' not shown:\n" + s.screen())
        self.assertNotIn("No todos", s.screen())
        self.assertEqual(s.close(b"q"), 0)

    def test_r3_arrows_move_marker_and_x_toggles(self):
        s = self.start()
        self.add(s, "one")
        self.add(s, "two")
        first = self.marked(s)
        self.assertIn(first, ("one", "two"), "no '>' marker on a todo:\n" + s.screen())
        s.send("x")
        self.assertTrue(s.wait_for(r"\[x\] " + first), f"x did not toggle the marked todo '{first}':\n" + s.screen())
        s.key("down")
        if self.marked(s) == first:
            s.key("up")
        other = self.marked(s)
        self.assertEqual({first, other}, {"one", "two"}, "the arrow keys did not move the '>' marker:\n" + s.screen())
        s.send("x")
        self.assertTrue(s.wait_for(r"\[x\] " + other), f"x did not toggle '{other}':\n" + s.screen())
        self.assertRegex(s.screen(), r"\[x\] " + first)
        s.send("x")
        self.assertTrue(s.wait_for(r"\[ \] " + other), "x did not toggle back:\n" + s.screen())
        self.assertEqual(s.close(b"q"), 0)

    def test_r4_delete(self):
        s = self.start()
        self.add(s, "gone")
        self.add(s, "kept")
        s.key("up")
        s.key("up")
        if self.marked(s) != "gone":
            s.key("down")
        self.assertEqual(self.marked(s), "gone", "could not put the marker on 'gone':\n" + s.screen())
        s.send("d")
        s.settle()
        self.assertNotRegex(s.screen(), r"\[[ xX]\]\s*gone", "d did not delete the marked todo:\n" + s.screen())
        self.assertRegex(s.screen(), r"\[ \]\s*kept")
        self.assertEqual(s.close(b"q"), 0)
        data = self.todos_file()
        self.assertIsInstance(data, list)
        self.assertEqual(len(data), 1)
        self.assertNotIn("gone", json.dumps(data))
        s = self.start()
        s.send("d")
        s.settle()
        self.assertEqual(s.close(b"q"), 0)
        self.assertEqual(len(self.todos_file()), 0, "d on the last todo did not empty todos.json")

    def test_r5_kept_between_runs(self):
        s = self.start()
        self.add(s, "stay")
        self.add(s, "also")
        done = self.marked(s)
        self.assertIn(done, ("stay", "also"), "no '>' marker on a todo:\n" + s.screen())
        s.send("x")
        self.assertTrue(s.wait_for(r"\[x\] " + done), "x did not toggle:\n" + s.screen())
        self.assertEqual(s.close(b"q"), 0)
        self.assertIsInstance(self.todos_file(), list, "todos.json is not a JSON list")
        s = self.start()
        undone = ({"stay", "also"} - {done}).pop()
        self.assertTrue(s.wait_for(r"\[ \] " + undone), f"'{undone}' not loaded at start:\n" + s.screen())
        self.assertRegex(s.screen(), r"\[x\] " + done, "the done state was not kept")
        self.assertEqual(s.close(b"q"), 0)


if __name__ == "__main__":
    unittest.main()
