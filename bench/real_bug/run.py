#!/usr/bin/env python3
"""A real bug in a medium project: rak v0.1.0-alpha.47 (about 30,000 lines of Rust), where apply_patch drops
a removed "-- comment" line. Each agent gets a clean copy, the symptom and a reproducer (no file names),
and its own defaults. Afterwards a hidden test (bench/real_bug/hidden.rs) goes into src/tools/patch.rs and
the library's tests run.

  python3 bench/real_bug/run.py --model kimi-k2.6:cloud --attempts 3 --agents rak-base,rak,rak-notodo,pi \
      --rak target/release/rak --rak-base /path/to/main/rak --pi /path/to/pi
"""
import argparse, json, os, pathlib, re, shutil, statistics, subprocess, sys, tempfile, threading, time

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
    stop.set()
    t.join()
    return out, err, time.time() - started, box[0] / 1024, timed_out


def rak_numbers(out, log):
    start = out.find("{")
    d = json.loads(out[start:]) if start >= 0 else {}
    todo_alone = 0
    if log.exists():
        calls_per_step, current = [], []
        for line in log.read_text().splitlines():
            e = json.loads(line)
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


def grade(work, target):
    with open(work / "src/tools/patch.rs", "a") as f:
        f.write((HERE / "hidden.rs").read_text())
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    hidden = subprocess.run(["cargo", "test", "-q", "--lib", "hidden_real_bug"], cwd=work, env=env, capture_output=True, text=True, timeout=1800)
    passed = len(re.findall(r"test tools::patch::hidden_real_bug::\S+ \.\.\. ok", hidden.stdout))
    m = re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", hidden.stdout)
    hidden_passed, hidden_total = (int(m.group(1)), int(m.group(1)) + int(m.group(2))) if m else (passed, 4)
    suite = subprocess.run(["cargo", "test", "-q", "--lib", "--", "--skip", "hidden_real_bug"], cwd=work, env=env, capture_output=True, text=True, timeout=3600)
    s = re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", suite.stdout)
    suite_failed = int(s.group(2)) if s else -1  # -1: didn't build
    return hidden_passed, hidden_total, suite_failed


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
    target = pathlib.Path(tempfile.gettempdir()) / "rak-real-bug-target"
    task = (HERE / "task.md").read_text().strip()
    agents = a.agents.split(",")
    rows = []
    for attempt in range(1, a.attempts + 1):
        shift = attempt % len(agents)
        for agent in agents[shift:] + agents[:shift]:
            tmp = pathlib.Path(tempfile.mkdtemp(prefix=f"real-{agent}-"))
            work, home = tmp / "work", tmp / "home"
            home.mkdir()
            subprocess.run(["git", "worktree", "add", "-q", "--detach", str(work), REV], cwd=REPO, check=True)
            shutil.rmtree(work / ".git", ignore_errors=True)  # the agent sees a plain folder, no history to read the fix from
            (work / ".git").unlink(missing_ok=True)
            subprocess.run(["git", "init", "-q"], cwd=work)
            subprocess.run(["git", "add", "-A"], cwd=work)
            subprocess.run(["git", "-c", "user.name=bench", "-c", "user.email=bench@example.invalid", "commit", "-q", "-m", "start"], cwd=work)
            node = os.path.dirname(shutil.which("node") or "/usr/bin/node")
            env = {"PATH": f"{node}:{os.environ['PATH']}", "HOME": str(home), "NO_COLOR": "1", "TERM": "dumb",
                   "CARGO_TARGET_DIR": str(target), "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(pathlib.Path.home() / ".rustup")),
                   "CARGO_HOME": os.environ.get("CARGO_HOME", str(pathlib.Path.home() / ".cargo"))}
            log = out_dir / f"{attempt}-{agent}.jsonl"
            if agent in ("rak", "rak-base", "rak-notodo"):
                binary = a.rak_base if agent == "rak-base" else a.rak
                cmd = [binary, "-y", "--json", "--log", str(log), "--provider", "ollama", "-m", a.model]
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
            numbers = pi_numbers(out) if agent == "pi" else rak_numbers(out, log)
            tests_changed = subprocess.run(["git", "diff", "--stat", "HEAD", "--", "tests", "src/**/tests*"], cwd=work, capture_output=True, text=True).stdout.strip()
            diff = subprocess.run(["git", "diff", "HEAD"], cwd=work, capture_output=True, text=True).stdout
            hidden_passed, hidden_total, suite_failed = grade(work, target)
            row = {"agent": agent, "attempt": attempt, "hidden_passed": hidden_passed, "hidden_total": hidden_total,
                   "suite_failed": suite_failed, "seconds": round(seconds, 1), "rss_mb": round(rss, 1), "timed_out": timed_out,
                   "diff_lines": diff.count("\n"), "tests_changed": tests_changed, **numbers}
            rows.append(row)
            (out_dir / f"{attempt}-{agent}.out").write_text(out)
            (out_dir / f"{attempt}-{agent}.diff").write_text(diff)
            print(f"{agent:<11} #{attempt} hidden {hidden_passed}/{hidden_total} suite-failed {suite_failed:>3}  {numbers['calls']:>3} calls "
                  f"{numbers['input']:>9} in ({numbers['input'] - numbers['cached']} uncached)  todo-alone {numbers['todo_alone']}  "
                  f"{seconds:7.1f} s  {rss:6.1f} MB{'  TIMEOUT' if timed_out else ''}", flush=True)
            shutil.rmtree(tmp, ignore_errors=True)
            subprocess.run(["git", "worktree", "prune"], cwd=REPO)
    (out_dir / "results.json").write_text(json.dumps(rows, indent=2))
    print()
    for agent in agents:
        mine = [r for r in rows if r["agent"] == agent]
        med = lambda k: statistics.median(r[k] for r in mine)
        print(f"{agent:<11} hidden {sum(r['hidden_passed'] for r in mine)}/{sum(r['hidden_total'] for r in mine)} · "
              f"suite clean in {sum(1 for r in mine if r['suite_failed'] == 0)}/{len(mine)} · median {med('calls')} calls · "
              f"median input {med('input')} (uncached {statistics.median(r['input'] - r['cached'] for r in mine)}) · "
              f"todo alone {sum(r['todo_alone'] for r in mine)} · median {med('seconds')} s")
    print(out_dir / "results.json")


if __name__ == "__main__":
    main()
