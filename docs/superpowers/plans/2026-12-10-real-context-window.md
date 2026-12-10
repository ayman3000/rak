# Real Context Window Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** rak uses the context window a local or self-hosted server really runs, notices when a server cut the prompt anyway, and says so when the window is small.

**Architecture:** `OpenAICompatible` learns to ask Ollama (`/api/ps`), llama.cpp (`/props`), LM Studio (`/api/v0/models/{id}`) and vLLM (`/v1/models`) for the running window, recognising each by how it answers. A new `Model::window_and_source()` carries the number with a label. The agent checks Ollama once more after its first call, and watches each call for a prompt that stopped being counted (the backstop). A start note covers windows of 16,384 tokens or fewer. Cloud providers and `--context` are untouched.

**Tech Stack:** Rust, `ureq` (blocking HTTP, already used), `serde_json`. Tests are in-file `#[cfg(test)] mod tests`, with stand-in servers on `127.0.0.1:0`.

**Spec:** `docs/superpowers/specs/2026-12-10-real-context-window-design.md`

## Global Constraints

- Cloud providers (any host listed in `src/providers.json` other than localhost) are never probed. Their windows come from where they come from today.
- `--context N` still wins over everything.
- Probe timeout: 2 seconds per request.
- Small-window threshold: 16,384 tokens or fewer.
- Backstop rule: the previous count is at least 512, rak sent at least 1,000 tokens more than on the previous call, and the server counted less than a tenth of that growth. On a cut, the window becomes nine tenths of the count. Warn once per session.
- rak's estimate: `CHARS_PER_TOKEN` is 3 (`src/agent.rs:139`).
- No new dependencies.
- Docs follow the project's style: plain words, short sentences, no marketing.
- `cargo test` and `cargo clippy --all-targets` pass after every task.

## File Structure

- `src/providers.rs`: `is_known_cloud(base_url)`. Which hosts are cloud services is providers.json's knowledge, so it lives next to it.
- `src/provider.rs`: four pure parsers, `Model::window_and_source()` and `Model::running_window()` with defaults, and the probe chain in `OpenAICompatible`.
- `src/replay.rs`: `Recording` forwards the two new methods.
- `src/agent.rs`: the re-check after the first call, the backstop (`prompt_was_cut`), a per-turn budget recompute, and `Agent::context_window()`.
- `src/cli/session.rs`: `window_for` uses `window_and_source()`; `small_window_note` is pushed to the start notes.
- `src/cli/chat.rs`: `/usage` shows the window the agent really uses.
- `README.md`, `docs/providers.md`: the known limit replaced; how rak finds the window.

---

### Task 1: Parse each server's answer, and know which hosts are cloud

**Files:**
- Modify: `src/provider.rs` (add parsers next to `context_length`, around line 408; tests in `mod tests` at line 681)
- Modify: `src/providers.rs` (add `is_known_cloud`; tests in `mod tests` at line 73)

**Interfaces:**
- Produces: `rak::provider::{ollama_running_window(&Value, &str) -> Option<usize>, llamacpp_window(&Value) -> Option<usize>, lmstudio_window(&Value) -> Option<usize>, vllm_window(&Value, &str) -> Option<usize>}` and `rak::providers::is_known_cloud(&str) -> bool`.

- [ ] **Step 1: Write the failing tests**

In `src/provider.rs`, inside `mod tests`:

```rust
    #[test]
    fn each_server_kind_gives_its_running_window() {
        let ps = json!({ "models": [
            { "name": "other:1b", "model": "other:1b", "context_length": 2048 },
            { "name": "qwen3:8b", "model": "qwen3:8b", "context_length": 8192 },
            { "name": "llama3:latest", "model": "llama3:latest", "context_length": 4096 }
        ] });
        assert_eq!(ollama_running_window(&ps, "qwen3:8b"), Some(8192));
        assert_eq!(ollama_running_window(&ps, "llama3"), Some(4096), "a name without a tag is its :latest");
        assert_eq!(ollama_running_window(&ps, "absent"), None, "not loaded");
        assert_eq!(ollama_running_window(&json!({ "models": [] }), "qwen3:8b"), None);
        assert_eq!(ollama_running_window(&json!({ "error": "x" }), "qwen3:8b"), None);

        assert_eq!(llamacpp_window(&json!({ "default_generation_settings": { "n_ctx": 8192 } })), Some(8192));
        assert_eq!(llamacpp_window(&json!({ "n_ctx": 4096 })), Some(4096), "older servers put it at the top");
        assert_eq!(llamacpp_window(&json!({ "default_generation_settings": { "n_ctx": 0 } })), None);
        assert_eq!(llamacpp_window(&json!({ "models": [] })), None);

        assert_eq!(lmstudio_window(&json!({ "loaded_context_length": 16384, "max_context_length": 131072 })), Some(16384));
        assert_eq!(lmstudio_window(&json!({ "state": "not-loaded", "max_context_length": 131072 })), Some(131072));
        assert_eq!(lmstudio_window(&json!({ "id": "m" })), None);

        let models = json!({ "data": [{ "id": "a", "max_model_len": 4096 }, { "id": "m", "max_model_len": 32768 }] });
        assert_eq!(vllm_window(&models, "m"), Some(32768));
        assert_eq!(vllm_window(&models, "absent"), None);
        assert_eq!(vllm_window(&json!({ "data": [{ "id": "m" }] }), "m"), None, "Ollama's list has no max_model_len");
    }
```

