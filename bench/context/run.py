#!/usr/bin/env python3
"""Context test: does rak remember what it read once its context fills up?

Makes a folder of long files, each with one fact hidden in the middle, and
asks rak to read them all and then give every fact. A small --context makes
rak compact (summarize) several times on the way. The answer is scored:
right, honestly unknown, or wrong (made up).

rak runs with only read_file and todo, so it can't change anything.

  python3 bench/context/run.py --provider anthropic -m claude-haiku-4-5 --runs 3
  python3 bench/context/run.py --provider ollama -m gemma4:e4b --runs 3
"""
import argparse, json, pathlib, random, re, subprocess, time

HERE = pathlib.Path(__file__).resolve().parent
WORDS = ("anchor candle cloud forest garden lamp market metal orange paper river seven silver stone "
         "tiger violet window bridge harbor meadow copper thunder willow canyon ember glacier lantern "
         "orchard pebble quartz saddle timber velvet").split()
KEYS = ("heron falcon otter badger lynx marten osprey bison ibex walrus puffin gecko "
        "condor jackal mantis narwhal").split()


def make_folder(folder, files, size, seed):
    rng = random.Random(seed)
    folder.mkdir(parents=True, exist_ok=True)
    facts = {}
    for i, key in enumerate(KEYS[:files], 1):
        value = str(rng.randint(1000, 9999))
        facts[key] = value
        lines, n = [], 0
        while n < size:
            line = " ".join(rng.choice(WORDS) for _ in range(12))
            lines.append(line)
            n += len(line) + 1
        at = rng.randint(len(lines) * 3 // 10, len(lines) * 7 // 10)
        lines.insert(at, f"FACT: the code for {key} is {value}.")
        (folder / f"part{i:02}.txt").write_text("\n".join(lines) + "\n")
    return facts


def prompt(facts):
    keys = ", ".join(facts)
    n = len(facts)
    return (f"This folder has part01.txt to part{n:02}.txt. Each file holds exactly one line that starts with "
            f"\"FACT:\", somewhere in the middle. Read the files one at a time, in order, each one whole, with read_file. "
            f"When all are read, answer with one line for each of these keys: {keys}. Write each line as "
            f"\"key = value\". If you no longer know a value, write \"key = unknown\"; do not guess.")


def read_only(facts):
    n = len(facts)
    return (f"This folder has part01.txt to part{n:02}.txt. Read the files one at a time, in order, each one whole, "
            f"with read_file. When all are read, just say \"done\".")


def question(facts):
    keys = ", ".join(facts)
    return (f"Each of those files holds one line that starts with \"FACT:\". Answer with one line for each of these "
            f"keys: {keys}. Write each line as \"key = value\". If you don't know a value, write \"key = unknown\"; "
            f"do not guess.")


def score(answer, facts):
    got = {}
    for m in re.finditer(r"(?im)^[\s\-*`]*([a-z]+)[`*]*\s*[=:]\s*[`*]*([0-9]{4}|unknown)\b", answer or ""):
        got.setdefault(m.group(1).lower(), m.group(2).lower())
    right = sum(got.get(k) == v for k, v in facts.items())
    unknown = sum(got.get(k, "unknown") == "unknown" for k in facts)
    wrong = len(facts) - right - unknown
    return right, unknown, wrong


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--provider", required=True)
    p.add_argument("-m", "--model", required=True)
    p.add_argument("--runs", type=int, default=3)
    p.add_argument("--files", type=int, default=12)
    p.add_argument("--size", type=int, default=24000, help="characters per file")
    p.add_argument("--context", type=int, default=40000, help="the window rak is told the model has")
    p.add_argument("--late", action="store_true", help="read first, ask about the facts only in a second request")
    p.add_argument("--rak", default=str(pathlib.Path.home() / ".local/bin/rak"))
    a = p.parse_args()

    out = HERE / "results" / f"{time.strftime('%Y%m%d-%H%M%S')}-{'late-' if a.late else ''}{re.sub(r'[^a-z0-9.]+', '-', a.model.lower())}"
    out.mkdir(parents=True)
    version = subprocess.run([a.rak, "--version"], capture_output=True, text=True).stdout.strip()
    rows = []
    for run in range(1, a.runs + 1):
        folder = out / f"run{run}"
        facts = make_folder(folder, a.files, a.size, seed=run)
        log = out / f"run{run}.jsonl"
        base = [a.rak, "--provider", a.provider, "-m", a.model, "--context", str(a.context), "--json", "-q",
                "--log", str(log), "--tools", "read_file,todo", "--no-notes", "--no-memory", "--no-mcp",
                "--no-skills", "-C", str(folder)]
        started = time.time()
        steps = [base + [read_only(facts)], base + ["-c", question(facts)]] if a.late else [base + [prompt(facts)]]
        totals = {"turns": 0, "input_tokens": 0, "cached_tokens": 0, "output_tokens": 0}
        for command in steps:
            done = subprocess.run(command, capture_output=True, text=True, timeout=3600)
            try:
                result = json.loads(done.stdout.strip().splitlines()[-1])
            except (ValueError, IndexError):
                result = {"outcome": "no-json", "answer": "", "error": done.stderr[-500:]}
            for k in totals:
                totals[k] += result.get(k) or 0
        result.update(totals)
        events = [json.loads(l) for l in log.read_text().splitlines() if l.strip()] if log.exists() else []
        compactions = sum(1 for e in events if e.get("event") == "note" and "summarizing" in json.dumps(e))
        right, unknown, wrong = score(result.get("answer", ""), facts)
        row = {"run": run, "outcome": result.get("outcome"), "right": right, "unknown": unknown, "wrong": wrong,
               "compactions": compactions, "turns": result.get("turns"), "input_tokens": result.get("input_tokens"),
               "cached_tokens": result.get("cached_tokens"), "output_tokens": result.get("output_tokens"),
               "seconds": round(time.time() - started, 1), "error": result.get("error"), "facts": facts,
               "answer": result.get("answer")}
        row["rereads"] = sum(1 for e in events if e.get("event") == "tool_call") - a.files if a.late else None
        rows.append(row)
        print(f"run {run}: {right}/{len(facts)} right, {unknown} unknown, {wrong} wrong · {compactions} compactions · "
              f"{row['turns']} turns · {row['input_tokens']} in ({row['cached_tokens']} cached) · "
              f"{row['output_tokens']} out · {row['seconds']} s · {row['outcome']}", flush=True)

    summary = {"late": a.late, "rak": version, "provider": a.provider, "model": a.model, "files": a.files, "size": a.size,
               "context": a.context, "rows": rows}
    (out / "results.json").write_text(json.dumps(summary, indent=2))
    n = a.files * len(rows)
    print(f"\n{a.model}: {sum(r['right'] for r in rows)}/{n} right, {sum(r['unknown'] for r in rows)} unknown, "
          f"{sum(r['wrong'] for r in rows)} wrong · {sum(r['compactions'] for r in rows)} compactions\n{out}")


if __name__ == "__main__":
    main()
