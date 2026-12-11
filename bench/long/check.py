"""Checks the long tasks themselves. For every task folder here:

- start alone: the hidden tests must fail, except the r9 ones (the start's own tests pass and are untouched);
- start + solution: every hidden test must pass, and so must the start's own tests.

Prints, for both runs, how many hidden tests pass for each requirement (test_rN_...)."""
import pathlib, re, shutil, subprocess, sys, tempfile
from collections import defaultdict

root = pathlib.Path(__file__).resolve().parent
LINE = re.compile(r"^(test_\w+) \([^)\n]*\)(?:\n[^\n]*)? \.\.\. (ok|FAIL|ERROR|skipped|expected failure|unexpected success)", re.M)


def requirement(name):
    m = re.match(r"test_(r\d+)_", name)
    return m.group(1) if m else "other"


def hidden_results(work):
    """-> {test name: True/False} from a verbose unittest run of the hidden tests."""
    r = subprocess.run([sys.executable, "-m", "unittest", "discover", "-v", "-s", str(work), "-p", "hidden_test*.py"],
                       capture_output=True, text=True, cwd=work, timeout=600)
    results = {name: status == "ok" for name, status in LINE.findall(r.stderr)}
    return results, r.stderr


def own_tests(work):
    r = subprocess.run([sys.executable, "-m", "unittest", "discover", "-s", "tests", "-t", "."],
                       capture_output=True, text=True, cwd=work, timeout=600)
    ran = re.search(r"Ran (\d+) test", r.stderr)
    return r.returncode == 0, int(ran.group(1)) if ran else 0


def per_requirement(results):
    counts = defaultdict(lambda: [0, 0])
    for name, passed in results.items():
        c = counts[requirement(name)]
        c[0] += passed
        c[1] += 1
    return dict(sorted(counts.items(), key=lambda kv: (len(kv[0]), kv[0])))


def show(counts):
    return " ".join(f"{k} {p}/{t}" for k, (p, t) in counts.items())


bad = 0
for task in sorted(p for p in root.iterdir() if p.is_dir() and (p / "start").is_dir()):
    runs = {}
    for with_solution in (False, True):
        work = pathlib.Path(tempfile.mkdtemp(prefix=f"long-{task.name}-"))
        try:
            shutil.copytree(task / "start", work, dirs_exist_ok=True)
            if with_solution:
                shutil.copytree(task / "solution", work, dirs_exist_ok=True)
            own = own_tests(work)
            shutil.copytree(task / "hidden", work, dirs_exist_ok=True)
            results, stderr = hidden_results(work)
            runs[with_solution] = (results, own, stderr)
        finally:
            shutil.rmtree(work, ignore_errors=True)
    declared = sum(len(re.findall(r"^\s*def (test_\w+)", f.read_text(), re.M)) for f in (task / "hidden").glob("hidden_test*.py"))
    problems = []
    for with_solution, (results, (own_ok, own_ran), stderr) in runs.items():
        label = "solution" if with_solution else "start   "
        counts = per_requirement(results)
        passed = sum(results.values())
        print(f"{task.name} {label}: hidden {passed}/{len(results)} · own tests {'pass' if own_ok else 'FAIL'} ({own_ran}) · {show(counts)}")
        if len(results) != declared:
            problems.append(f"{label.strip()}: parsed {len(results)} hidden results, {declared} declared")
            print(stderr[-1500:])
        if not own_ok:
            problems.append(f"{label.strip()}: the start's own tests fail")
        if with_solution:
            if passed != len(results):
                problems.append("solution: hidden tests fail: " + ", ".join(n for n, ok in results.items() if not ok))
        else:
            r9 = counts.get("r9", [0, 0])
            if r9[0] != r9[1]:
                problems.append("start: r9 tests should pass on the start")
            others = [(p, t) for k, (p, t) in counts.items() if k != "r9"]
            if sum(p for p, _ in others) * 4 > sum(t for _, t in others):
                problems.append("start: more than a quarter of the r1-r8/r10 tests pass")
            if any(p == t for p, t in others):
                problems.append("start: a requirement other than r9 is already fully met")
    bad += bool(problems)
    print(f"{'ok ' if not problems else 'BAD'} {task.name}" + "".join(f"\n    {p}" for p in problems))
sys.exit(1 if bad else 0)