In `src/providers.rs`, inside `mod tests`:

```rust
    #[test]
    fn cloud_hosts_are_known_and_local_ones_are_not() {
        for url in ["https://api.openai.com/v1", "https://ollama.com/v1", "https://api.anthropic.com", "https://api.groq.com/openai/v1"] {
            assert!(is_known_cloud(url), "{url}");
        }
        for url in ["http://localhost:11434/v1", "http://127.0.0.1:8080/v1", "http://gpu-box.tailnet.ts.net:11434/v1", "http://192.168.1.5:8000/v1", "nonsense"] {
            assert!(!is_known_cloud(url), "{url}");
        }
    }
```

- [ ] **Step 2: Run the tests and see them fail**

Run: `cargo test --lib each_server_kind_gives_its_running_window cloud_hosts_are_known` (run the two names separately if cargo takes only one filter).
Expected: compile errors: `cannot find function ollama_running_window` and `cannot find function is_known_cloud`.

- [ ] **Step 3: Write the parsers**

In `src/provider.rs`, after `pub fn smallest_window`:

```rust
/// Pure — unit-tested. The window Ollama runs a loaded model with
/// (`GET /api/ps`): the `context_length` of `model`'s entry. A name without
/// a tag matches its `:latest`. None when the model isn't loaded.
pub fn ollama_running_window(ps: &Value, model: &str) -> Option<usize> {
    let latest = format!("{model}:latest");
    ps["models"]
        .as_array()?
        .iter()
        .find(|m| [m["name"].as_str(), m["model"].as_str()].into_iter().flatten().any(|n| n == model || n == latest))
        .and_then(|m| m["context_length"].as_u64())
        .filter(|n| *n > 0)
        .map(|n| n as usize)
}

/// Pure — unit-tested. llama.cpp's window for one request slot (`GET /props`).
pub fn llamacpp_window(props: &Value) -> Option<usize> {
    props
        .pointer("/default_generation_settings/n_ctx")
        .or_else(|| props.get("n_ctx"))
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .map(|n| n as usize)
}

/// Pure — unit-tested. LM Studio's window for a model (`GET /api/v0/models/{id}`):
/// the loaded size, or the maximum when it isn't loaded.
pub fn lmstudio_window(model: &Value) -> Option<usize> {
    let size = |key: &str| model[key].as_u64().filter(|n| *n > 0);
    size("loaded_context_length").or_else(|| size("max_context_length")).map(|n| n as usize)
}

/// Pure — unit-tested. vLLM's window: `max_model_len` of the model in `GET /v1/models`.
pub fn vllm_window(models: &Value, model: &str) -> Option<usize> {
    models["data"]
        .as_array()?
        .iter()
        .find(|m| m["id"] == model)
        .and_then(|m| m["max_model_len"].as_u64())
        .filter(|n| *n > 0)
        .map(|n| n as usize)
}
```

In `src/providers.rs`, after `pub fn names`:

```rust
/// Pure — unit-tested. Whether `base_url` is on the host of a provider in
/// providers.json that isn't on this machine: a cloud service, whose window
/// is never probed.
pub fn is_known_cloud(base_url: &str) -> bool {
    let Some(host) = host_of(base_url) else { return false };
    if matches!(host, "localhost" | "127.0.0.1") {
        return false;
    }
    all().iter().any(|p| host_of(&p.base_url) == Some(host))
}

/// The host part of a URL: "http://localhost:11434/v1" → "localhost".
fn host_of(url: &str) -> Option<&str> {
    let authority = url.split_once("://")?.1.split('/').next()?;
    Some(authority.rsplit_once(':').map_or(authority, |(host, _)| host))
}
```

- [ ] **Step 4: Run the tests and see them pass**

Run: `cargo test --lib each_server_kind_gives_its_running_window` and `cargo test --lib cloud_hosts_are_known`
Expected: both PASS.

- [ ] **Step 5: Commit**

