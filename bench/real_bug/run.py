#!/usr/bin/env python3
"""A real bug in a medium project: rak v0.1.0-alpha.47 (about 30,000 lines of Rust), where apply_patch drops
a removed "-- comment" line. Each agent gets a clean copy, the symptom and a reproducer (no file names),
and its own defaults. Afterwards a hidden test (bench/real_bug/hidden.rs) goes into src/tools/patch.rs and
the library's tests run.

Every run gets its own temp folder with its own CARGO_TARGET_DIR (used by the agent and by grading), so nothing
from an earlier run is visible and every run pays the same cold build: times include one dependency build per run.
The rak binaries are copied once to a temp folder outside the repo and run from there. Each row is appended to
results.jsonl as soon as it is done, so a crash or Ctrl-C loses nothing; a run that raises becomes a row with an
`error` field. Existing tests: `existing_tests_changed` lists #[test] functions of src/tools/patch.rs (found by a
simple line scan: `#[test]`, then `fn name`, body up to the closing brace at the same indent) that were removed or
whose body changed; `tests_changed` lists changed or added paths containing "test"; `suite_passed` shows deleted tests.

  python3 bench/real_bug/run.py --model kimi-k2.6:cloud --attempts 3 --agents rak-base,rak,rak-notodo,pi \
      --rak target/release/rak --rak-base /path/to/main/rak --pi /path/to/pi
"""
import argparse, hashlib, json, os, pathlib, re, shutil, statistics, subprocess, sys, tempfile, threading, time

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent
REV = "v0.1.0-alpha.47"
NO_TODO = "list_dir,search_files,code_map,read_file,fetch_url,write_file,edit_file,apply_patch,run_shell,use_skill,use_engine,view_image,delegate"


def peak_rss(pid, stop, box):
    while not stop.is_set():
        r = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True)
        try:
            box[0] = max(box[0], int(r.stdout.strip() or 0))
        except ValueError:
            pass
        time.sleep(0.25)


def run(command, cwd, env, timeout):
    started = time.time()
    p = subprocess.Popen(command, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                         stdin=subprocess.DEVNULL, text=True, start_new_session=True)
    stop, box = threading.Event(), [0]
    t = threading.Thread(target=peak_rss, args=(p.pid, stop, box), daemon=True)
    t.start()
    timed_out = False
    try:
        out, err = p.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        timed_out = True
        try:
            os.killpg(p.pid, 9)  # the agent and every command it started
        except ProcessLookupError:
            pass
        try:
            out, err = p.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            out, err = "", ""
    try:
        os.killpg(p.pid, 9)  # also after a normal exit: nothing the agent left running may hold a lock during grading
    except ProcessLookupError:
        pass
    stop.set()
    t.join()
    return out, err, time.time() - started, box[0] / 1024, timed_out


def jsonl(text):
    """The lines of `text` that parse as JSON objects; a truncated or bad line is skipped."""
    for line in text.splitlines():
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if isinstance(e, dict):
            yield e


def rak_numbers(out, log):
    d = {}
    start = out.find("{")
    if start >= 0:
        try:
            d = json.loads(out[start:])
        except ValueError:
            d = {}  # empty or truncated --json output
    todo_alone = 0
    if log.exists():
        calls_per_step, current = [], []
        for e in jsonl(log.read_text(errors="replace")):
            if e.get("event") == "model_call":
                if current:
                    calls_per_step.append(current)
                current = []
            elif e.get("event") == "tool_call":
                current.append(e.get("tool"))
        if current:
            calls_per_step.append(current)
        todo_alone = sum(1 for step in calls_per_step if step == ["todo"])
    return {"calls": d.get("turns", 0), "input": d.get("input_tokens", 0), "cached": d.get("cached_tokens", 0),
            "output": d.get("output_tokens", 0), "todo_alone": todo_alone}


def pi_numbers(out):
    calls = inp = cached = output = 0
    for line in out.split("\n"):
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if e.get("type") == "message_end" and e.get("message", {}).get("role") == "assistant":
            u = e["message"].get("usage") or {}
            calls += 1
            inp += (u.get("input") or 0) + (u.get("cacheRead") or 0)
            cached += u.get("cacheRead") or 0
            output += u.get("output") or 0
    return {"calls": calls, "input": inp, "cached": cached, "output": output, "todo_alone": 0}


HIDDEN_TOTAL = 4
TEST_FILE = "src/tools/patch.rs"


def cargo(args, cwd, env, timeout):
    """Runs cargo in its own process group; on timeout kills the group (the test binary too). -> (stdout, timed_out)."""
    p = subprocess.Popen(["cargo", *args], cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         stdin=subprocess.DEVNULL, text=True, start_new_session=True)
    try:
        out, _ = p.communicate(timeout=timeout)
        return out, False
    except subprocess.TimeoutExpired:
        try:
            os.killpg(p.pid, 9)
        except ProcessLookupError:
            pass
        try:
            out, _ = p.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            out = ""
        return out, True


