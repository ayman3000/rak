#!/usr/bin/env python3
"""Reads rak `--log` JSONL files and says, per run, what a small context window cost.

  python3 analyze.py results/*/home/rak.jsonl            # one table row per run, then totals
  python3 analyze.py --reads results/rak-2/home/rak.jsonl  # also every read_file call

Per run: model calls, context summaries, notes about dropped / shortened tool outputs, requests the server refused
for being too long (every one, whether rak shrank the conversation and asked again or the run ended there), whether
the run stopped with rak's "window is too small" diagnostic, seconds, tool calls, and every read_file call with its range, the size of its result in
characters (counted from the tool_result text, so logs from older builds work too) and a class:

  first       the first read of that path
  next part   starts where the previous read of that path ended
  re-read (after summary)   overlaps an earlier read of that path, and a summary happened since that read
  re-read     overlaps an earlier read of that path, no summary since
  other       a different, non-adjacent part of the file

Only the standard library is used. Completion is not in the log: score the work with the task's own tests.
"""
import json, re, statistics, sys

CLASSES = ("first", "next part", "re-read (after summary)", "re-read", "other")
# rak's note on each "too long" answer it handles (shrink, then ask again).
OVERFLOW_NOTE = "the model says the conversation is too long"
# A run that ended on a server's "too long" answer.
REFUSED_ERROR = re.compile(r"exceeds the available context|exceed.*context|context size|context.length|too long for the model", re.I)
TOO_SMALL = re.compile(r"window is too small for this step")


