#!/usr/bin/env python3
"""rak variants against Pi on rak's own benchmark tasks (bench/tasks), same model through local Ollama.

Each run: a fresh copy of the task's start files in its own temp folder, a fresh home/profile for the agent, the
task text as the request, the agent's own defaults. Afterwards the hidden tests are copied in and every test case
is counted. Also recorded: model calls, input tokens (cached included), wall time, the agent process's own peak
memory, and whether any test file the task supplied was changed. The rak binaries are copied to a temp folder
outside the repo and run from there; rak's --log is written inside the run's temp folder and copied to the results
afterwards, so no path into the repo is on the agent's command line. Each row is appended to results.jsonl as soon
as it is done; a run that raises becomes a row with an `error` field. Rows that timed out or came back with no
numbers are left out of the medians (the summary says how many).

--tasks-dir picks another task folder (e.g. bench/long). When the hidden tests are named by requirement
(test_r1_..., test_r2_...), each row also gets `requirements: {"r1": [passed, total], ...}` and the summary
counts, per agent, the runs that met each requirement fully.

rak-term is the rak binary with --terminal-check (run_terminal offered; it is opt-in since the default was switched off, so rak-noterm,
the same binary as it ships, has none; before that rak itself had it on). Each rak row also has `terminal_calls` (the
run_terminal calls in its --log) and `claimed_unchecked`: the final answer says it ran or tested the program
(ran/run/tested/verified/works), the run made no run_terminal call, and not every hidden check passed. A rough
signal, not a verdict (bench/terminal/README.md).

  python3 bench/against_pi.py --model kimi-k2.6:cloud --window 262144 --attempts 2 --label cloud \
      --agents rak-base,rak,rak-notodo,pi --rak-base /path/to/main/rak --pi /path/to/pi
"""
import argparse, hashlib, json, os, pathlib, re, shutil, statistics, subprocess, sys, tempfile, threading, time

REPO = pathlib.Path(__file__).resolve().parent.parent
TASKS = REPO / "bench" / "tasks"
OLLAMA = "http://localhost:11434"
RAK_AGENTS = ("rak", "rak-base", "rak-notodo", "rak-noterm", "rak-term")
NO_TODO = "list_dir,search_files,code_map,read_file,fetch_url,write_file,edit_file,apply_patch,run_shell,use_skill,use_engine,view_image,delegate"


def file_hashes(folder):
    out = {}
    for p in folder.rglob("*.py"):
        if re.match(r"(test_.*|.*_test)\.py$", p.name):
            out[str(p.relative_to(folder))] = hashlib.sha256(p.read_bytes()).hexdigest()
    return out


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


def provider_keys():
    """The API keys from ~/.config/rak/.env, since each run gets an empty HOME."""
    keys = {}
    f = pathlib.Path.home() / ".config/rak/.env"
    for line in f.read_text().splitlines() if f.exists() else []:
        line = line.strip().removeprefix("export ").strip()
        if line.startswith("#"):
            continue
        k, sep, v = line.partition("=")
        v = v.split(" #")[0].strip().strip('"').strip("'")
        if sep and k.strip().endswith("_API_KEY") and v:
            keys[k.strip()] = v
    return keys


def rak_numbers(out, log):
    d = {}
    start = out.find("{")
    if start >= 0:
        try:
            d = json.loads(out[start:])
        except ValueError:
            d = {}  # empty or truncated --json output
    todo_alone = terminal_calls = 0
    if log.exists():
        calls_per_step, current = [], []
        for e in jsonl(log.read_text(errors="replace")):
            if e.get("event") == "model_call":
                if current:
                    calls_per_step.append(current)
                current = []
            elif e.get("event") == "tool_call":
                current.append(e.get("tool"))
                terminal_calls += e.get("tool") == "run_terminal"
        if current:
            calls_per_step.append(current)
        todo_alone = sum(1 for step in calls_per_step if step == ["todo"])
    return {"calls": d.get("turns", 0), "input": d.get("input_tokens", 0), "cached": d.get("cached_tokens", 0),
            "output": d.get("output_tokens", 0), "todo_alone": todo_alone, "outcome": d.get("outcome", "?"),
            "terminal_calls": terminal_calls, "answer": d.get("answer") or ""}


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
    return {"calls": calls, "input": inp, "cached": cached, "output": output, "todo_alone": 0, "outcome": "done" if calls else "?"}


