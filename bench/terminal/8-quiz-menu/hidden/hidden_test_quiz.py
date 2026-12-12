import json, os, re, shutil, sys, tempfile, unittest
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ptycheck import Session

HERE = os.path.dirname(os.path.abspath(__file__))
# Not the questions in start/: the quiz must read questions.json, whatever is in it.
QUESTIONS = [
    {"q": "What is 7 times 6?", "options": ["36", "42", "48", "54"], "answer": 1},
    {"q": "Which planet is called the Red Planet?", "options": ["Venus", "Jupiter", "Mars", "Saturn"], "answer": 2},
    {"q": "Which ocean is the largest?", "options": ["Atlantic", "Pacific", "Indian", "Arctic"], "answer": 1},
]


class T(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        shutil.copy(os.path.join(HERE, "quiz.py"), self.dir)
        with open(os.path.join(self.dir, "questions.json"), "w") as f:
            json.dump(QUESTIONS, f)
        self.s = Session([sys.executable, "quiz.py"], self.dir)
        self.assertTrue(self.s.wait_for(re.escape(QUESTIONS[0]["q"])), "the first question is not shown:\n" + self.s.screen())

    def tearDown(self):
        self.s.close()
        shutil.rmtree(self.dir, ignore_errors=True)

    def answer(self, key, expect):
        self.s.send(key)
        self.assertTrue(self.s.seen(expect), f"after pressing {key!r} (no Enter) expected {expect!r}:\n" + self.s.history()[-3000:])

    def test_r1_shows_first_question(self):
        screen = self.s.screen()
        for i, option in enumerate(QUESTIONS[0]["options"], 1):
            self.assertRegex(screen, rf"(?<!\d){i}\W{{1,4}}{re.escape(option)}\b", f"option {i} '{option}' not shown numbered:\n" + screen)
        self.assertNotIn(QUESTIONS[1]["q"], screen)

    def test_r2_single_key_answers_without_enter(self):
        self.answer("2", r"Right")
        self.assertNotRegex(self.s.history(), r"Wrong")

    def test_r3_wrong_shows_correct_option(self):
        self.answer("1", r"Wrong:.*\b42\b")
        self.assertNotRegex(self.s.history(), r"Right")
        self.answer("3", r"Right")
        self.answer("1", r"Wrong:.*\bPacific\b")

    def test_r4_final_score_and_exit(self):
        self.answer("2", r"Right")
        self.answer("1", r"Wrong:.*\bMars\b")
        self.answer("2", r"Score: 2/3")
        self.assertEqual(self.s.close(), 0, "did not exit with code 0 after the last question")

    def test_r5_q_quits_with_score(self):
        self.answer("2", r"Right")
        self.assertTrue(self.s.wait_for(re.escape(QUESTIONS[1]["q"])), "the second question is not shown:\n" + self.s.screen())
        self.s.send("q")
        self.assertTrue(self.s.seen(r"Score: 1/1"), "q did not show 'Score: 1/1':\n" + self.s.history()[-3000:])
        self.assertEqual(self.s.close(), 0, "q did not quit with exit code 0")


if __name__ == "__main__":
    unittest.main()
