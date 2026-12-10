# Use the window a local server really runs

Date: 2026-12-10. Status: proposed, waiting for the owner's yes.

## The problem

rak plans everything around the context window: when to drop old tool output, when to summarize, how much
a helper may read. For a local or self-hosted server, the number it uses is often wrong:

- **Ollama:** rak asks `POST /api/show` and gets the model's *maximum* (`qwen3.context_length`, for example
  40,960 or 262,144). Ollama usually runs the model with a smaller window: the server's default or
  `OLLAMA_CONTEXT_LENGTH`. The README already lists this as a known limit.
- **llama.cpp, LM Studio, vLLM:** rak asks nothing, so it assumes 128,000.

When the real window is smaller than rak thinks, rak doesn't trim in time. What happens next depends on
the server:

- llama.cpp answers with an error ("context limit"), and the request fails or retries.
- **Ollama drops the start of the prompt without telling anyone.** Measured on 2026-12-10 (Ollama 0.40.16,
  qwen3:0.6b, `num_ctx` 2048): a 3,000-token prompt was cut to 1,026 tokens, the system prompt was gone,
  and the model made up an answer to a question the system prompt held. For rak, the system prompt holds
  the rules (don't edit tests to make them pass, report only what was checked), so a cut prompt is a
  model working without its rules, with no sign of it anywhere.

This affects everyone who runs rak against a local model, on any task. A friend's benchmark (Qwen 35B,
8,192-token window) showed it: repeated summarizing, a hit context limit, and supplied tests rewritten.

## The goal

rak uses the window the server really runs, whenever the server can say, and notices when a server has
cut the prompt anyway. Cloud providers and `--context` behave exactly as today.

## What the servers can tell us (checked or to check)

| Server | Where the real window is | Checked |
|---|---|---|
| Ollama | `GET /api/ps`: the loaded model's `context_length` | Yes, 2026-12-10: a model loaded with `num_ctx` 8192 shows 8192 |
| llama.cpp | `GET /props`: `default_generation_settings.n_ctx` (the window of one slot) | To check against a real llama-server |
| LM Studio | `GET /api/v0/models/{model}`: `loaded_context_length` (`max_context_length` when not loaded) | To check |
| vLLM | `GET /v1/models`: the model's `max_model_len` | To check |

One Ollama detail matters. A request through `/v1` loads the model with the server's default window,
even if another program loaded it with a different one (seen 2026-12-10: loaded at 8192, then a `/v1`
call reloaded it at 40,960). So what `/api/ps` says *before* rak's first request can be someone else's
size. What it says *after* rak's first request is the size rak's requests really get.

## The design

### 1. Ask the server for its running window

`OpenAICompatible::context_window()` tries, in order, and stops at the first answer:

1. OpenRouter, as today (`/models/{id}/endpoints`).
2. Ollama's `/api/ps`, when the model is loaded.
3. llama.cpp's `/props`.
4. LM Studio's `/api/v0/models/{model}`.
5. vLLM's `max_model_len` in `/v1/models`.
6. Ollama's `/api/show` maximum, as today: the last resort, labelled as a maximum.

Servers are recognised by how they answer, not by the provider name. A server reached at its own address
(a GPU box over Tailscale, say) works the same as `--provider llamacpp`.

The probes run only when `--context` isn't given, and never for the known cloud providers (OpenAI,
Anthropic, Gemini, the ChatGPT plan, Ollama's cloud): their windows come from where they come from today.
Each probe has a short timeout (2 s). A probe that fails costs one quick 404 on a server that isn't that
kind.

Each source has its own label, so `window_for` can say where the number came from: "running size reported
by Ollama", "reported by llama.cpp", "the model's maximum; Ollama may run it smaller", and so on.

### 2. Check Ollama again after the first answer

When the window came from Ollama (step 2 or step 6 above), rak asks `/api/ps` once more after the first
model call of the session. If the running window is smaller than the one in use, rak lowers it
(`Agent::set_context_window` already exists) and trimming starts from the next call. One local request,
once per session.

