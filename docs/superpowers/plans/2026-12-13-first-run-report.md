# First ten minutes — rak v0.1.0-alpha.73 (2026-12-13)

Time README → first useful result: macOS (Ollama local) ~1.5 min; Linux container (Ollama on another host) ~15.7 min (≈7 without a stalled small model; a newcomer without OLLAMA_HOST knowledge doesn't get there).

## Top 10
1. Blocks — Linux setup ignores OLLAMA_HOST (src/cli/setup.rs running() + model list use built-in address; SocketAddr parse rejects host names). Fix: same OLLAMA_HOST resolution as providers.rs, to_socket_addrs, label "Ollama at HOST:PORT".
2. Blocks — small local model (qwen2.5 7.6B) silent "Thinking…" for minutes, nothing written. Fix: token count in Thinking line; after ~60 s silence suggest Esc + /model.
3. Confuses — README/setup never mention OLLAMA_HOST. Fix: Quick start line + hint on "not running" row.
4. Slows — server down: 5 truncated retry lines over 23 s, address source not named. Fix: retry refused once, full message once, name the source.
5. Confuses — installer on minimal Linux writes ~/.profile, new bash doesn't read it. Fix: ~/.bashrc when SHELL empty and bash exists, or print ". ~/.profile".
6. Confuses — approval prompt looks one-key but needs Enter. Fix: single keypress or say "then Enter".
7. Confuses — wrong model name accepted at start, fails after first message, suggestion not on server, "..". Fix: check at start, open picker, only suggest listed models.
8. Confuses — `rak "say hi"` before setup: "no model named" without mentioning rak setup, exit 2. Fix: point to rak setup.
9. Confuses — setup list: "← current" on fresh install, duplicate key hints, a plain HTTP server on :8000 shown as vllm running. Fix: current only when configured, one hint, check /v1/models JSON.
10. Confuses — setup model list raw alphabetical, embeddings and tiny models mixed in, no local/cloud/size, no recommendation. Fix: hide embeddings, show local size/cloud, mark one recommended.

## Smaller
- `rak update` missing from --help.
- README: Install at line ~205 after ~60 lines of changelog; manual URL points at alpha.50 file.
- Profile question before first prompt; /init tip missing on first chat.
- Banner "vision none: set RAK_VISION_MODEL" noise on first run.
- /model says "on this machine" for a remote Ollama.
- "Thought for 25s" was model loading.
- After Esc the status line drops "medium effort".
- Missing-key error: extra "Try rak --help", exit 2.

## Works well
Fast checked install with PATH offer; one-pick setup on Mac; clear banner/status; approvals show exact lines; plain missing-key message; clean Esc; rak update clear.

Transcripts: linux/transcript.txt, mac/transcript.txt (raw.log each), linux_help.txt.
