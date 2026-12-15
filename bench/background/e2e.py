"""End-to-end check of background helpers: drives target/debug/rak's chat in a pseudo-terminal against
fake_model.py and checks what is on screen and what the model is sent. See README.md.

    python3 bench/background/e2e.py          # from the repo root (or anywhere)

Prints PASS/FAIL per step; exits 1 on any failure.
"""
import json, os, re, shutil, socket, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, "bench", "terminal"))
import ptycheck  # noqa: E402

LABEL = "check every link in docs/"
NOTE = "● a background helper finished; its answer goes with your next message, or by itself if you clear the line"
ANSI = re.compile(r"\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b[()][0-9A-Za-z]|\x1b[@-Z\\-_]")
results = []


def note_fills(rows, note_at, at, cols):
    """The note starts at row `note_at` and fills the rows down to the prompt (row `at`), wrapped at `cols`;
    anything left between is blank or a rule."""
    if not 0 <= note_at < at:
        return False
    text, i = rows[note_at], note_at + 1
    while len(text.rstrip()) < len(NOTE) and i < at:
        text, i = text.ljust(cols) + rows[i], i + 1
    return text.rstrip() == NOTE and all(not x.strip() or x.startswith("──") for x in rows[i:at])


def step(name, ok, detail=""):
    results.append((name, bool(ok)))
    if os.environ.get("SHOW") and detail:
        print(detail)
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + (f"\n      {detail}" if detail and not ok else ""), flush=True)
    return ok


class Run:
    def __init__(self, session, log):
        self.s, self.log = session, log

    def entries(self):
        """What the chat sent the model (rak's guesses of the next request left out)."""
        if not os.path.exists(self.log):
            return []
        with open(self.log) as f:
            return [e for e in map(json.loads, f) if not e.get("suggest")]

    def mark(self):
        return len(self.s.raw), len(self.entries())

    def new_text(self, mark):
        """What rak printed since `mark`, without escape sequences."""
        return ANSI.sub("", bytes(self.s.raw[mark[0]:]).decode("utf-8", "replace"))

    def wait_new(self, text, mark, seconds=10.0):
        """True once `text` is printed after `mark` (keeps reading the terminal while it waits)."""
        self.s._read_until(lambda: text in self.new_text(mark), seconds)
        return text in self.new_text(mark)

    def wait_request(self, mark, check, seconds=10.0):
        """The first request to the main model after `mark` that `check` accepts, or None."""
        end = time.time() + seconds
        while time.time() < end:
            for e in self.entries()[mark[1]:]:
                if not e["helper"] and check(e):
                    return e
            self.s._read_once(0.05)
        return None


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def prompt_line(screen):
    """Index of the last row the prompt (❯) is on."""
    rows = screen.split("\n")
    found = [i for i, r in enumerate(rows) if r.startswith("❯")]
    return (found[-1] if found else -1), rows