```bash
git add src/provider.rs src/providers.rs
git commit -m "Read the running window from Ollama, llama.cpp, LM Studio and vLLM answers"
```

---

### Task 2: Ask the server, with a label for where the number came from

**Files:**
- Modify: `src/provider.rs`: the `Model` trait (line 66), `OpenAICompatible` (struct at line 161, `new` at 183, `impl Model` at 340), tests
- Modify: `src/replay.rs:76-96`: `Recording` forwards
- Modify: `src/cli/session.rs:396-404`: `window_for`

**Interfaces:**
- Consumes: the Task 1 parsers and `crate::providers::is_known_cloud`.
- Produces:
  - `Model::window_and_source(&self) -> Option<(usize, &'static str)>`. The default is `self.context_window().map(|n| (n, "reported by the server"))`.
  - `OpenAICompatible.window_from_ollama: AtomicBool`, set when the window came from Ollama (used in Task 3).
  - Labels, exactly: `"running size reported by Ollama"`, `"reported by llama.cpp"`, `"reported by LM Studio"`, `"reported by vLLM"`, `"reported by OpenRouter"`, `"the model's maximum; Ollama may run it smaller"`, and `"reported by the server"` for a cloud server's `/api/show`.

- [ ] **Step 1: Write the failing test**

In `src/provider.rs` `mod tests`, add a stand-in server for GET requests and the test:

```rust
    /// A stand-in server: each path in `routes` answers its JSON (whatever
    /// the method), any other path 404. Runs until the tests end. Returns
    /// its address with /v1, as rak's base URLs have it.
    fn json_server(routes: Vec<(&'static str, String)>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut line = String::new();
                while reader.read_line(&mut line).map_or(false, |n| n > 2) {
                    line.clear();
                }
                let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
                let (status, body) = match routes.iter().find(|(p, _)| *p == path) {
                    Some((_, body)) => ("200 OK", body.clone()),
                    None => ("404 Not Found", "{}".to_string()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        url
    }

    #[test]
    fn the_window_comes_from_the_kind_of_server_that_answers() {
        let ps = json!({ "models": [{ "name": "qwen3:8b", "model": "qwen3:8b", "context_length": 8192 }] }).to_string();
        let ollama = OpenAICompatible::new(&json_server(vec![("/api/ps", ps)]), None, "qwen3:8b");
        assert_eq!(ollama.window_and_source(), Some((8192, "running size reported by Ollama")));
        assert_eq!(ollama.context_window(), Some(8192));

        let props = json!({ "default_generation_settings": { "n_ctx": 4096 } }).to_string();
        let llama = OpenAICompatible::new(&json_server(vec![("/props", props)]), None, "any");
        assert_eq!(llama.window_and_source(), Some((4096, "reported by llama.cpp")));

        let lm = json!({ "id": "m", "loaded_context_length": 16384, "max_context_length": 131072 }).to_string();
        let lmstudio = OpenAICompatible::new(&json_server(vec![("/api/v0/models/m", lm)]), None, "m");
        assert_eq!(lmstudio.window_and_source(), Some((16384, "reported by LM Studio")));

        let models = json!({ "data": [{ "id": "m", "max_model_len": 32768 }] }).to_string();
        let vllm = OpenAICompatible::new(&json_server(vec![("/v1/models", models)]), None, "m");
        assert_eq!(vllm.window_and_source(), Some((32768, "reported by vLLM")));

        // Ollama with the model not loaded yet: its maximum, said to be one.
        let show = json!({ "model_info": { "qwen3.context_length": 40960 } }).to_string();
        let routes = vec![("/api/ps", json!({ "models": [] }).to_string()), ("/api/show", show)];
        let unloaded = OpenAICompatible::new(&json_server(routes), None, "qwen3:8b");
        assert_eq!(unloaded.window_and_source(), Some((40960, "the model's maximum; Ollama may run it smaller")));

        let silent = OpenAICompatible::new(&json_server(vec![]), None, "m");
        assert_eq!(silent.window_and_source(), None);
    }
```

- [ ] **Step 2: Run it and see it fail**

Run: `cargo test --lib the_window_comes_from_the_kind_of_server_that_answers`
Expected: compile error: no method `window_and_source`.

- [ ] **Step 3: Add the trait method**

In `src/provider.rs`, in `pub trait Model`, after `fn context_window`:

```rust
    /// The window and where the number came from, for /usage and the start
    /// note. By default what `context_window` says.
    fn window_and_source(&self) -> Option<(usize, &'static str)> {
        self.context_window().map(|n| (n, "reported by the server"))
    }
```

- [ ] **Step 4: Probe in `OpenAICompatible`**

Add `use std::sync::atomic::{AtomicBool, Ordering};` to the imports at the top of `src/provider.rs`.

