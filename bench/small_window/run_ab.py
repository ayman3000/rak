#!/usr/bin/env python3
"""Runs rak alpha.72 and the small-window build alternately, one run each in turn, with the ledger bundle's own runner.

Run it from the folder that holds run_benchmark.py (a fresh copy of the bundle: it makes rak-1, rak-2, ... there):

  python3 run_ab.py --alpha72 /path/rak-alpha.72-linux-aarch64 --branch /path/rak-branch-linux-aarch64 --runs 3

Each run is run_benchmark.run("rak", n) with RAK pointed at one binary, so the sandbox, the proxy, the 8,192 window,
the prompt, the grading and the log (rak-<n>/home/rak.jsonl) are exactly the bundle's. Runs 1, 2, 3, ... alternate
alpha.72, branch, branch, alpha.72, alpha.72, branch, ... (the order flips every round, so neither always goes first).
Writes ab-scores.json (which binary each run was) and prints, per run, hidden checks out of 15 and the totals.
"""
import argparse, json, pathlib, sys

sys.path.insert(0, str(pathlib.Path.cwd()))
import run_benchmark as rb  # noqa: E402

HIDDEN = 15  # hidden checks per run in the ledger task


def summaries(log):
    n = 0
    if log.exists():
        for line in log.read_text(errors="replace").splitlines():
            try:
                n += "context is full: summarizing" in json.loads(line).get("note", "")
            except ValueError:
                pass
    return n


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--alpha72", required=True)
    ap.add_argument("--branch", required=True)
    ap.add_argument("--runs", type=int, default=3, help="runs per binary (3 to 5)")
    a = ap.parse_args()
    bins = {"alpha72": pathlib.Path(a.alpha72).expanduser().resolve(), "branch": pathlib.Path(a.branch).expanduser().resolve()}
    for path in bins.values():
        if not path.is_file():
            raise SystemExit(f"{path} is not a file")
    rows, n = [], 0
    for rnd in range(a.runs):
        order = ["alpha72", "branch"] if rnd % 2 == 0 else ["branch", "alpha72"]
        for label in order:
            n += 1
            rb.RAK = bins[label]
            result = rb.run("rak", n)
            row = {"run": n, "binary": label, "dir": f"rak-{n}", "hidden_passed": result.get("hidden_passed"),
                   "public_passed": result.get("public_passed"), "model_requests": result.get("model_requests"),
                   "tool_calls": result.get("tool_calls"), "wall_seconds": result.get("wall_seconds"),
                   "summaries": summaries(rb.ROOT / f"rak-{n}" / "home" / "rak.jsonl"),
                   "rejected_requests": sum(1 for r in json.loads((rb.ROOT / f"rak-{n}" / "requests.json").read_text()) if r.get("error"))}
            rows.append(row)
            (rb.ROOT / "ab-scores.json").write_text(json.dumps(rows, indent=2))
    print()
    for r in rows:
        print(f"run {r['run']} {r['binary']:<8} hidden {r['hidden_passed']}/{HIDDEN}  public {r['public_passed']}/2  "
              f"model calls {r['model_requests']}  summaries {r['summaries']}  refused requests {r['rejected_requests']}  "
              f"{r['wall_seconds']} s  ({r['dir']})")
    for label in bins:
        mine = [r for r in rows if r["binary"] == label]
        print(f"TOTAL {label}: hidden checks {sum(r['hidden_passed'] or 0 for r in mine)} out of {HIDDEN * len(mine)} "
              f"({len(mine)} runs), model calls {sum(r['model_requests'] or 0 for r in mine)}, "
              f"summaries {sum(r['summaries'] for r in mine)}, refused requests {sum(r['rejected_requests'] for r in mine)}")


if __name__ == "__main__":
    main()