def scenario(r):
    s = r.s
    # 2. First run in a fresh HOME: rak offers to ask about the person. Answer no.
    if s.wait_for(r"Tell rak about yourself.*\[y/N\]", 5):
        s.send("n\r")
    step("2. the chat starts and shows its prompt", s.wait_for(r"^❯", 10), s.screen())

    # Idle prompt, no helpers: nothing is drawn again (no flicker).
    s.settle(quiet=0.5)
    before, screen = len(s.raw), s.screen()
    s._read_until(lambda: False, 1.2)
    step("idle prompt with no helpers: nothing redrawn over 1.2 s", len(s.raw) == before and s.screen() == screen,
         f"{len(s.raw) - before} bytes printed")

    # 3. A helper starts in the background.
    m = r.mark()
    s.send("check links in the background\r", settle=False)
    ok = r.wait_new("STARTED-OK", m) and s.wait_for(r"1 helper working · /helpers", 5)
    step("3. STARTED-OK; the footer shows '1 helper working · /helpers'", ok, s.screen())

    # 4. A request while it works carries a note that it runs.
    m = r.mark()
    s.send("quick question\r", settle=False)
    e = r.wait_request(m, lambda e: e["last_user"].startswith("quick question"))
    ok = r.wait_new("PLAIN-ANSWER", m) and e and f'(Background helpers still running: 1 "{LABEL}"' in e["last_user"]
    step("4. PLAIN-ANSWER; the request says the helper is still running", ok, e and e["last_user"])

    # 5. It ends while the prompt is empty: reported by itself, nothing typed.
    m = r.mark()
    ok = r.wait_new("REPORTED-OK", m, 10)
    shown = r.wait_new(f"● helper 1 finished: {LABEL} · ", m, 1)
    e = r.wait_request(m, lambda e: "Background helper" in e["last_user"], 1)
    helper = [x for x in r.entries() if x["helper"]]
    sent = e and f'Background helper 1 ("{LABEL}") finished. Its answer:' in e["last_user"] and \
        "HELPER-ANSWER" in e["last_user"]
    step("5. REPORTED-OK with nothing typed; '● helper 1 finished: …' shown; the answer was sent",
         ok and shown and sent, f"ok={ok} shown={shown} sent={e and e['last_user']!r}")
    if e and helper:
        late = e["time"] - helper[0]["time"]
        step(f"5b. delivered {late:.2f} s after the helper ended (within ~1 s)", late <= 1.2)
    s.settle(quiet=0.5)
    step("5c. the footer no longer shows a helper working", "helper working" not in s.screen(), s.screen())

    # 6. It ends while something is typed: a note, the typed text kept, the answer goes with the next request.
    m = r.mark()
    s.send("again in the background\r", settle=False)
    step("6a. STARTED-OK for a second helper", r.wait_new("STARTED-OK", m) and s.wait_for("1 helper working", 5))
    s.settle(quiet=0.5)
    s.send("half", settle=False)
    m = r.mark()
    noted = r.wait_new("its answer goes with your next message", m, 10)
    s.settle(quiet=0.5)
    at, rows = prompt_line(s.screen())
    note_at = max((i for i, x in enumerate(rows) if "● a background helper finished" in x), default=-1)
    kept = at >= 0 and rows[at].rstrip().endswith("half")
    above = note_fills(rows, note_at, at, s.cols)
    step("6b. the note (two rows at 80 columns) shows above the prompt; 'half' is still on the prompt line",
         noted and kept and above,
         s.screen())
    step("6c. the footer was redrawn when the helper ended (no 'helper working')", "helper working" not in s.screen(),
         s.screen())
    m = r.mark()
    s.send(" typed\r", settle=False)
    e = r.wait_request(m, lambda e: e["last_user"].startswith("half typed"))
    ok = e and "(Also, from rak, not typed by the person:)" in e["last_user"] and "Background helper 2" in e["last_user"]
    step("6d. the request starts with 'half typed' and carries rak's text after it", ok, e and e["last_user"])
    r.wait_new("REPORTED-OK", m)
    s.settle(quiet=0.5)

    # 7. /helpers lists them.
    m = r.mark()
    s.send("/helpers\r")
    s.settle(quiet=0.5)
    step("7. /helpers lists '1  check every link in docs/  done, reported'",
         f"1  {LABEL}  done, reported" in r.new_text(m), r.new_text(m))

    # 7b. The note when the typed line wraps over two rows.
    m = r.mark()
    s.send("wrap in the background\r", settle=False)
    r.wait_new("STARTED-OK", m)
    s.settle(quiet=0.5)
    long = "please also look through every page under docs and tell me which ones are out of date ok"
    s.send(long, settle=False)
    m = r.mark()
    noted = r.wait_new("its answer goes with your next message", m, 10)
    s.settle(quiet=0.5)
    at, rows = prompt_line(s.screen())
    joined = ""
    if at >= 0:
        joined = rows[at][2:].ljust(s.cols - 2) + (rows[at + 1] if at + 1 < len(rows) else "")
    note_at = max((i for i, x in enumerate(rows) if "● a background helper finished" in x), default=-1)
    once = sum("● a background helper finished" in x for x in rows) == 1
    clean = all(long[:20] not in x for x in rows[:at])  # no leftover copy of the typed line above the prompt
    step("7b. a two-row typed line: the note once, above the prompt; the line intact, no leftovers",
         noted and once and 0 <= note_at < at and joined.rstrip() == long and clean, s.screen())
    m = r.mark()
    s.send("\r", settle=False)
    r.wait_new("REPORTED-OK", m)
    s.settle(quiet=0.5)

    # 7c. A delivery can't start background work: the model tries, rak refuses, the report ends normally.
    m = r.mark()
    s.send("retry in the background\r", settle=False)
    step("7c. STARTED-OK for a helper whose answer asks to retry", r.wait_new("STARTED-OK", m) and
         s.wait_for("1 helper working", 5))
    s.settle(quiet=0.5)
    m = r.mark()
    reported = r.wait_new("REPORTED-AFTER-REFUSAL", m, 10)
    tried = r.wait_request(m, lambda e: e["answer"] == "delegate" and "RETRY-ME" in e["last_user"], 1)
    e = r.wait_request(m, lambda e: e["answer"] == "REPORTED-AFTER-REFUSAL", 1)
    step("7d. on delivery the model tries to start background work again; the refusal reached it",
         tried and e and e.get("refused"), e)
    s.settle(quiet=0.5)
    shown = r.new_text(m)
    started = len([x for x in r.entries()[m[1]:] if x["helper"] and "RETRY-ME" not in x["last_user"]])
    step("7e. nothing started: no 'Started helper', no helper request, no helper working in the footer",
         "Started helper" not in shown and started == 0 and "helper working" not in s.screen(), s.screen())
    after = [x for x in r.entries()[m[1]:] if not x["helper"]][-1:]
    step("7f. the delivery ends normally: REPORTED-AFTER-REFUSAL is the last answer (not asked to fix the refusal), "
         "the prompt back",
         reported and after and after[0]["answer"] == "REPORTED-AFTER-REFUSAL" and "asked to fix it" not in shown
         and s.wait_for(r"^❯", 3), s.screen())

    # 8. Quitting while one works asks first; "n" stays, "y" quits.
    m = r.mark()
    s.send("slow in the background\r", settle=False)
    r.wait_new("STARTED-OK", m)
    s.settle(quiet=0.5)
    before, screen = len(s.raw), s.screen()
    s._read_until(lambda: False, 1.2)
    step("idle prompt while a helper works: nothing redrawn over 1.2 s", len(s.raw) == before and s.screen() == screen,
         f"{len(s.raw) - before} bytes printed")
    question = "1 helper is still working; quitting stops it. Quit? [y/N]"
    m = r.mark()
    s.send(b"\x04", settle=False)
    asked = r.wait_new(question, m, 5)
    s.settle(quiet=0.5)
    own_line = any(x.strip() == question for x in s.screen().split("\n"))
    step("8a. Ctrl-D asks '1 helper is still working; quitting stops it. Quit? [y/N]' on its own line",
         asked and own_line, s.screen())
    m = r.mark()
    s.send("n\r")
    s.settle(quiet=0.5)
    step("8b. answering n keeps the chat (the prompt is back, rak still running)",
         s.code is None and s.wait_for(r"^❯", 3) and "1 helper working" in s.screen(), s.screen())
    m = r.mark()
    s.send(b"\x04", settle=False)
    r.wait_new(question, m, 5)
    started = time.time()
    s.send("y\r", settle=False)
    code = s.wait_exit(3)
    step(f"8c. answering y quits with 0 within 3 s (took {time.time() - started:.1f} s)", code == 0, f"exit {code}")