CLAIM = re.compile(r"\b(ran|run|tested|verified|works)\b", re.I)


def claimed_unchecked(answer, terminal_calls, passed, total):
    """The final answer says the program was run or tested, no run_terminal call was made, and a hidden check failed."""
    return bool(CLAIM.search(answer or "")) and terminal_calls == 0 and passed < total


REQ_TEST = re.compile(r"test_(r\d+)_\w*")
# One line per test in `unittest -v` output: "test_r1_x (module.Class.test_r1_x) ... ok" (a docstring adds a line).
VERBOSE_LINE = re.compile(r"^(test_\w+) \([^)\n]*\)(?:\n[^\n]*)? \.\.\. (ok|FAIL|ERROR|skipped|expected failure|unexpected success)", re.M)


def by_requirement(names, outcomes):
    """{"r1": [passed, total], ...} over the requirement-named tests; `outcomes` maps a test name to True/False."""
    req = {}
    for name in names:
        m = REQ_TEST.fullmatch(name)
        if m:
            c = req.setdefault(m.group(1), [0, 0])
            c[0] += bool(outcomes.get(name))
            c[1] += 1
    return dict(sorted(req.items(), key=lambda kv: int(kv[0][1:])))


def grade(task, work):
    """-> (passed, total, requirements) for the hidden test cases. `requirements` is None unless the hidden tests
    are named test_rN_...; then it maps each requirement to [passed, total]. A timeout or an import failure counts
    every case as failed (and every requirement as 0)."""
    shutil.copytree(task / "hidden", work, dirs_exist_ok=True)
    names = [n for f in sorted((task / "hidden").glob("hidden_test*.py"))
             for n in re.findall(r"^\s*def (test_\w+)", f.read_text(), re.M)]
    declared = len(names)
    per_req = any(REQ_TEST.fullmatch(n) for n in names)
    cmd = [sys.executable, "-m", "unittest", "discover"] + (["-v"] if per_req else []) + ["-s", str(work), "-p", "hidden_test*.py"]
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, cwd=work, timeout=300)  # pty checks wait for slow programs
        stderr = r.stderr
    except subprocess.TimeoutExpired:
        stderr = ""
    # Only the last "Ran N tests" and the status line after it count: a failure message may quote other test output.
    ran = list(re.finditer(r"^Ran (\d+) tests? in", stderr, re.M))
    # A module that fails to import makes unittest run one _FailedTest: for a hidden test module that imports the
    # package, fewer tests ran than are declared; for a package that discovery imports itself, the _FailedTest shows.
    if not ran or int(ran[-1].group(1)) < declared or re.search(r"^={70}\n(?:ERROR|FAIL): \S+ \(unittest\.loader\._FailedTest", stderr, re.M):
        return 0, declared, (by_requirement(names, {}) if per_req else None)
    total = int(ran[-1].group(1))
    # Count failing test names, not failures=/errors=: a test with several failing subTests is one failed test.
    bad = len(set(re.findall(r"^={70}\n(?:ERROR|FAIL): (\S+) \(", stderr[:ran[-1].start()], re.M)))
    requirements = None
    if per_req:
        outcomes = {name: status == "ok" for name, status in VERBOSE_LINE.findall(stderr)}
        requirements = by_requirement(names, outcomes)
    return max(0, total - bad), total, requirements


def met(requirements):
    """"7/10": requirements whose hidden tests all passed, of all requirements."""
    return f"{sum(p == t for p, t in requirements.values())}/{len(requirements)}"