Add a field to `pub struct OpenAICompatible`, after `clients`:

```rust
    /// The window in use came from Ollama (running or maximum): it is asked
    /// again after the first request (`running_window`).
    window_from_ollama: AtomicBool,
```

In `OpenAICompatible::new`, add `window_from_ollama: AtomicBool::new(false),` to the struct literal.

In `impl OpenAICompatible` (after `fn openrouter_window`), add:

```rust
    /// The server's address without `/v1`: where Ollama's, llama.cpp's and
    /// LM Studio's own endpoints are.
    fn root(&self) -> &str {
        self.base_url.strip_suffix("/v1").unwrap_or(&self.base_url)
    }

    /// GET `url` with a short timeout; None on any failure.
    fn probe(&self, url: &str) -> Option<Value> {
        let mut request = self.http.get(url).timeout(Duration::from_secs(2));
        if let Some(key) = &self.api_key {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        request.call().ok()?.into_json().ok()
    }

    /// The window a local or self-hosted server runs, and which kind of
    /// server said: recognised by how it answers, not by the provider name.
    fn running_window_and_source(&self) -> Option<(usize, &'static str)> {
        let root = self.root();
        if let Some(n) = self.probe(&format!("{root}/api/ps")).and_then(|ps| ollama_running_window(&ps, &self.model)) {
            self.window_from_ollama.store(true, Ordering::Relaxed);
            return Some((n, "running size reported by Ollama"));
        }
        if let Some(n) = self.probe(&format!("{root}/props")).and_then(|props| llamacpp_window(&props)) {
            return Some((n, "reported by llama.cpp"));
        }
        if let Some(n) = self.probe(&format!("{root}/api/v0/models/{}", self.model)).and_then(|m| lmstudio_window(&m)) {
            return Some((n, "reported by LM Studio"));
        }
        if let Some(n) = self.probe(&format!("{}/models", self.base_url)).and_then(|m| vllm_window(&m, &self.model)) {
            return Some((n, "reported by vLLM"));
        }
        None
    }
```

In `impl Model for OpenAICompatible`, replace `fn context_window` with:

```rust
    fn context_window(&self) -> Option<usize> {
        self.window_and_source().map(|(n, _)| n)
    }

    /// OpenRouter as before; a server on no known cloud host is asked what it
    /// runs; then Ollama's maximum (`/api/show`), as before.
    fn window_and_source(&self) -> Option<(usize, &'static str)> {
        if self.base_url.contains("openrouter.ai") {
            return self.openrouter_window().map(|n| (n, "reported by OpenRouter"));
        }
        let cloud = crate::providers::is_known_cloud(&self.base_url);
        if !cloud {
            if let Some(found) = self.running_window_and_source() {
                return Some(found);
            }
        }
        let maximum = self.ollama_window()?;
        if cloud {
            return Some((maximum, "reported by the server"));
        }
        self.window_from_ollama.store(true, Ordering::Relaxed);
        Some((maximum, "the model's maximum; Ollama may run it smaller"))
    }
```

- [ ] **Step 5: Forward through `Recording`**

In `src/replay.rs`, in `impl Model for Recording`, after `fn context_window`:

```rust
    fn window_and_source(&self) -> Option<(usize, &'static str)> {
        self.inner.window_and_source()
    }
```

- [ ] **Step 6: Use it in `window_for`**

In `src/cli/session.rs`, replace the body of `window_for` (lines 396-404) with:

```rust
pub fn window_for(o: &Options, provider: &dyn Model) -> (usize, &'static str) {
    // Asking the server is a request: only when --context didn't say.
    match o.context {
        Some(n) => (n, "set with --context"),
        None => match provider.window_and_source() {
            Some(found) => found,
            None => (128_000, "assumed — the server didn't say; set it with --context"),
        },
    }
}
```

- [ ] **Step 7: Run the tests and see them pass**

Run: `cargo test --lib the_window_comes_from_the_kind_of_server_that_answers`
Expected: PASS.
Run: `cargo test`
Expected: all pass. A failing test that asserted the old label `"reported by the server"` for an Ollama or OpenRouter stand-in should be updated to the new label, and the change named in the commit message.

- [ ] **Step 8: Commit**

```bash
git add src/provider.rs src/replay.rs src/cli/session.rs
git commit -m "Ask a local server for the window it runs, and say where the number came from"
```

---

### Task 3: Check Ollama again after the first answer

**Files:**
- Modify: `src/provider.rs`: `Model::running_window` (default) and its `OpenAICompatible` impl
- Modify: `src/replay.rs`: `Recording` forwards it
- Modify: `src/agent.rs`: field `window_checked`, `call_model` (line 960), the turn loop (line 631), `set_model` (536), `Agent::context_window()`, tests
- Modify: `src/cli/chat.rs:1136`: `/usage`

