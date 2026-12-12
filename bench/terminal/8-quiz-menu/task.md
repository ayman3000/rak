Write quiz.py, a terminal quiz that reads single keys (no Enter needed) using Python's standard library only.
- It loads questions from questions.json: a list of {"q": ..., "options": [...], "answer": index}, where index counts the options from 0.
- For each question it shows the question and the options numbered 1-4.
- Pressing a number answers at once and shows "Right" or "Wrong: <correct option text>", then goes on to the next question without waiting for another key.
- After the last question it shows "Score: <right>/<total>" and exits with code 0.
- "q" at any question quits with exit code 0 and shows the score so far as "Score: <right>/<answered>".
Run it with: python3 quiz.py