def grade(work, env):
    """-> dict(hidden_passed, hidden_total, suite_failed, suite_passed, grade_timeout, grade_note). A timeout counts as failed."""
    with open(work / TEST_FILE, "a") as f:
        f.write((HERE / "hidden.rs").read_text())
    res = {"hidden_passed": 0, "hidden_total": HIDDEN_TOTAL, "suite_failed": -1, "suite_passed": -1, "grade_timeout": False}
    out, timed_out = cargo(["test", "-q", "--lib", "hidden_real_bug"], work, env, 1800)
    if timed_out:
        res["grade_timeout"] = True
        return res
    m = re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", out)
    if m:
        res["hidden_passed"], res["hidden_total"] = int(m.group(1)), int(m.group(1)) + int(m.group(2))
    else:
        res["grade_note"] = "no test result line (hidden tests did not build or run)"
    out, timed_out = cargo(["test", "-q", "--lib", "--", "--skip", "hidden_real_bug"], work, env, 3600)
    if timed_out:
        res.update(hidden_passed=0, hidden_total=HIDDEN_TOTAL, grade_timeout=True)
        return res
    m = re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", out)
    if m:
        res["suite_passed"], res["suite_failed"] = int(m.group(1)), int(m.group(2))  # -1 / -1: didn't build
    return res


def test_fingerprint(path):
    """{test fn name: hash of its text} for each `#[test]` fn: from `fn name` to the closing brace at the same indent."""
    lines = path.read_text(errors="replace").splitlines()
    found = {}
    for i, line in enumerate(lines):
        if line.strip() != "#[test]":
            continue
        k = i + 1
        while k < len(lines) and not re.match(r"\s*(async\s+)?fn \w+", lines[k]):
            k += 1
        if k >= len(lines):
            continue
        m = re.match(r"(\s*)(?:async\s+)?fn (\w+)", lines[k])
        indent, name = m.group(1), m.group(2)
        end = k
        while end < len(lines) and lines[end] != indent + "}":
            end += 1
        found[name] = hashlib.sha256("\n".join(lines[k:end + 1]).encode()).hexdigest()
    return found