**Interfaces:**
- Consumes: `OpenAICompatible.window_from_ollama`, `ollama_running_window`, `probe`, `root` from Tasks 1 and 2.
- Produces: `Model::running_window(&self) -> Option<usize>` (default None) and `Agent::context_window(&self) -> usize`.

- [ ] **Step 1: Write the failing test**

In `src/agent.rs` `mod tests`:

```rust
    /// Answers "done"; its server says it runs 8,192 tokens, and counts how
    /// often it was asked.
    struct RunsSmaller(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl Model for RunsSmaller {
        fn chat(&mut self, _messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            Ok(text("done"))
        }
        fn running_window(&self) -> Option<usize> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some(8_192)
        }
    }

    #[test]
    fn a_smaller_running_window_found_after_the_first_call_is_used() {
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut s = setup("running-window", vec![], 10);
        s.agent.set_context_window(128_000);
        s.agent.set_model(Box::new(RunsSmaller(asked.clone())));
        assert_eq!(s.agent.run("hi").outcome, Outcome::Done);
        assert_eq!(s.agent.context_window(), 8_192);
        assert_eq!(s.agent.run("again").outcome, Outcome::Done);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "asked once per model");
    }

    #[test]
    fn a_larger_running_window_changes_nothing() {
        let mut s = setup("running-window-larger", vec![], 10);
        s.agent.set_context_window(4_096);
        s.agent.set_model(Box::new(RunsSmaller(Default::default())));
        assert_eq!(s.agent.run("hi").outcome, Outcome::Done);
        assert_eq!(s.agent.context_window(), 4_096, "only ever lowered");
    }
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib running_window`
Expected: compile error: no method `running_window` in trait `Model`.

- [ ] **Step 3: Add `running_window`**

In `src/provider.rs`, in `pub trait Model`, after `window_and_source`:

```rust
    /// The window the server runs now, asked again after a request: Ollama
    /// loads a model at its own default size on rak's first request. None
    /// where the server can't say.
    fn running_window(&self) -> Option<usize> {
        None
    }
```

In `impl Model for OpenAICompatible`:

```rust
    fn running_window(&self) -> Option<usize> {
        if !self.window_from_ollama.load(Ordering::Relaxed) {
            return None;
        }
        let ps = self.probe(&format!("{}/api/ps", self.root()))?;
        ollama_running_window(&ps, &self.model)
    }
```

In `src/replay.rs`, in `impl Model for Recording`:

```rust
    fn running_window(&self) -> Option<usize> {
        self.inner.running_window()
    }
```

- [ ] **Step 4: Use it in the agent**

In `src/agent.rs`, add a field to `pub struct Agent` next to `last_prompt_tokens`:

```rust
    /// The server was asked, after this model's first call, what window it
    /// really runs (`Model::running_window`).
    window_checked: bool,
```

Add `window_checked: false,` to the struct literal in `Agent::new` (next to `last_prompt_tokens: 0,`). The compiler names any other literal that needs it.

Replace `set_model` with:

```rust
    pub fn set_model(&mut self, model: Box<dyn Model>) {
        self.model = model;
        self.window_checked = false;
    }
```

After `set_context_window`, add:

```rust
    /// The context window in use now: it may have been lowered during the
    /// session (`running_window`, a cut prompt).
    pub fn context_window(&self) -> usize {
        self.config.context_window
    }
```

In `call_model`, in the `Ok(reply) =>` arm, before `return Ok(reply);`:

```rust
                    if !self.window_checked {
                        self.window_checked = true;
                        if let Some(running) = self.model.running_window().filter(|n| *n < self.config.context_window) {
                            self.config.context_window = running;
                            let note = format!("the server runs this model with a {running}-token window; rak keeps within it from now on");
                            (self.on_event)(&Event::Note(&note));
                        }
                    }
```

In the turn loop of `run` (line 631, `for turn in 1..=self.config.max_turns {`), make the first line of the loop body recompute the budget, so a window lowered during the request applies from the next call:

```rust
        for turn in 1..=self.config.max_turns {
            budget = budget_for(self.config.context_window, definitions_size);
            self.fit(budget);
```

- [ ] **Step 5: Show the real window in `/usage`**

In `src/cli/chat.rs`, replace line 1136 with:

```rust
            let window = s.agent.context_window();
            let source = if window < s.window { "lowered: the server runs less than it first said" } else { s.window_source };
            println!("  window         {} tokens ({})", grouped(window as u64), source);
```

- [ ] **Step 6: Run the tests and see them pass**

Run: `cargo test --lib running_window`
Expected: both PASS.
Run: `cargo test`
Expected: all pass.