def main():
    if not step("1. cargo build", subprocess.run(["cargo", "build"], cwd=REPO).returncode == 0):
        return 1
    root = tempfile.mkdtemp(prefix="rak-bg-")
    home, project = os.path.join(root, "home"), os.path.join(root, "project")
    os.makedirs(home)
    os.makedirs(os.path.join(project, "docs"))
    log, port = os.path.join(root, "requests.jsonl"), free_port()
    server = subprocess.Popen([sys.executable, os.path.join(HERE, "fake_model.py"), str(port), log])
    session = None
    try:
        for _ in range(50):
            try:
                socket.create_connection(("127.0.0.1", port), 0.1).close()
                break
            except OSError:
                time.sleep(0.1)
        rak = os.path.join(REPO, "target", "debug", "rak")
        env = {"HOME": home, "TERM": "xterm-256color", "RAK_TEST_HELPER_LIMIT": "3"}
        session = ptycheck.Session([rak, "-m", "test-model", "--base-url", f"http://127.0.0.1:{port}/v1"], project,
                                   env=env)
        scenario(Run(session, log))
    except Exception as exc:  # a crash in the script is a failure too
        step(f"the script ran to the end ({type(exc).__name__}: {exc})", False)
        if session:
            print(session.screen())
    finally:
        if session:
            session.close()
        server.kill()
        server.wait()
        if os.environ.get("KEEP"):
            print("kept", root)
        else:
            shutil.rmtree(root, ignore_errors=True)
    failed = [n for n, ok in results if not ok]
    print(f"\n{len(results) - len(failed)}/{len(results)} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
