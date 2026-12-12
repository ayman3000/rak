# Providers and models

Who runs the model, how keys are kept apart, what happens when a provider fails, and prompt caching with Claude. Back to the [README](../README.md).

**Contents:** [The providers](#the-providers) · [Choosing a provider and model](#choosing-a-provider-and-model) · [Keys and settings](#keys-and-settings) · [When a provider fails](#when-a-provider-fails) · [Claude and prompt caching](#claude-and-prompt-caching)

## The providers

rak knows these providers by name. Each gets its own address and only its own key:

| `RAK_PROVIDER` / `--provider` | Who | Key | Tried for real |
|---|---|---|---|
| `ollama` (the default) | Ollama on this machine, its `:cloud` models included | none | ✅ 2026-11-12 |
| `ollama-cloud` | Ollama's cloud at ollama.com, without Ollama installed | `OLLAMA_API_KEY` | ✅ 2026-11-12 |
| `anthropic` | Claude through Anthropic's API, with prompt caching | `ANTHROPIC_API_KEY` | ✅ 2026-11-12 |
| `openai` | OpenAI | `OPENAI_API_KEY` | ✅ 2026-12-07 |
| `chatgpt` | your ChatGPT plan, through Sign in with ChatGPT | none: `rak login chatgpt` | ✅ 2026-11-18 |
| `gemini` | Google Gemini | `GEMINI_API_KEY` | ✅ |
| `zai`, `zai-coding` | Z.ai (GLM); `zai-coding` for GLM Coding Plan keys | `ZAI_API_KEY` | not yet |
| `openrouter` | OpenRouter | `OPENROUTER_API_KEY` | ✅ 2026-12-07 |
| `huggingface` | Hugging Face's router | `HF_TOKEN` | the token was accepted; no reply yet (no credits on the account tried) |
| `groq` | Groq | `GROQ_API_KEY` | not yet |
| `deepseek` | DeepSeek | `DEEPSEEK_API_KEY` | not yet |
| `mistral` | Mistral | `MISTRAL_API_KEY` | not yet |
| `llamacpp` | llama.cpp's llama-server on this machine | none | ✅ 2026-12-07 |
| `lmstudio`, `vllm` | those servers on this machine | none | not yet |

"Not yet" means set up from the provider's documentation but no real request made. Tried one? Tell us how it went, in an issue. The list is data, [`src/providers.json`](../src/providers.json): adding a provider is one line there.

## Your ChatGPT plan

`--provider chatgpt` sends requests on your ChatGPT plan (Go, Plus, Pro or Business, where OpenAI allows it) rather than on an API key. It uses [Sign in with ChatGPT](https://developers.openai.com/siwc) the way OpenAI documents it for open-source apps.

| Step | What happens |
|---|---|
| `rak login chatgpt` | Your browser opens OpenAI's sign-in page. You sign in, name the app (rak suggests "rak") and allow "Use your ChatGPT plan". The browser then answers rak on `127.0.0.1`. |
| after it | rak keeps the sign-in in `~/.config/rak/chatgpt.json`, readable by you only, and renews it on its own. |
| `rak --provider chatgpt`, `/provider chatgpt`, or `rak setup` | Requests go to OpenAI's Responses API with that sign-in. The models offered are the ones your account lists. |
| `rak login chatgpt --status` · `rak logout chatgpt` | Who is signed in · sign out (the session is revoked at OpenAI and the tokens removed). |

- **rak signs in as itself.** The first sign-in registers rak with your account and OpenAI issues it a client id of its own. rak never uses another tool's identity.
- **Limits.** Usage counts against your plan, and you can cap what rak may use: ChatGPT settings → Usage (<https://chatgpt.com/settings/usage>). At a limit rak stops and says so; it does not switch to an API key by itself (it offers the next provider, as with any failure).
- **Prompt cache.** rak sends one random session id per conversation; with it the route reads most of each request from its cache (84% and 90% on two real tasks, 2026-11-18), without it almost nothing. The id names only the conversation.
- **What the route does not take:** a reply cap (`--max-tokens` is not sent) and OpenAI's hosted tools. rak's own tools work as usual.
- **Another account or workspace:** `rak login chatgpt --new`.
- **On a remote machine** the browser must reach rak's port: `ssh -L 1455:127.0.0.1:1455 HOST`, then open the address `rak login chatgpt` prints.
- **Claude plans** (Pro, Max) can't be used this way: Anthropic allows that sign-in only in its own apps. Claude in rak takes `ANTHROPIC_API_KEY`.

## Choosing a provider and model

| Where | How | Lasts |
|---|---|---|
| The key file | `RAK_PROVIDER=…` and `RAK_MODEL=…` | until you change it |
| The command line | `rak --provider groq -m MODEL "…"` | that run |
| In a chat | `/provider NAME`, `/model NAME` | that chat, and the next chats in that folder |

Every setting in this file can also be changed from a list, without opening it: `/settings` in a chat, or `rak settings`.

**Reasoning effort** works the same way: `RAK_EFFORT=high` in the key file (or Effort in `/settings`), `--effort high` for one run (it wins over the file), `/effort high` in a chat (kept for that folder, see below). It is sent as `reasoning_effort`, or as Anthropic's `output_config.effort`. `xhigh` and `max` are not taken by every model.

With nothing set, a chat starts at `medium`, and a one-off run (`rak "…"`, `--json`) sends none, so scripts and benchmarks get the model's own default. If a model's server refuses the chat's `medium` (a 400), rak asks once more without it and sends that model none for the rest of the run. An effort you set yourself is never dropped: the server's answer is shown instead. `default` (in `RAK_EFFORT`, `--effort` or `/effort`) sends none, in a chat too.

**A folder remembers its pick.** When you switch with `/provider`, `/model` or `/effort`, rak notes it in the project folder as `.rak/model`: the provider's name, the model's name and the effort, never a key or an address. The next chat started in that folder begins there. `--provider`, `--base-url`, `-m`, `--effort`, and `RAK_PROVIDER` or `RAK_BASE_URL` in the environment win over it for that run. A one-off run (`rak "…"`) does not read it. If the provider's key is no longer set, rak says so and starts with your default. The file is plain text: commit it to share the pick with a team, or add `.rak/model` to `.gitignore` to keep it to yourself. In a folder you have not trusted (see [Safety](safety.md)) it is neither read nor written.

**Which model is used:** in a chat, `-m` if given, then the model picked last in this folder (when the chat is at the provider it was picked at), then the model you last picked for that provider anywhere, then `RAK_MODEL`, then a list to pick from. A one-off run (`rak "…"`) uses `-m`, then `RAK_MODEL`, then your last pick, so scripts stay predictable. `RAK_MODEL` belongs to the provider in `RAK_PROVIDER`, not to one chosen with `--provider`; a `RAK_MODEL` from your own settings file is not used with a `RAK_PROVIDER` from a project's `.env` or the environment.

```bash
# Ollama on this machine: nothing to set
rak -m kimi-k2.6:cloud "explain what this project does"

# Another provider, for one run
rak --provider openrouter -m some/model "add a --verbose flag to the CLI"

# With ANTHROPIC_API_KEY set, a claude-* model goes to Anthropic on its own
rak -m claude-haiku-5-5 "summarize the README"

# A server rak doesn't know by name: its address, and RAK_API_KEY if it needs one
rak --base-url https://example.com/v1 -m some-model "…"
```

## The context window

rak keeps each request within the model's context window: it drops old tool output and summarizes
before the window fills. It finds the window this way:

1. `--context N`, when you give it.
2. A local or self-hosted server is asked what it runs: Ollama (`/api/ps`), llama.cpp (`/props`),
   LM Studio and vLLM. Ollama is asked again after the model's first answer, because it loads a model at
   its own default size whatever size it was loaded at before: rak then plans for what Ollama runs, which
   can raise the window or lower it, and says so. Ollama's cloud models (tagged `:cloud` or `:…-cloud`)
   run at their full window, which Ollama reports.
3. Otherwise what the provider says for the model, or 128,000 when it says nothing.

`/usage` shows the window in use and where the number came from. When it is 16,384 tokens or fewer, rak
says so at the start.

A local or self-hosted server that cuts a long prompt without saying (Ollama does) would leave the model
without the start of the conversation, its instructions included. rak notices when its prompts stop being
counted, keeps within the window the server runs (or about what it counted, when it can't say) from then
on, and says so once per model. This applies to local and self-hosted servers, also when `--context` is
set; cloud providers and OpenRouter refuse a prompt that is too long instead, so it doesn't apply there.

### Small windows (16,384 tokens or fewer)

In a window of 16,384 tokens or fewer rak changes how it uses the room, so a small local model has some left
for the work. It is on automatically, decided at the start of each request (a window that the re-check above
lowers counts from the next model call), and rak says so at the start. Above 16,384 tokens nothing below applies
and rak behaves as it always has.

- **Six tools are sent**: `read_file`, `edit_file`, `write_file`, `run_shell`, `search_files` and `todo`, plus
  `load_tools`. The others wait in groups the model loads when it needs them: `explore`, `patch`, `helpers`,
  `web`, `media`, `skills` and `memory` (tools no group names are in `more`), and each MCP server's tools in
  `mcp:<server>`. Only tools that exist are listed. With `--talk`, `send_message` and `wait_message` stay sent.
  With the shorter tool list and prompt, the first request at 8,192 tokens measured about 1,981 tokens instead of about 2,844.
- **Tool results are capped** at three quarters of the window in characters (a quarter of the window in
  tokens): 6,144 characters at 8,192. `read_file`, `run_shell`, `search_files` and `list_dir` keep within it,
  and a file that is longer comes back in parts, each saying where to continue.
- **A reply reserve**: an eighth of the window (at least 1,024 and at most 4,096 tokens) is kept free for the
  model's answer, so a request is fitted to what is left.
- **Shortened, not stubbed**: when the conversation is still too big after old output is dropped and earlier
  steps are summarized, the newest tool results are cut (head and tail kept, with a note where they were cut)
  instead of being replaced by a stub, and the summary keeps the newest step and the latest request. The same
  order runs when the server says a request is too long (it may count more tokens than rak's estimate): rak
  aims for half the refused size, dropping older output first and summarizing only if that is not enough. If
  the server refuses the smaller request too, rak stops with the note below.
- **Too small to fit**: when not even the shortest request fits (the prompt, the tools, the newest results cut
  to a few hundred characters each and the reply reserve), rak sends nothing and stops with a note saying
  what takes the room and what to do: a larger window, or a narrower request.
- The prompt leaves out the notes for big projects and for `delegate`.

`--context N` sets the window, so `--context 8192` turns this on with any model.

For more room with Ollama, set `OLLAMA_CONTEXT_LENGTH` where the Ollama server runs. For llama.cpp,
start `llama-server` with a larger `-c`.

## Keys and settings

rak reads the environment first, then `./.env` in the project, then `~/.config/rak/.env`; the first one with a value wins. Within one file, the last line set wins, and an empty line erases nothing. `rak keys` and the chat's welcome panel show what is set and where it came from, never a key itself, and say what was set more than once.

| Setting | For |
|---|---|
| a provider's key (table above) | that provider, and only that provider |
| `TAVILY_API_KEY` | `web_search` |
| `RAK_PROVIDER`, `RAK_MODEL` | the selected provider and model |
| `RAK_EFFORT` | the reasoning effort: `low`, `medium`, `high`, `xhigh` or `max` (empty: the model's own) |
| `RAK_SUGGEST` | `0`: no guess of the next request in a chat's prompt (empty: on) |
| `RAK_BASE_URL` | the selected provider at another address, e.g. Ollama on another machine |
| `OLLAMA_HOST` | where the `ollama` provider goes when neither `--base-url` nor `RAK_BASE_URL` is given: Ollama's own variable, so a machine already set up for `ollama` works as it is. `gpu-box`, `gpu-box:11500` or `http://gpu-box:11434` (no port: 11434; `0.0.0.0` means this machine). Other providers ignore it |
| `RAK_API_KEY` | the key for a server named only by `--base-url` |

**A key never reaches another provider's server.** Defaults from the file never mix with flags: `--provider` uses that provider's own address even when `RAK_BASE_URL` is set, and `--base-url` drops the selected provider and its key. Values read from the files stay inside rak: commands the agent runs don't see them.

## When a provider fails

rak carries on with another provider instead of stopping, with nothing to set up:

1. **The same model is asked again first**, twice, when that can help (network trouble, a busy or rate-limited server). Out of credit, a bad key or an unknown model move on at once.
2. **Then the next provider:** each other provider whose key is set, in the order the key lines appear in your key file, then the servers on this machine, each with the model you last picked for it. A provider you have never used in rak is skipped, so a key sitting in the file is never spent on its own.
3. **In a chat, rak asks first:** `ollama-cloud · kimi-k2.6 failed: … Continue with anthropic · claude-sonnet-5-5? [y/n]`. With `-y`, or in a script, it switches and says so.
4. **The step is done again** on the new model with the conversation so far. Your next message goes back to the provider you chose, unless that one can't work at all (a bad key, a missing model). For a missing model, a chat asks `Pick another ollama-cloud model now? [y/n]` and, on a yes, lists that provider's models and goes back to it with the one you pick.

**A silent server counts as a failure.** A streamed answer that sends nothing for too long is stopped and retried: 5 minutes for Anthropic, 10 for other cloud servers, 15 for a server on this machine, a minute or two more for a very long prompt (from SwiftAgentKit's `StreamStallPolicy`).

Every switch is shown (`↪ now using …`), logged with `--log`, listed in `--json` (`fell_back_to`) and counted in `/usage`. A refusal, a stop, or a request rak itself built wrongly does not fall back: another model would not do better.

## Claude and prompt caching

An agent sends the whole conversation again with every call, so most of what it pays for is input it sent before. Prompt caching lets the server read that part back for a fraction of the price: on Anthropic's API a cache read costs a tenth of normal input, or less.

With `--provider anthropic` (or a `claude-*` model and `ANTHROPIC_API_KEY` set), rak speaks Anthropic's Messages API directly:

- **Caching** marks the system prompt (which covers the tools) and the end of the conversation, so each call reads back everything the previous one sent.
- **Thinking blocks** are sent back unchanged, as the API requires.
- **Refusals:** for the models that can decline a request, rak asks for Anthropic's server-side fallback, so a decline is answered by the recommended model in the same call.
- **The context window** is read from Anthropic's models list.

After each request rak shows how much input came from the cache (`6220 tokens in (3000 cached)`). Other servers that report cached tokens (Ollama's cloud models do) show them the same way.