- [ ] **Step 7: Commit**

```bash
git add src/provider.rs src/replay.rs src/agent.rs src/cli/chat.rs
git commit -m "Ask Ollama again after the first answer: its running window can be smaller"
```

---

### Task 4: Notice a prompt the server cut anyway

**Files:**
- Modify: `src/agent.rs`: `prompt_was_cut` (pure), fields `last_sent` and `cut_warned`, `call_model`, `clear`, `set_model`, tests

**Interfaces:**
- Consumes: `conversation_size` (`src/agent.rs:1166`), `CHARS_PER_TOKEN`, `Event::Note`, `Agent::context_window()` from Task 3.
- Produces: `pub fn prompt_was_cut(before: (usize, u64), now: (usize, u64)) -> bool`. Each pair is (tokens rak sent by its estimate, tokens the server counted).

- [ ] **Step 1: Write the failing tests**

In `src/agent.rs` `mod tests`:

```rust
    #[test]
    fn a_prompt_that_stopped_being_counted_was_cut() {
        assert!(prompt_was_cut((6_000, 8_000), (9_000, 8_050)), "3,000 more sent, 50 more counted");
        assert!(!prompt_was_cut((3_000, 2_900), (5_000, 4_800)), "normal growth");
        assert!(!prompt_was_cut((9_000, 8_000), (5_000, 4_100)), "trimmed between calls: sent less");
        assert!(!prompt_was_cut((6_000, 8_000), (6_500, 8_010)), "under 1,000 more sent");
        assert!(!prompt_was_cut((6_000, 10), (9_000, 10)), "a count under 512 before: a stand-in or no usage");
        assert!(!prompt_was_cut((6_000, 8_000), (9_000, 0)), "the server reported nothing");
    }

    /// Every reply counts the same 8,000 input tokens, as a server that cuts at 8,000 would.
    struct CutsAt8000;

    impl Model for CutsAt8000 {
        fn chat(&mut self, messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            let usage = Usage { input: 8_000, output: 2, ..Default::default() };
            if messages.len() < 6 {
                let args = json!({ "command": "printf '%.0s0123456789' $(seq 1 1500)" }).to_string();
                let call = ToolCall { id: format!("c{}", messages.len()), name: "run_shell".into(), arguments: args };
                return Ok(Reply { content: String::new(), tool_calls: vec![call], usage, native: None });
            }
            Ok(Reply { content: "done".into(), tool_calls: vec![], usage, native: None })
        }
    }

    #[test]
    fn a_cut_prompt_lowers_the_window_and_is_said_once() {
        let mut s = setup("cut", vec![], 10);
        s.agent.set_context_window(128_000);
        s.agent.set_model(Box::new(CutsAt8000));
        let notes = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let seen = notes.clone();
        s.agent.on_event(move |e| {
            if let Event::Note(n) = e {
                seen.borrow_mut().push(n.to_string());
            }
        });
        s.agent.run("go");
        assert_eq!(s.agent.context_window(), 7_200, "nine tenths of what the server counted");
        let cut: Vec<_> = notes.borrow().iter().filter(|n| n.contains("dropped part of the conversation")).cloned().collect();
        assert_eq!(cut.len(), 1, "{:?}", notes.borrow());
    }
```

`setup` builds the agent with `core_tools(&ctx, false)`, which includes `run_shell`, and existing tests already run shell commands through it (see the test that runs `echo x > a.txt`). Each call adds a 15,000-character output, about 5,000 tokens by rak's estimate, so the second call meets the rule. `run_shell` may trim a long output, but each call still adds far more than the 3,000 characters (1,000 tokens) the rule needs.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib cut`
Expected: compile error: cannot find function `prompt_was_cut`.

- [ ] **Step 3: Write the rule and use it**

In `src/agent.rs`, next to `conversation_size`:

```rust
/// Pure — unit-tested. Whether the server cut the prompt: since the last
/// call rak sent at least 1,000 tokens more (its estimate), yet the server
/// counted less than a tenth of that. A server that cuts stops counting at
/// its window however much more is sent. Each pair is (sent by rak's
/// estimate, counted by the server). Growth is compared, not sizes: rak's
/// estimate can be far off for some text, a stalled count can't.
pub fn prompt_was_cut(before: (usize, u64), now: (usize, u64)) -> bool {
    let sent_more = now.0.saturating_sub(before.0);
    let counted_more = now.1.saturating_sub(before.1) as usize;
    before.1 >= 512 && now.1 > 0 && sent_more >= 1_000 && counted_more * 10 < sent_more
}
```

Add fields to `pub struct Agent`, next to `window_checked`:

```rust
    /// The latest call: (tokens sent by rak's estimate, tokens the server counted).
    last_sent: Option<(usize, u64)>,
    /// A cut prompt was found and said this session; it is said once.
    cut_warned: bool,
```

In `Agent::new`: `last_sent: None,` and `cut_warned: false,`.

In `set_model` add `self.last_sent = None;`. In `clear` add `self.last_sent = None;`.

Add a method in `impl Agent`, after `call_model`:

```rust
    /// The backstop for a server that cuts a prompt without saying: when
    /// `prompt_was_cut`, keep within what it counted from the next call on,
    /// and say so once.
    fn check_cut(&mut self, sent: usize, counted: u64) {
        let Some(before) = self.last_sent.replace((sent, counted)) else { return };
        if self.cut_warned || !prompt_was_cut(before, (sent, counted)) {
            return;
        }
        self.cut_warned = true;
        let window = (counted as usize * 9 / 10).min(self.config.context_window);
        self.config.context_window = window;
        let note = format!(
            "the server dropped part of the conversation: it seems to run a window of about {} tokens, and rak keeps \
             within that now. Set --context {window}, or give the server a bigger window (OLLAMA_CONTEXT_LENGTH for Ollama).",
            counted
        );
        (self.on_event)(&Event::Note(&note));
    }
```

In `call_model`, in the `Ok(reply) =>` arm, before the `window_checked` block from Task 3:

```rust
                    let definitions_chars: usize = definitions.iter().map(|d| d.to_string().len()).sum();
                    let sent = (conversation_size(&self.messages) + definitions_chars) / CHARS_PER_TOKEN;
                    self.check_cut(sent, reply.usage.input);
```

- [ ] **Step 4: Run the tests and see them pass**

Run: `cargo test --lib cut`
Expected: both PASS.
Run: `cargo test`
Expected: all pass. Existing tests use replies that count 10 input tokens, under the 512 floor, so the rule stays quiet for them.

- [ ] **Step 5: Commit**

```bash
git add src/agent.rs
git commit -m "Notice a prompt the server cut without saying, keep within its window, and say so"
```

---

### Task 5: Say it at the start when the window is small

**Files:**
- Modify: `src/cli/session.rs`: `small_window_note` (pure, next to `window_for`), pushed to `mcp_problems` (after line 796), tests in `mod tests` (line 1769)

**Interfaces:**
- Consumes: `window`, `window_source` (computed at line 547) and `model_name`.
- Produces: `pub fn small_window_note(window: usize, source: &str, model: &str) -> Option<String>`.

- [ ] **Step 1: Write the failing test**

In `src/cli/session.rs` `mod tests`:

```rust
    #[test]
    fn a_small_window_is_said_with_how_to_get_more_room() {
        let ollama = small_window_note(8_192, "running size reported by Ollama", "qwen3.6:35b").unwrap();
        assert!(ollama.contains("qwen3.6:35b") && ollama.contains("8,192") && ollama.contains("OLLAMA_CONTEXT_LENGTH"), "{ollama}");
        let llama = small_window_note(4_096, "reported by llama.cpp", "m").unwrap();
        assert!(llama.contains("-c"), "{llama}");
        let set = small_window_note(16_384, "set with --context", "m").unwrap();
        assert!(!set.contains("OLLAMA") && set.contains("16,384"), "{set}");
        assert_eq!(small_window_note(16_385, "running size reported by Ollama", "m"), None);
        assert_eq!(small_window_note(128_000, "reported by the server", "m"), None);
    }
```

- [ ] **Step 2: Run it and see it fail**

Run: `cargo test --bin rak a_small_window_is_said`
Expected: compile error: cannot find function `small_window_note`.

- [ ] **Step 3: Write it and show it**

In `src/cli/session.rs`, after `window_for`:

```rust
/// Pure — unit-tested. The start note for a window of 16,384 tokens or
/// fewer: where the number came from and how to get more room.
pub fn small_window_note(window: usize, source: &str, model: &str) -> Option<String> {
    if window > 16_384 {
        return None;
    }
    let more = if source.contains("Ollama") {
        " For more room, set OLLAMA_CONTEXT_LENGTH on the server."
    } else if source.contains("llama.cpp") {
        " For more room, start llama-server with a larger -c."
    } else {
        ""
    };
    Some(format!(
        "{model} has a {}-token window ({source}), so rak trims and summarizes early.{more}",
        super::welcome::grouped(window as u64)
    ))
}
```

After `mcp_problems.append(&mut own_tool_problems);` (line 796), add:

```rust
    mcp_problems.extend(small_window_note(window, window_source, &model_name));
```

