# First request, text tool calls, quiet fallbacks: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix three gaps found on 2026-12-18/19: a new user's first request is eaten by the profile question; a model that writes a tool call as text (or ends with nothing) is taken as done; a fallback in `--json`/`--quiet` mode doesn't say why.

**Architecture:** Three independent fixes, one task each. Task 1 is in the chat start (`src/cli/me.rs`). Task 2 is in the agent loop (`src/agent.rs`), next to the existing one-time empty-reply prompt. Task 3 records why each fallback happened (`src/agent.rs`), puts it in the `--json` summary (`src/cli/session.rs`), and prints one stderr line when progress output is hidden (`src/cli/output.rs`).

**Tech Stack:** Rust (edition as in Cargo.toml), serde_json, the crate's own test helpers in `src/agent.rs` (`setup`, `text`, `call`, `s.seen`).

## Global Constraints

- Ask the model again **at most once per run** for each new case (text tool call; second empty reply is not asked again, it is answered).
- No new dependencies.
- Messages to the model and the person are plain English, short, in rak's existing voice (see the empty-reply note in `src/agent.rs`).
- `cargo fmt --check` and `cargo clippy --release --all-targets` must be clean (CI runs fmt; it failed on alpha.81 for this).
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

Dropped from the original four: "hung model calls". The 49-minute gap on 2026-12-18 was the Mac in deep sleep (pmset log, battery 10%); rak's retry worked on wake. No change.

---

### Task 1: The profile question doesn't eat the first request

On a fresh install the chat asks `Tell rak about yourself, so answers fit you? 5 short questions. [y/N]`. Reproduced: typing a request there ("Say hello in one word.") counted as "no", printed "Fine: rak won't ask again", and the request was lost (`request` never logged).

**Files:**
- Modify: `src/cli/me.rs` (`offer`, `yes`; add `first_answer` and tests)

**Interfaces:**
- Produces: `pub enum FirstAnswer { Yes, No, Request(String) }` and `pub fn first_answer(typed: &str) -> FirstAnswer` in `src/cli/me.rs`.
- Consumes: `s.next_line: Option<String>` (`src/cli/session.rs:68`), which the chat loop runs as the next request (`src/cli/chat.rs:212`).

- [ ] **Step 1: Write the failing test** — add at the end of `src/cli/me.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_typed_at_the_profile_question_is_kept() {
        assert!(matches!(first_answer("y"), FirstAnswer::Yes));
        assert!(matches!(first_answer(" Yes "), FirstAnswer::Yes));
        assert!(matches!(first_answer(""), FirstAnswer::No));
        assert!(matches!(first_answer("n"), FirstAnswer::No));
        assert!(matches!(first_answer("No"), FirstAnswer::No));
        assert!(matches!(first_answer("later"), FirstAnswer::No));
        match first_answer("Say hello in one word.\n") {
            FirstAnswer::Request(text) => assert_eq!(text, "Say hello in one word."),
            _ => panic!("a request must be kept"),
        }
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test --release -q --bin rak a_request_typed_at_the_profile_question_is_kept`
Expected: compile error, `first_answer` / `FirstAnswer` not found. (If `me.rs` is in the library crate rather than the binary, use `--lib`; `cargo test --release -q a_request_typed` works either way.)

- [ ] **Step 3: Implement** — in `src/cli/me.rs` add:

```rust
/// What was typed at the one-time profile question.
pub enum FirstAnswer {
    Yes,
    No,
    /// Not an answer: the person typed their first request.
    Request(String),
}

/// Pure — unit-tested. A yes, a no (Enter included), or anything else,
/// which is the person's first request and must not be lost.
pub fn first_answer(typed: &str) -> FirstAnswer {
    let text = typed.trim();
    match text.to_lowercase().as_str() {
        "y" | "yes" | "sure" | "ok" | "okay" => FirstAnswer::Yes,
        "" | "n" | "no" | "nope" | "later" | "not now" | "skip" => FirstAnswer::No,
        _ => FirstAnswer::Request(text.to_string()),
    }
}
```

Replace the question in `offer` (currently `if !yes(color, "Tell rak about yourself, …", false) { … return; } fill_in(s);`) with:

