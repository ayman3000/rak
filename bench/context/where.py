#!/usr/bin/env python3
"""where.md test: does a later session find things faster when an earlier
one left rak/where.md?

On a copy of rak's own source (with a short rak/project.md, so the notes are
on), session 1 asks a question that needs searching; rak may then write
rak/where.md. Session 2, a fresh run, asks a related question: once with the
where.md session 1 left, once without any. Compared: whether session 2 names
the right file, its turns and its input tokens.

rak runs with only reading tools, so it changes nothing but its own notes.

  python3 bench/context/where.py --provider anthropic -m claude-haiku-4-5 --runs 2
"""
import argparse, json, pathlib, shutil, subprocess, tempfile, time

HERE = pathlib.Path(__file__).resolve().parent
RAK_SRC = HERE.parent.parent

CASES = [
    {"first": "When the context fills up, rak replaces old tool outputs in the conversation with a short note. Where does it do that? Name the file and function.",
     "then": "When rak drops an old tool output from the conversation, it leaves a one-line note in its place. Which function writes that note?",
     "file": "src/agent.rs", "word": "dropped_stub"},
    {"first": "Where is the JSON object that `rak --json` prints at the end of a one-off run put together? Name the file.",
     "then": "I want to add a field to what `rak --json` prints. Which file do I change?",
     "file": "src/cli/session.rs", "word": "session.rs"},
    {"first": "Where are the Typst engine's version and SHA-256 sums kept? Name the file.",
     "then": "I want to move rak to a newer Typst release. Which file holds the version to change?",
     "file": "src/engines/mod.rs", "word": "engines/mod.rs"},
]


def project(folder):
    folder.mkdir(parents=True)
    for name in ["src", "Cargo.toml", "README.md"]:
        source = RAK_SRC / name
        (shutil.copytree if source.is_dir() else shutil.copy)(source, folder / name)
    (folder / "rak").mkdir()
    (folder / "rak" / "project.md").write_text(
        "# rak\n\nA coding agent for the terminal, in Rust. Build: `cargo build --release`. Test: `cargo test --release`.\n")


def ask(a, folder, question, log):
    command = [a.rak, "--provider", a.provider, "-m", a.model, "--json", "-q", "--log", str(log),
               "--tools", "read_file,search_files,list_dir,code_map", "--no-memory", "--no-mcp", "--no-skills",
               "-C", str(folder), question]
    done = subprocess.run(command, capture_output=True, text=True, timeout=1800)
    try:
        return json.loads(done.stdout.strip().splitlines()[-1])
    except (ValueError, IndexError):
        return {"outcome": "no-json", "answer": "", "error": done.stderr[-400:]}


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--provider", required=True)
    p.add_argument("-m", "--model", required=True)
    p.add_argument("--runs", type=int, default=2)
    p.add_argument("--rak", default=str(RAK_SRC / "target" / "release" / "rak"))
    a = p.parse_args()
    out = HERE / "results" / f"{time.strftime('%Y%m%d-%H%M%S')}-where-{a.model.replace(':', '-')}"
    out.mkdir(parents=True)
    rows = []
    for run in range(1, a.runs + 1):
        for n, case in enumerate(CASES, 1):
            for arm in ["with", "without"]:
                # Outside any git repository, as a user's project would be.
                folder = pathlib.Path(tempfile.mkdtemp(prefix="rak-where-")) / f"run{run}-case{n}-{arm}"
                project(folder)
                where_text = None
                if arm == "with":
                    ask(a, folder, case["first"], out / f"{folder.name}-first.jsonl")
                    where = folder / "rak" / "where.md"
                    where_text = where.read_text() if where.exists() else None
                result = ask(a, folder, case["then"], out / f"{folder.name}-then.jsonl")
                answer = result.get("answer") or ""
                row = {"run": run, "case": n, "arm": arm, "right": case["word"] in answer, "turns": result.get("turns"), "input_tokens": result.get("input_tokens"),
                       "output_tokens": result.get("output_tokens"), "where_md": where_text, "answer": answer[:600],
                       "outcome": result.get("outcome")}
                rows.append(row)
                print(f"run {run} case {n} {arm:<7}: {'right' if row['right'] else 'WRONG'} · {row['turns']} turns · "
                      f"{row['input_tokens']} in · where.md {'yes' if where_text else 'no'}", flush=True)
    (out / "results.json").write_text(json.dumps({"model": a.model, "rows": rows}, indent=2))
    for arm in ["with", "without"]:
        r = [x for x in rows if x["arm"] == arm]
        print(f"{arm:<7}: {sum(x['right'] for x in r)}/{len(r)} right · {sum(x['turns'] or 0 for x in r) / len(r):.1f} turns · "
              f"{sum(x['input_tokens'] or 0 for x in r) / len(r):,.0f} input tokens on average")
    print(out)


if __name__ == "__main__":
    main()