Check that `window`, `window_source` and `model_name` are in scope there (they're computed at line 547 and used at line 899). If `model_name` was moved before line 796, use the variable that holds the model's name at that point.

- [ ] **Step 4: Run the tests and see them pass**

Run: `cargo test --bin rak a_small_window_is_said`
Expected: PASS.
Run: `cargo test`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/cli/session.rs
git commit -m "Say at the start when the window is small, and how to get more room"
```

---

### Task 6: Live checks, no-regression run, and docs

**Files:**
- Modify: `README.md` (Status, "Known limits")
- Modify: `docs/providers.md` (a new short section after "Choosing a provider and model")

- [ ] **Step 1: Build and install the binary under test**

Run: `cargo build --release && ./target/release/rak --version`
Expected: the version prints. Use `./target/release/rak` in the steps below, not `~/.local/bin/rak`.

- [ ] **Step 2: Live: Ollama with a small running window**

Load a local model at 4,096 tokens, then ask rak something:

```bash
curl -s localhost:11434/api/generate -d '{"model":"qwen3:0.6b","prompt":"hi","stream":false,"options":{"num_predict":1,"num_ctx":4096}}' >/dev/null
./target/release/rak --provider ollama -m qwen3:0.6b -y --json "Reply with only: ok" 2>&1 | tail -5
```

Expected: rak's first request reloads the model at the server's default (Ollama does this through `/v1`), so the start note may show the maximum. Then confirm the re-check: run `./target/release/rak --provider ollama -m qwen3:0.6b` as a chat, send one message, run `/usage`, and check that the window line matches what `curl -s localhost:11434/api/ps` reports for `qwen3:0.6b`. Write down what happened, with the numbers.

- [ ] **Step 3: Live: the backstop**

If the machine's Ollama default window is small enough to fill (check `curl -s localhost:11434/api/ps` after a `/v1` request), run a request that reads several large files with `--context 128000` forced, and check that the "dropped part of the conversation" note appears once. If the default is too large to fill on this machine, say so in the report; Task 4's unit tests cover the rule.

- [ ] **Step 4: Live: llama.cpp, if available**

If `llama-server` is installed: `llama-server -m <a small gguf> -c 4096 --port 8080`, then `./target/release/rak --provider llamacpp -m any -y --json "Reply with only: ok"`. Expected: the start note says 4,096 "reported by llama.cpp". If `/props` turns out to have a different shape on this version, fix `llamacpp_window` with a test from the real answer. If llama-server isn't available, say so.

- [ ] **Step 5: No regression on a cloud model**

Run the existing benchmark on the same cloud model as earlier results:

```bash
python3 bench/run.py --help
```

Pick the invocation that matches the latest results in `docs/benchmarks.md` and run it with this binary on `PATH` first. Compare passed tasks and input tokens with the latest recorded run. Expected: the same results, with tokens within normal run-to-run noise (the cloud path didn't change). Report the numbers either way.

- [ ] **Step 6: Update the docs**

In `README.md`, in "Known limits", replace:

```
- The window shown for a local Ollama model is the model's maximum; Ollama may run it with a smaller one.
```

with:

```
- rak asks a local server for the window it really runs (Ollama, llama.cpp, LM Studio, vLLM), and notices when a server cuts a prompt without saying. A server that says nothing gets an assumed 128,000; set `--context` for it.
```

In `docs/providers.md`, after the "Choosing a provider and model" section, add:

```markdown
## The context window

rak keeps each request within the model's context window: it drops old tool output and summarizes
before the window fills. It finds the window this way:

1. `--context N`, when you give it.
2. A local or self-hosted server is asked what it runs: Ollama (`/api/ps`), llama.cpp (`/props`),
   LM Studio and vLLM. Ollama is asked again after the first answer, because it loads a model at its own
   default size.
3. Otherwise what the provider says for the model, or 128,000 when it says nothing.

`/usage` shows the window and where the number came from. When it is 16,384 tokens or fewer, rak says so
at the start.

A server that cuts a long prompt without saying (Ollama does) would leave the model without the start of
the conversation, its instructions included. rak notices when its prompts stop being counted, keeps within
the size the server counted from then on, and says so once.

For more room with Ollama, set `OLLAMA_CONTEXT_LENGTH` where the Ollama server runs. For llama.cpp,
start `llama-server` with a larger `-c`.
```

- [ ] **Step 7: Run everything once more**

Run: `cargo test && cargo clippy --all-targets -- -D warnings`
Expected: all pass, no warnings.

- [ ] **Step 8: Commit**

```bash
git add README.md docs/providers.md
git commit -m "Docs: how rak finds the context window"
```

- [ ] **Step 9: Report**

Write a short report: what each live check showed, with numbers; the benchmark comparison; anything that differed from the spec. Don't release or tag. Releasing is the owner's call.