```rust
    print!("{}", paint(color, Style::Bold, "Tell rak about yourself, so answers fit you? 5 short questions. [y/N] "));
    let _ = std::io::stdout().flush();
    let mut typed = String::new();
    let _ = std::io::stdin().read_line(&mut typed);
    match first_answer(&typed) {
        FirstAnswer::Yes => fill_in(s),
        FirstAnswer::No => println!("{}", paint(color, Style::Dim, "Fine: rak won't ask again. Type /me any time.")),
        FirstAnswer::Request(text) => {
            println!("{}", paint(color, Style::Dim, "Skipped: rak won't ask again (/me any time). Your request goes ahead."));
            s.next_line = Some(text);
        }
    }
```

Keep `yes()` if `fill_in` or anything else still uses it; delete it only if the compiler says it is unused.

- [ ] **Step 4: Run the test and the suite**

Run: `cargo test --release -q a_request_typed_at_the_profile_question_is_kept && cargo test --release -q 2>&1 | grep -E "^test result|FAILED"`
Expected: PASS; every `test result: ok`.

- [ ] **Step 5: Check it live** — a fresh home, the first message typed at the question runs:

```bash
S=$(mktemp -d); mkdir -p $S/home/.config/rak $S/proj; cp ~/.config/rak/.env $S/home/.config/rak/
cat > $S/t.py <<'EOF'
import sys, os
sys.path.insert(0, "bench/terminal")
from ptycheck import Session
S = sys.argv[1]
env = {"HOME": S + "/home", "PATH": os.environ["PATH"], "TERM": "xterm-256color"}
with Session([os.path.abspath("target/release/rak"), "-y", "--provider", "ollama", "-m", "kimi-k2.6:cloud", "--log", S + "/log.jsonl"], S + "/proj", rows=40, cols=140, env=env, first_output_wait=10) as s:
    s.wait_for("auto mode", 30); s.settle(quiet=1, most=5)
    s.send("Say hello in one word.\r"); s.settle(quiet=3, most=40)
    print("request logged:", '"request"' in open(S + "/log.jsonl").read())
    s.send("/quit\r"); s.settle(quiet=1, most=4)
EOF
cargo build --release -q && python3 $S/t.py $S; rm -f $S/home/.config/rak/.env
```

Expected: `request logged: True`.

- [ ] **Step 6: Commit**