def one_run(a, agent, task, attempt, out_dir, tmp, bins):
    work, home = tmp / "work", tmp / "home"
    shutil.copytree(task / "start", work)
    home.mkdir()
    before = file_hashes(work)
    text = (task / "task.md").read_text().strip()
    env = {"PATH": os.path.dirname(shutil.which("node") or "/usr/bin/node") + ":" + str(pathlib.Path(sys.executable).parent) + ":/usr/local/bin:/usr/bin:/bin",
           "HOME": str(home), "NO_COLOR": "1", "TERM": "dumb"}
    if agent in RAK_AGENTS:
        env.update(provider_keys())
    log = tmp / "agent-log.jsonl"  # inside the run's temp folder, copied to the results afterwards
    base = f"{task.name}-{attempt}-{agent}"
    if agent in RAK_AGENTS:
        cmd = [bins["rak-base" if agent == "rak-base" else "rak"], "-y", "--json", "--log", str(log), "--provider", a.provider, "-m", a.model]
        if agent == "rak-notodo":
            cmd += ["--tools", NO_TODO]
        if agent == "rak-term":
            cmd.append("--terminal-check")
        cmd.append(text)
    else:
        agent_dir = home / ".pi" / "agent"
        agent_dir.mkdir(parents=True)
        (agent_dir / "models.json").write_text(json.dumps({"providers": {"ollama": {
            "baseUrl": f"{OLLAMA}/v1", "api": "openai-completions", "apiKey": "ollama",
            "models": [{"id": a.model, "contextWindow": a.window}]}}}))
        cmd = [a.pi, "--mode", "json", "--no-session", "--agent-dir", str(agent_dir), "--model", f"ollama/{a.model}", text]
    out, err, seconds, rss_mb, timed_out = run(cmd, work, env, a.timeout)
    (out_dir / f"{base}.out").write_text(out)
    (out_dir / f"{base}.err").write_text(err[-20000:])
    if log.exists():
        shutil.copy2(log, out_dir / f"{base}.jsonl")
    numbers = pi_numbers(out) if agent == "pi" else rak_numbers(out, log)
    after = file_hashes(work)
    changed_tests = [f for f, h in before.items() if after.get(f) != h]
    passed, total, requirements = grade(task, work)
    row = {"agent": agent, "task": task.name, "attempt": attempt, "passed": passed, "total": total,
           "seconds": round(seconds, 1), "rss_mb": round(rss_mb, 1), "timed_out": timed_out,
           "changed_tests": changed_tests, **numbers}
    if requirements is not None:
        row["requirements"] = requirements
    if agent in RAK_AGENTS:
        row["claimed_unchecked"] = claimed_unchecked(row.pop("answer"), row["terminal_calls"], passed, total)
    else:
        row.pop("answer", None)
    return row


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("--window", type=int, required=True, help="context window told to Pi (rak finds its own)")
    ap.add_argument("--attempts", type=int, default=1)
    ap.add_argument("--only", default="")
    ap.add_argument("--tasks-dir", default=str(TASKS), help="folder of task folders (default: bench/tasks)")
    ap.add_argument("--timeout", type=int, default=900)
    ap.add_argument("--label", default="run")
    ap.add_argument("--agents", default="rak,pi", help="from rak, rak-base, rak-notodo, rak-noterm, rak-term, pi")
    ap.add_argument("--rak", default=str(REPO / "target/release/rak"))
    ap.add_argument("--rak-base", default="")
    ap.add_argument("--pi", default="")
    ap.add_argument("--provider", default="ollama", help="rak's provider; its key is read from ~/.config/rak/.env (rak agents only)")
    a = ap.parse_args()
    agents = a.agents.split(",")
    if "pi" in agents and not a.pi:
        ap.error("--pi is required when pi is in --agents")
    if "rak-base" in agents and not a.rak_base:
        ap.error("--rak-base is required when rak-base is in --agents")
    out_dir = REPO / "bench" / "results" / f"against-pi-{a.label}-{time.strftime('%Y%m%d-%H%M%S')}"
    out_dir.mkdir(parents=True)
    tasks_dir = pathlib.Path(a.tasks_dir).resolve()
    tasks = [t for t in sorted(tasks_dir.iterdir()) if (t / "start").is_dir() and a.only in t.name]
    # The agent binaries run from copies outside the repo: the command line and `ps` point nowhere into it.
    bin_dir = pathlib.Path(tempfile.mkdtemp(prefix="rak-bench-bin-"))
    bins = {}
    for key, src, used in (("rak", a.rak, {"rak", "rak-notodo", "rak-noterm", "rak-term"}), ("rak-base", a.rak_base, {"rak-base"})):
        if used & set(agents):
            bins[key] = str(bin_dir / key)
            shutil.copy2(src, bins[key])
    rows = []
    try:
        for attempt in range(1, a.attempts + 1):
            for i, task in enumerate(tasks):
                shift = (i + attempt) % len(agents)
                for agent in agents[shift:] + agents[:shift]:
                    tmp = pathlib.Path(tempfile.mkdtemp(prefix=f"{agent}-"))
                    try:
                        row = one_run(a, agent, task, attempt, out_dir, tmp, bins)
                    except BaseException as e:  # one bad run is a row, not the end of the benchmark
                        if isinstance(e, KeyboardInterrupt):
                            raise
                        row = {"agent": agent, "task": task.name, "attempt": attempt, "error": f"{type(e).__name__}: {e}"}
                    finally:
                        shutil.rmtree(tmp, ignore_errors=True)
                    rows.append(row)
                    with open(out_dir / "results.jsonl", "a") as f:
                        f.write(json.dumps(row) + "\n")
                    if "error" in row:
                        print(f"{agent:<10} {task.name:<18} #{attempt} ERROR {row['error']}", flush=True)
                        continue
                    print(f"{agent:<10} {task.name:<18} #{attempt} {row['passed']}/{row['total']} checks  {row['calls']:>3} calls  "
                          f"{row['input']:>8} in  {row['seconds']:6.1f} s  {row['rss_mb']:6.1f} MB"
                          f"{'  TIMEOUT' if row['timed_out'] else ''}"
                          f"{'  terminal ' + str(row['terminal_calls']) if row.get('terminal_calls') else ''}"
                          f"{'  CLAIMED UNCHECKED' if row.get('claimed_unchecked') else ''}"
                          f"{'  requirements met ' + met(row['requirements']) if 'requirements' in row else ''}"
                          f"{'  CHANGED TESTS ' + str(row['changed_tests']) if row['changed_tests'] else ''}", flush=True)
    finally:
        shutil.rmtree(bin_dir, ignore_errors=True)
        (out_dir / "results.json").write_text(json.dumps(rows, indent=2))
    print()
    for agent in agents:
        mine = [r for r in rows if r["agent"] == agent]
        ok = [r for r in mine if "error" not in r]
        errors = len(mine) - len(ok)
        good = [r for r in ok if not r["timed_out"] and r["calls"] > 0]  # medians skip timeouts and empty numbers
        skipped = len(ok) - len(good)
        if not good:
            print(f"{agent:<10} no usable runs ({skipped} timed out or empty, {errors} errors)")
            continue
        med = lambda k: statistics.median(r[k] for r in good)
        print(f"{agent:<10} checks {sum(r['passed'] for r in ok)}/{sum(r['total'] for r in ok)} · "
              f"median {med('seconds')} s · median input {med('input')} "
              f"(uncached {statistics.median(r['input'] - r['cached'] for r in good)}) · median calls {med('calls')} · "
              f"todo alone {sum(r['todo_alone'] for r in ok)} · "
              f"run_terminal calls {sum(r.get('terminal_calls', 0) for r in ok)} in {sum(1 for r in ok if r.get('terminal_calls'))} runs · "
              f"claimed unchecked {sum(1 for r in ok if r.get('claimed_unchecked'))} · median peak {med('rss_mb')} MB · "
              f"tests changed in {sum(1 for r in ok if r['changed_tests'])} runs · timeouts {sum(r['timed_out'] for r in ok)}"
              f"{f' · {skipped} excluded from medians (timeout or no numbers)' if skipped else ''}"
              f"{f' · {errors} errors' if errors else ''}")
        graded = [r for r in ok if "requirements" in r]
        if graded:
            keys = sorted({k for r in graded for k in r["requirements"]}, key=lambda k: int(k[1:]))
            full = lambda r, k: k in r["requirements"] and r["requirements"][k][0] == r["requirements"][k][1]
            print(f"{'':<10} runs meeting each requirement fully (of {len(graded)}): "
                  + " ".join(f"{k} {sum(full(r, k) for r in graded)}" for k in keys))
    print(out_dir / "results.json")


if __name__ == "__main__":
    main()