def events(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            try:
                yield json.loads(line)
            except ValueError:
                pass


def span(args, result):
    """(unit, start, end) of what a read_file call returned. Lines are inclusive 1-based; characters are offsets."""
    m = re.match(r"\[lines (\d+)[–-](\d+) of \d+", result or "")
    if m:
        return ("lines", int(m.group(1)), int(m.group(2)))
    if "start_line" in args and not m:
        first = int(args["start_line"] or 1)
        return ("lines", first, first)  # past the end of the file, or an error
    start = int(args.get("offset") or 0)
    # A read cut short says where it ended: "… [truncated at END/TOTAL chars — call again with offset END]".
    cut = re.search(r"\n… \[truncated at (\d+)/\d+ chars", result or "")
    if cut:
        return ("chars", start, int(cut.group(1)))
    body = re.sub(r"\n\[(Returned|Output|\.\.\.|…).*\]\s*$", "", result or "", flags=re.S)
    return ("chars", start, start + len(body))


def classify(path, sp, history, summaries_now):
    """history: earlier reads of this path as (span, summaries_at_that_time)."""
    if not history:
        return "first"
    unit, start, end = sp
    same = [(s, n) for s, n in history if s[0] == unit]
    slack = 0 if unit == "lines" else 200  # the result may carry a note after the text
    last = same[-1][0] if same else None
    if last and abs(start - (last[2] + (1 if unit == "lines" else 0))) <= slack:
        return "next part"
    for (_, s0, e0), at in same:
        if start < e0 and s0 < end if unit == "chars" else start <= e0 and s0 <= end:
            return "re-read (after summary)" if summaries_now > at else "re-read"
    return "other"


def analyze(path):
    run = {"file": path, "model_calls": 0, "tool_calls": 0, "summaries": 0, "dropped": 0, "shortened": 0,
           "refused": 0, "too_small": 0, "seconds": None, "outcome": "", "error": "", "reads": []}
    pending = None  # the read_file call waiting for its result
    history = {}
    start_time = last_time = None
    after_overflow_note = None  # events since rak's latest overflow note (None: no note yet)
    for e in events(path):
        ev = e.get("event")
        if after_overflow_note is not None and ev != "finish":
            after_overflow_note += 1
        if e.get("time"):
            start_time = start_time or e["time"]
            last_time = e["time"]
        if ev == "model_call":
            run["model_calls"] += 1
        elif ev == "tool_call":
            run["tool_calls"] += 1
            pending = e if e.get("tool") == "read_file" else None
        elif ev == "tool_result" and e.get("tool") == "read_file" and pending is not None:
            args = pending.get("arguments") or {}
            result = e.get("result") or ""
            p = str(args.get("path", ""))
            sp = span(args, result)
            klass = classify(p, sp, history.get(p, []), run["summaries"])
            history.setdefault(p, []).append((sp, run["summaries"]))
            rng = f"{sp[0]} {sp[1]}-{sp[2]}"
            run["reads"].append({"path": p, "args": {k: args[k] for k in ("offset", "limit", "start_line", "end_line") if k in args},
                                 "range": rng, "chars": len(result), "class": klass})
            pending = None
        elif ev == "note":
            n = e.get("note", "")
            if n.startswith("context is full: summarizing"):
                run["summaries"] += 1
            if "dropped" in n:
                run["dropped"] += int(re.search(r"dropped (\d+)", n).group(1))
            if "shortened" in n:
                run["shortened"] += int(re.search(r"shortened (\d+)", n).group(1))
            if n.startswith(OVERFLOW_NOTE):
                run["refused"] += 1
                after_overflow_note = 0
        elif ev == "finish":
            run["seconds"] = e.get("seconds")
            run["outcome"] = e.get("outcome", "")
            run["error"] = e.get("error") or ""
            if e.get("input_tokens") is not None:
                run["input_tokens"] = e["input_tokens"]
    # A run that ended on a "too long" answer: that answer is a refusal of its own unless it is the one rak's
    # latest note was about, with nothing after it (rak could not shrink, so it did not ask again). Not seen:
    # a retry after rak only dropped old outputs, which logs no note of its own (normal windows only).
    if run["error"] and REFUSED_ERROR.search(run["error"]) and after_overflow_note != 0:
        run["refused"] += 1
    if TOO_SMALL.search(run["error"]):
        run["too_small"] = 1
    if run["seconds"] is None and start_time and last_time:
        run["seconds"] = round(last_time - start_time, 1)
    return run


def main(argv):
    show_reads = "--reads" in argv
    paths = [a for a in argv if not a.startswith("--")]
    if not paths:
        print(__doc__)
        return 2
    runs = [analyze(p) for p in paths]
    head = ["run", "calls", "tools", "sum", "drop", "short", "refused", "too small", "secs", "reads"] + list(CLASSES) + ["avg chars", "max chars", "outcome"]
    rows = []
    for r in runs:
        counts = {c: sum(x["class"] == c for x in r["reads"]) for c in CLASSES}
        sizes = [x["chars"] for x in r["reads"]]
        name = r["file"].replace("/home/rak.jsonl", "").replace("/rak.jsonl", "").split("/")[-1] if "/" in r["file"] else r["file"]
        rows.append([name, r["model_calls"], r["tool_calls"], r["summaries"], r["dropped"], r["shortened"], r["refused"], r["too_small"],
                     "" if r["seconds"] is None else r["seconds"], len(r["reads"])] + [counts[c] for c in CLASSES]
                    + [round(statistics.mean(sizes)) if sizes else 0, max(sizes, default=0), r["outcome"]])
    widths = [max(len(str(x)) for x in col) for col in zip(head, *rows)]
    for line in [head] + rows:
        print("  ".join(str(x).ljust(w) for x, w in zip(line, widths)).rstrip())
    print()
    print("totals over %d run(s): calls %d, tool calls %d, summaries %d, dropped %d, shortened %d, refused requests %d, stopped too small %d, reads %d"
          % (len(runs), sum(r["model_calls"] for r in runs), sum(r["tool_calls"] for r in runs), sum(r["summaries"] for r in runs),
             sum(r["dropped"] for r in runs), sum(r["shortened"] for r in runs), sum(r["refused"] for r in runs),
             sum(r["too_small"] for r in runs), sum(len(r["reads"]) for r in runs)))
    if len(runs) > 1:
        print("median calls %s, median summaries %s" % (statistics.median(r["model_calls"] for r in runs),
                                                          statistics.median(r["summaries"] for r in runs)))
    if show_reads:
        for r in runs:
            print("\n" + r["file"])
            for i, x in enumerate(r["reads"], 1):
                print("  %2d %-24s %-18s %6d chars  %s  %s" % (i, x["class"], x["range"], x["chars"], x["path"], x["args"] or ""))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
