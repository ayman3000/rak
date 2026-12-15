# Background helpers, end to end

`e2e.py` drives rak's chat in a pseudo-terminal (with `bench/terminal/ptycheck.py`) against a scripted model
server (`fake_model.py`), and checks what a person sees and what the model is sent while a helper works in the
background.

    python3 bench/background/e2e.py          # macOS or Linux; Python stdlib only
    KEEP=1 python3 bench/background/e2e.py   # keep the temp folder (the request log is requests.jsonl)
    SHOW=1 python3 bench/background/e2e.py   # print the screen behind each check

It builds `target/debug/rak` first and runs it with a fresh `HOME`, `TERM=xterm-256color` and
`RAK_TEST_HELPER_LIMIT=3`: the fake server is on 127.0.0.1, which counts as a local model (one request at a
time), and rak offers background helpers only when more than one can run. Debug builds only read that variable.

Linux, in Docker (source copied in so the container's build doesn't share `target/` with the host):

    COPYFILE_DISABLE=1 tar --exclude=./target --exclude=./.git --exclude=./bench/results -cf - . | \
      docker run --rm -i rust:1-bookworm bash -c \
      "mkdir /src && cd /src && tar xf - && python3 bench/background/e2e.py"

## What it checks

1. `cargo build`.
2. The chat starts. A fresh HOME gets the first-run question "Tell rak about yourself, …? [y/N]"; the script
   answers `n`. Then: an idle prompt with no helpers prints nothing for 1.2 s (no flicker).
3. `check links in the background` → the model calls `delegate` with `background: true` → `STARTED-OK`; the
   footer shows `1 helper working · /helpers`.
4. `quick question` while it works → `PLAIN-ANSWER`; the request carries
   `(Background helpers still running: 1 "check every link in docs/"…`.
5. With nothing typed, the helper ends (3 s) → `● helper 1 finished: check every link in docs/ · …` and
   `REPORTED-OK`; the request carries `Background helper 1 ("…") finished. Its answer:` and `HELPER-ANSWER`.
   It is sent within ~1 s of the helper's answer (the log's times), and the footer drops the helper.
6. A second helper; `half` is typed and left. When it ends: `● a background helper finished; its answer goes
   with your next message, or by itself if you clear the line` above the prompt (two rows at 80 columns),
   `half` still on the prompt line, the footer redrawn without the
   helper. ` typed` + Enter → the request starts `half typed` and carries
   `(Also, from rak, not typed by the person:)` and the delivery.
7. `/helpers` lists `1  check every link in docs/  done, reported`.
   7b. A third helper with a typed line that wraps over two rows: the note shows once, above the prompt; the
   line is intact on its two rows, no copy of it left above.
   7c–7f. `retry in the background` starts a helper whose answer has `RETRY-ME` in it. On its delivery the model
   calls `delegate` with `background: true` again; rak refuses ("This request only reports what background helpers
   found, so no new background work starts now. …") and the refusal reaches the model, nothing starts (no
   "Started helper", no helper request, no helper in the footer), and the model's `REPORTED-AFTER-REFUSAL` is the
   delivery's last answer (rak doesn't ask it to fix the refusal).
8. A slow helper (30 s). An idle prompt while it works prints nothing for 1.2 s. Ctrl-D asks
   `1 helper is still working; quitting stops it. Quit? [y/N]` on its own line; `n` keeps the chat (prompt and
   footer back); Ctrl-D, `y` → rak exits 0 within 3 s.

Not covered: `/remote` (a delivery shown on the phone link) needs a real Telegram bot.

## The fake model

`fake_model.py PORT LOG` answers `POST …/chat/completions` (streamed when asked, as the chat does; plain JSON
otherwise, as helpers and next-request guesses do) and 404 for anything else. Each request is a line in `LOG`.
Rules, first match wins:

0. rak's guess of the next request → `NONE`, so no guess is shown on the prompt (logged with `"suggest": true`).
1. A helper's request (system prompt has "You are a helper:") → after 3 s (30 s if the request that started it
   said "slow"), `HELPER-ANSWER: 3 dead links`; `HELPER-ANSWER: RETRY-ME` when its task has `RETRY-ME`.
2. After a tool result → `STARTED-OK`; after one in a delivery with `RETRY-ME`, `REPORTED-AFTER-REFUSAL`, logged
   with `"refused"`: whether the tool result was rak's refusal.
3. The last user message has a delivery (`Background helper N`; the running note's "Background helpers still
   running" does not count) → `REPORTED-OK`; with `RETRY-ME` in it, one `delegate` call with `background: true`
   instead.
4. "in the background" → one `delegate` call, `{"task":"check every link in docs/","background":true}`
   (`{"task":"find RETRY-ME",…}` when the message says "retry").
5. Otherwise → `PLAIN-ANSWER`.
