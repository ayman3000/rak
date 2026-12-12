#!/usr/bin/env python3
"""Check each terminal task's hidden tests: start/ + solution/ must pass every test, 3 times in a row (timing);
start/ alone must fail. Uses against_pi.grade, the same grading the benchmark uses.

  python3 bench/terminal/validate.py [name-filter]
"""
import pathlib, shutil, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from against_pi import grade  # noqa: E402

ok = True
for task in sorted(p for p in HERE.iterdir() if (p / "start").is_dir() and (sys.argv[1:] or [""])[0] in p.name):
    for label, with_solution, runs in (("solution", True, 3), ("start only", False, 1)):
        for i in range(runs):
            work = pathlib.Path(tempfile.mkdtemp()) / "work"
            shutil.copytree(task / "start", work)
            if with_solution:
                shutil.copytree(task / "solution", work, dirs_exist_ok=True)
            passed, total, req = grade(task, work)
            shutil.rmtree(work.parent, ignore_errors=True)
            good = passed == total if with_solution else passed < total
            ok &= good
            print(f"{task.name:<18} {label:<10} #{i + 1} {passed}/{total} {req} {'ok' if good else 'BAD'}", flush=True)
sys.exit(0 if ok else 1)