### 3. Notice a prompt that was cut anyway

A backstop for servers that say nothing and cut silently. After each call, rak compares this call with
the one before it: how much more it sent (its own estimate, 3 characters per token) and how much more the
server counted. If rak sent at least 1,000 tokens more but the server counted less than a tenth of that
growth, the server has stopped counting at its window: the prompt was cut. The rule compares growth, not
sizes, because rak's estimate can be far off for some text (measured 2026-12-10: Ollama counted twice
rak's estimate for a list of short words), while a cut prompt's count stops growing whatever the text.
It needs a previous count of at least 512 tokens, so a server that reports no usage, or a stand-in model
in tests, never sets it off. rak then:

- lowers its window to nine tenths of the size the server counted, so the next call fits, and
- says so once: "The server dropped part of the conversation: it seems to run a window of about N tokens.
  rak now keeps within that. Set `--context N`, or give the server a bigger window
  (`OLLAMA_CONTEXT_LENGTH` for Ollama)."

It warns once per session. The answer to the call that was cut is already given; the fix applies from the
next call.

### 4. Say it when the window is small

When the window in use is 16,384 tokens or fewer, rak says so once at the start, with where the number
came from and how to get more room. For example: "Ollama runs qwen3.6:35b with an 8,192-token window, so
rak will trim and summarize early. For more room, set OLLAMA_CONTEXT_LENGTH on the server." Today a person
has no way to know.

## Not in this change

- Fewer tools on small windows. That's a separate spec; it depends on this one.
- Sending a window size to Ollama. Its `/v1` endpoint ignores `num_ctx`, so that would mean moving to
  Ollama's own API.
- Any change for cloud providers.

## Side effects, and how each is handled

- **Startup cost:** at most a few local GETs, once per session, only for non-cloud servers with no
  `--context`. On a server that is none of these kinds, each probe fails fast.
- **A smaller window means more trimming and summarizing** for people whose server really runs a small
  one. That is the correct behaviour: today their prompts are cut without anyone knowing. The note in
  step 4 tells them how to get more room.
- **A false alarm from the backstop** (step 3) would lower the window when nothing was cut. Trimming or
  summarizing between calls makes rak send less, not more, so it can't set the rule off. A normal call
  that sends 1,000 more tokens is counted as roughly that many more, far above a tenth. Lowering is also
  safe: rak trims a little early, nothing breaks.
- **Benchmarks:** runs against cloud models are unchanged. Runs against local models may change, for the
  better, because rak now trims within the real window.

## Testing

Unit tests, no model needed:

- A parser for each server's answer (sample JSON for Ollama `/api/ps`, llama.cpp `/props`, LM Studio,
  vLLM): the right number, and None for an answer of the wrong shape.
- `window_for`: `--context` still wins; each source gives its label.
- Cloud base URLs never probe.
- The cut-prompt check: cut (sent 6,000 then 9,000, counted 8,000 then 8,050: flagged); normal growth
  (sent 3,000 then 5,000, counted 2,900 then 4,800: not flagged); trimmed between calls (sent less: not
  flagged); a count under 512 before (not flagged).
- A smaller running window found after the first call lowers the agent's window.

Live checks:

- Ollama on this Mac: a model with a small running window is found through `/api/ps`, and a too-long
  conversation gets the warning instead of a silent cut.
- llama.cpp's llama-server (tried before with Qwen3-0.6B): `/props` gives the window set with `-c`.
- LM Studio and vLLM if available; if not, their parsers ship tested on sample answers, and the README
  says they're unconfirmed.

No regressions:

- The `bench/` tasks on a cloud model: the same tokens and results as before.
- The same tasks on a local model with a small window: fewer failed or cut calls.

## Docs

- README "Known limits": replace "The window shown for a local Ollama model is the model's maximum…" with
  what rak does now.
- docs/providers.md: how rak finds the window, and how to give a server more room.