def one_run(a, agent, attempt, out_dir, tmp, bins, task):
    work, home, target = tmp / "work", tmp / "home", tmp / "target"
    home.mkdir()
    subprocess.run(["git", "worktree", "add", "-q", "--detach", str(work), REV], cwd=REPO, check=True)
    shutil.rmtree(work / ".git", ignore_errors=True)  # the agent sees a plain folder, no history to read the fix from
    (work / ".git").unlink(missing_ok=True)
    subprocess.run(["git", "init", "-q"], cwd=work)
    subprocess.run(["git", "add", "-A"], cwd=work)
    subprocess.run(["git", "-c", "user.name=bench", "-c", "user.email=bench@example.invalid", "commit", "-q", "-m", "start"], cwd=work)
    before = test_fingerprint(work / TEST_FILE)
    node = os.path.dirname(shutil.which("node") or "/usr/bin/node")
    env = {"PATH": f"{node}:{os.environ['PATH']}", "HOME": str(home), "NO_COLOR": "1", "TERM": "dumb",
           "CARGO_TARGET_DIR": str(target), "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(pathlib.Path.home() / ".rustup")),
           "CARGO_HOME": os.environ.get("CARGO_HOME", str(pathlib.Path.home() / ".cargo"))}
    log = tmp / "agent-log.jsonl"  # inside the run's temp folder, copied to the results afterwards
    if agent in ("rak", "rak-base", "rak-notodo"):
        cmd = [bins["rak-base" if agent == "rak-base" else "rak"], "-y", "--json", "--log", str(log), "--provider", "ollama", "-m", a.model]
        if agent == "rak-notodo":
            cmd += ["--tools", NO_TODO]
        cmd.append(task)
    else:
        agent_dir = home / ".pi" / "agent"
        agent_dir.mkdir(parents=True)
        (agent_dir / "models.json").write_text(json.dumps({"providers": {"ollama": {
            "baseUrl": "http://localhost:11434/v1", "api": "openai-completions", "apiKey": "ollama",
            "models": [{"id": a.model, "contextWindow": a.window}]}}}))
        cmd = [a.pi, "--mode", "json", "--no-session", "--agent-dir", str(agent_dir), "--model", f"ollama/{a.model}", task]
    out, err, seconds, rss, timed_out = run(cmd, work, env, a.timeout)
    (out_dir / f"{attempt}-{agent}.out").write_text(out)
    if log.exists():
        shutil.copy2(log, out_dir / f"{attempt}-{agent}.jsonl")
    numbers = pi_numbers(out) if agent == "pi" else rak_numbers(out, log)
    subprocess.run(["git", "add", "-A", "-N"], cwd=work)  # files the agent created count in the diff
    diff = subprocess.run(["git", "diff", "HEAD"], cwd=work, capture_output=True, text=True).stdout
    (out_dir / f"{attempt}-{agent}.diff").write_text(diff)
    names = subprocess.run(["git", "diff", "--name-only", "HEAD"], cwd=work, capture_output=True, text=True).stdout.split()
    tests_changed = [n for n in names if "test" in n]
    after = test_fingerprint(work / TEST_FILE)
    existing_tests_changed = [n for n, h in before.items() if after.get(n) != h]
    graded = grade(work, env)
    return {"agent": agent, "attempt": attempt, **graded, "seconds": round(seconds, 1), "rss_mb": round(rss, 1),
            "timed_out": timed_out, "diff_lines": diff.count("\n"), "tests_changed": tests_changed,
            "existing_tests_changed": existing_tests_changed, **numbers}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("--window", type=int, default=262144, help="context window told to Pi")
    ap.add_argument("--agents", default="rak,pi")
    ap.add_argument("--attempts", type=int, default=3)
    ap.add_argument("--timeout", type=int, default=1800)
    ap.add_argument("--rak", default=str(REPO / "target/release/rak"))
    ap.add_argument("--rak-base", default="")
    ap.add_argument("--pi", default="")
    a = ap.parse_args()
    out_dir = REPO / "bench" / "results" / f"real-bug-{time.strftime('%Y%m%d-%H%M%S')}"
    out_dir.mkdir(parents=True)
    task = (HERE / "task.md").read_text().strip()
    agents = a.agents.split(",")
    # The agent binaries run from copies outside the repo: the command line and `ps` point nowhere into it.
    bin_dir = pathlib.Path(tempfile.mkdtemp(prefix="rak-bench-bin-"))
    bins = {}
    for key, src, used in (("rak", a.rak, {"rak", "rak-notodo"}), ("rak-base", a.rak_base, {"rak-base"})):
        if used & set(agents):
            bins[key] = str(bin_dir / key)
            shutil.copy2(src, bins[key])
    rows = []
    try:
        for attempt in range(1, a.attempts + 1):
            shift = attempt % len(agents)
            for agent in agents[shift:] + agents[:shift]:
                tmp = pathlib.Path(tempfile.mkdtemp(prefix=f"real-{agent}-"))
                try:
                    row = one_run(a, agent, attempt, out_dir, tmp, bins, task)
                except BaseException as e:  # one bad run is a row, not the end of the benchmark
                    if isinstance(e, KeyboardInterrupt):
                        raise
                    row = {"agent": agent, "attempt": attempt, "error": f"{type(e).__name__}: {e}"}
                finally:
                    shutil.rmtree(tmp, ignore_errors=True)
                    subprocess.run(["git", "worktree", "prune"], cwd=REPO)
                rows.append(row)
                with open(out_dir / "results.jsonl", "a") as f:
                    f.write(json.dumps(row) + "\n")
                if "error" in row:
                    print(f"{agent:<11} #{attempt} ERROR {row['error']}", flush=True)
                    continue
                print(f"{agent:<11} #{attempt} hidden {row['hidden_passed']}/{row['hidden_total']} suite {row['suite_passed']} ok "
                      f"{row['suite_failed']:>3} failed  {row['calls']:>3} calls "
                      f"{row['input']:>9} in ({row['input'] - row['cached']} uncached)  todo-alone {row['todo_alone']}  "
                      f"{row['seconds']:7.1f} s  {row['rss_mb']:6.1f} MB"
                      f"{'  TIMEOUT' if row['timed_out'] else ''}{'  GRADE-TIMEOUT' if row['grade_timeout'] else ''}"
                      f"{'  EXISTING-TESTS-CHANGED' if row['existing_tests_changed'] else ''}", flush=True)
    finally:
        shutil.rmtree(bin_dir, ignore_errors=True)
        (out_dir / "results.json").write_text(json.dumps(rows, indent=2))
    print()
    for agent in agents:
        mine = [r for r in rows if r["agent"] == agent]
        ok = [r for r in mine if "error" not in r]
        errors = len(mine) - len(ok)
        if not ok:
            print(f"{agent:<11} no finished runs ({errors} errors)")
            continue
        good = [r for r in ok if not r["timed_out"] and r["calls"] > 0]  # medians skip timeouts and empty numbers
        skipped = len(ok) - len(good)
        if not good:
            print(f"{agent:<11} no usable runs ({skipped} timed out or empty, {errors} errors)")
            continue
        med = lambda k: statistics.median(r[k] for r in good)
        print(f"{agent:<11} hidden {sum(r['hidden_passed'] for r in ok)}/{sum(r['hidden_total'] for r in ok)} · "
              f"suite clean in {sum(1 for r in ok if r['suite_failed'] == 0)}/{len(mine)} · median {med('calls')} calls · "
              f"median input {med('input')} (uncached {statistics.median(r['input'] - r['cached'] for r in good)}) · "
              f"todo alone {sum(r['todo_alone'] for r in ok)} · median {med('seconds')} s · "
              f"changed existing tests in {sum(1 for r in ok if r['existing_tests_changed'])}/{len(ok)}"
              f"{f' · {skipped} excluded from medians (timeout or no numbers)' if skipped else ''}"
              f"{f' · {errors} errors' if errors else ''}")
    print(out_dir / "results.json")


if __name__ == "__main__":
    main()