```bash
git add src/cli/me.rs
git commit -m "A first request typed at the profile question runs instead of being lost

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: A tool call written as text, and a second empty reply

Seen on gpt-oss:20b (2026-12-18, 5 runs across builds, main included): the final "answer" was a tool's arguments as text, e.g. `{"path":"textstats.py","start_line":1,"end_line":200}` or `{"path":"duration.py","old_text":"…"}`, so nothing ran and the run ended as done. Another run ended with an empty answer after the one empty-reply prompt.

**Files:**
- Modify: `src/agent.rs` (the `if reply.tool_calls.is_empty()` branch near line 784; a new pure function; tests in the `tests` module)

**Interfaces:**
- Produces: `pub fn text_tool_call(content: &str, definitions: &[Value]) -> bool` in `src/agent.rs`; constants `TEXT_CALL_NOTE: &str` and `NO_ANSWER: &str`.
- Consumes: `definitions: Vec<Value>` (in scope in `run`, OpenAI function format: `d["function"]["parameters"]["properties"]`), `empty_replies` counter (line ~704).

- [ ] **Step 1: Write the failing tests** — in `src/agent.rs`'s `tests` module:

```rust
    #[test]
    fn a_tool_call_written_as_text_is_recognised() {
        let defs = vec![json!({ "type": "function", "function": { "name": "read_file", "parameters": {
            "type": "object", "properties": { "path": {}, "start_line": {}, "end_line": {} } } } })];
        assert!(text_tool_call(r#"{"path":"textstats.py","start_line":1,"end_line":200}"#, &defs));
        assert!(text_tool_call("```json\n{\"path\": \"a.py\"}\n```", &defs));
        assert!(!text_tool_call(r#"{"name":"rak","version":2}"#, &defs), "JSON the person may have asked for");
        assert!(!text_tool_call("Done: fixed a.py.", &defs));
        assert!(!text_tool_call(r#"{"path":"a.py"}"#, &[]), "no tools offered");
    }

    #[test]
    fn a_tool_call_written_as_text_gets_one_prompt() {
        let mut s = setup(
            "text-call",
            vec![Ok(text(r#"{"path":"a.txt"}"#)), Ok(text(r#"{"path":"a.txt"}"#))],
            10,
        );
        let result = s.agent.run("read a.txt");
        assert_eq!(result.outcome, Outcome::Done);
        let seen = s.seen.borrow();
        assert_eq!(seen.len(), 2, "asked once, not twice");
        assert!(seen[1].last().unwrap()["content"].as_str().unwrap().contains("written as text"));
    }

    #[test]
    fn a_second_empty_reply_says_there_was_no_answer() {
        let mut s = setup("empty-twice", vec![Ok(text("")), Ok(text(""))], 10);
        let result = s.agent.run("go");
        assert_eq!(result.outcome, Outcome::Done);
        assert_eq!(result.answer, NO_ANSWER);
    }
```

(`setup` offers rak's normal tools, which include `read_file` with a `path` parameter, so `{"path":"a.txt"}` matches. If the test setup offers no tools, pass definitions the way `a_deferred_group_is_sent_only_once_loaded` does.)

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test --release -q --lib text_tool_call a_tool_call_written_as_text a_second_empty_reply`
Expected: compile errors (`text_tool_call`, `NO_ANSWER` not found).

- [ ] **Step 3: Implement** — near the other note constants in `src/agent.rs`:

```rust
/// Sent once when a reply is a tool's arguments written as text.
const TEXT_CALL_NOTE: &str = "Your reply was a tool call written as text, so nothing ran. Call the tool itself \
     (a function call), or, if the work is done, give your final summary in words.";

/// The answer when the model ends twice with nothing.
pub const NO_ANSWER: &str = "(The model ended without a final answer. Check the steps above, or ask again.)";

/// Pure — unit-tested. Whether `content` is a tool's arguments written as
/// text: one JSON object (bare or in a ```json fence) with at least one key
/// that is a parameter of an offered tool. Plain JSON the person asked for
/// rarely uses names like `path`, `command` or `old_text`.
pub fn text_tool_call(content: &str, definitions: &[Value]) -> bool {
    let trimmed = content.trim();
    let body = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|rest| rest.trim_end().strip_suffix("```"))
        .unwrap_or(trimmed)
        .trim();
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(body) else { return false };
    if object.is_empty() || object.len() > 8 {
        return false;
    }
    definitions.iter().any(|d| {
        d["function"]["parameters"]["properties"]
            .as_object()
            .is_some_and(|params| object.keys().any(|k| params.contains_key(k)))
    })
}
```

In `run`, next to `let mut empty_replies = 0;` add `let mut text_calls = 0;`. Replace the empty-reply block at the top of `if reply.tool_calls.is_empty() {` with:

```rust
                if reply.content.trim().is_empty() {
                    if empty_replies == 0 {
                        // Some models stop with nothing after a tool result. Ask once.
                        empty_replies += 1;
                        self.messages.push(json!({ "role": "assistant", "content": "" }));
                        self.messages.push(json!({ "role": "user", "content":
                            "You sent an empty reply. Continue the task, or give your final summary if it is done." }));
                        continue;
                    }
                    (self.on_event)(&Event::Note("the model ended twice with nothing"));
                    return RunResult { outcome: Outcome::Done, answer: NO_ANSWER.to_string(), turns: turn };
                }
                // A tool's arguments written as text (seen on gpt-oss): nothing
                // ran. Asked once to make the call.
                if text_calls == 0 && turn < self.config.max_turns && text_tool_call(&reply.content, &definitions) {
                    text_calls += 1;
                    (self.on_event)(&Event::Note("the reply was a tool call written as text: asked to make the call"));
                    self.messages.push(json!({ "role": "assistant", "content": reply.content }));
                    self.messages.push(json!({ "role": "user", "content": TEXT_CALL_NOTE }));
                    continue;
                }
```

- [ ] **Step 4: Run the tests and the suite**

Run: `cargo test --release -q --lib text_tool_call a_tool_call_written_as_text a_second_empty_reply an_empty_reply_gets_one_prompt && cargo test --release -q 2>&1 | grep -E "^test result|FAILED"`
Expected: all PASS, including the old `an_empty_reply_gets_one_prompt_to_continue`.

- [ ] **Step 5: Commit**

```bash
git add src/agent.rs
git commit -m "A tool call written as text gets one prompt to make it; a second empty reply says so

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 3: Say why a fallback happened when progress is hidden

In a chat and a plain one-off, a fallback already shows `↪ now using …` with the error, and a rejected key adds "needs its key fixed (rak keys)". With `--json` or `--quiet` (`show: !o.quiet && !o.json`, `src/cli/session.rs:772`) nothing is shown: on 2026-12-18 an invalid `ANTHROPIC_API_KEY` (401) fell back to kimi and only `"fell_back_to": ["ollama-cloud · kimi-k2.6:cloud"]` told of it, with no reason.

**Files:**
- Modify: `src/agent.rs` (`pub switches` at line ~260, `fall_back` at ~1057, `Agent::new` init)
- Modify: `src/cli/session.rs` (summary JSON near line 2081 and 2137)
- Modify: `src/cli/output.rs` (`Event::FellBack` arm near line 309)
- Modify: `docs/providers.md:134`

**Interfaces:**
- Produces: `pub switch_reasons: Vec<String>` on `Agent`, same length and order as `switches`; JSON field `"fell_back_why": [String]` next to `"fell_back_to"`.

- [ ] **Step 1: Write the failing test** — extend the existing fallback test that uses `offer(second, …)` (around `src/agent.rs:2705`), or add:

```rust
    #[test]
    fn each_fallback_keeps_its_reason() {
        let mut s = setup("fallback-why", vec![Err(ModelError::Fatal("the Anthropic API answered 401: invalid x-api-key".into()))], 10);
        s.agent.fallback = Some(Box::new(|_, _| {
            Next::Switch(fallback::Switch { model: Box::new(script(vec![Ok(text("ok"))]).0), context_window: 50_000, label: "next".into() })
        }));
        assert_eq!(s.agent.run("hi").outcome, Outcome::Done);
        assert_eq!(s.agent.switches, ["next"]);
        assert_eq!(s.agent.switch_reasons, ["the Anthropic API answered 401: invalid x-api-key"]);
    }
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test --release -q --lib each_fallback_keeps_its_reason`
Expected: compile error, no field `switch_reasons`.

- [ ] **Step 3: Implement**

In `src/agent.rs`: add the field beside `switches`:

```rust
    /// Why each switch in `switches` happened, in the same order.
    pub switch_reasons: Vec<String>,
```

initialise it `switch_reasons: Vec::new(),` wherever `switches: Vec::new(),` is set, and in `fall_back` after `self.switches.push(switch.label.clone());` add:

```rust
                self.switch_reasons.push(crate::text::one_line(why, 300));
```

In `src/cli/session.rs`, next to `let fell_back_to …`:

```rust
    let fell_back_why: Vec<String> = s.agent.switch_reasons[switches_before..].to_vec();
```

and in the summary `json!` after `"fell_back_to": fell_back_to,`:

```rust
        "fell_back_why": fell_back_why,
```

In `src/cli/output.rs`, at the start of the `Event::FellBack { to, why, failure }` arm, after the `log.write(…)` line:

```rust
                // Progress is hidden (--json, --quiet): a switch still says why, on stderr.
                if !ui.show {
                    eprintln!("rak: now using {to}: {}", rak::text::one_line(why, 200));
                }
```

In `docs/providers.md:134`, change "listed in `--json` (`fell_back_to`)" to "listed in `--json` (`fell_back_to`, and why in `fell_back_why`), said on stderr even with `--json` or `--quiet`".

- [ ] **Step 4: Run the test and the suite**

Run: `cargo test --release -q --lib each_fallback_keeps_its_reason && cargo test --release -q 2>&1 | grep -E "^test result|FAILED"`
Expected: PASS; all ok.

- [ ] **Step 5: Check it live** (the invalid Anthropic key is still in `~/.config/rak/.env`; this makes no change to it):

```bash
cargo build --release -q && cd "$(mktemp -d)" && ~/projects/my_repos/packages/swift/rak/target/release/rak -y --json --provider anthropic -m claude-haiku-5-5 "say hi" 2>err.txt | python3 -c "import json,sys; d=json.load(sys.stdin); print(d['fell_back_to'], d['fell_back_why'])"; cat err.txt
```

Expected: `fell_back_why` names the 401, and `err.txt` has one `rak: now using … 401 …` line.

- [ ] **Step 6: Commit**

```bash
git add src/agent.rs src/cli/session.rs src/cli/output.rs docs/providers.md
git commit -m "A fallback says why in --json (fell_back_why) and on stderr when progress is hidden

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Finish

- [ ] `cargo fmt --check && cargo clippy --release -q --all-targets && cargo test --release -q`
- [ ] Rerun gpt-oss small tasks (`python3 bench/against_pi.py --model gpt-oss:20b-cloud --window 131072 --attempts 3 --agents rak-base,rak --rak-base <main build> --rak target/release/rak`) and count answers that are JSON objects (`grep -l '"answer":"{\\"' bench/results/<run>/*-rak.out`): fewer than main's.
