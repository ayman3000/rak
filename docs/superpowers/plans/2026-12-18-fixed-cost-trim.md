# Fixed-Cost Trim Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Send less with every model call: rak's rarely used tools wait in `load_tools` groups, the always-sent tool descriptions and the system prompt get shorter, and every rule the benchmarks proved stays.

**Architecture:** rak already hides MCP tools and `run_terminal` behind `ToolGroup`s (src/agent.rs): one line per group in the prompt, definitions sent once `load_tools` loads the group, a hidden tool called by name still runs and loads its group. A new pure module `src/tool_groups.rs` names rak's own groups; src/cli/session.rs adds them to the deferred list. Descriptions and prompt text are rewritten in place, with size tests so they can't grow back unnoticed. A capture script measures what is sent; the benchmarks decide whether it ships.

**Tech Stack:** Rust (no new crates), Python 3 for bench scripts.

Spec: docs/superpowers/specs/2026-12-18-fixed-cost-trim-design.md

## Global Constraints

- No new crates. `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test` clean after every task.
- Always sent: `list_dir`, `search_files`, `code_map`, `read_file`, `write_file`, `edit_file`, `run_shell`, `todo`, and `use_skill` when there are skills.
- Groups, exactly: `helpers` (delegate), `web` (fetch_url, web_search), `media` (view_image, use_engine), `brainstorm` (brainstorm), `patch` (apply_patch), `keep` (remember, save_skill, set_skill, save_tool, save_routine, workflow, past_chats). A group with none of its tools present is left out.
- An explicit `--tools` list means "these tools": with `--tools`, rak's own groups are not made, so every listed tool is sent from the start.
- Rules that stay, meaning unchanged: read before editing; todo plan for 3+ steps with `[done: n]`; never change a test you were asked to make pass; report only what a command in this conversation did and say what couldn't be checked; check the request again before answering; keep contracts; check symptoms with cases from the request's words, docs win over code; know when you are done.
- No tool behaviour changes and no parameter is removed.
- Size targets: base `system_prompt()` ≤ 1,900 characters (cwd `/p`, not read-only, no notes); the seven core tools' definitions (list_dir, search_files, code_map, read_file, write_file, edit_file, run_shell) ≤ 3,800 characters of JSON together.
- Token targets (measured, Task 4): one-off first call ≤ 1,600 tokens on kimi-k2.6; chat first call ≤ 2,000.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Don't touch the untracked `docs/design/` and `bench/small_window/`.

---

### Task 1: rak's own tools wait in groups

**Files:**
- Create: `src/tool_groups.rs`
- Modify: `src/lib.rs` (add `pub mod tool_groups;`)
- Modify: `src/agent.rs` (`load_group`, `groups`, `restore`; remove `DELEGATE_NOTE` from `system_prompt`)
- Modify: `src/delegate.rs` (`base_description!` gains the delegate note's unique advice)
- Modify: `src/cli/session.rs` (add own groups to `deferred` before `Agent::new`, around line 1011–1050)
- Modify: `src/cli/chat.rs` (`/brainstorm on` loads the group; `/tools` shows groups)
- Modify: `docs/tools.md`, `docs/usage.md`

**Interfaces:**
- Produces: `rak::tool_groups::OWN_GROUPS: &[(&str, &str, &[&str])]`, `rak::tool_groups::own_groups(present: &[&str], taken: &[&str]) -> Vec<ToolGroup>`, `rak::tool_groups::group_of(tool: &str) -> Option<&'static str>`, `Agent::load_group(&mut self, id: &str) -> bool`, `Agent::groups(&self) -> &[ToolGroup]`.

- [ ] **Step 1: Write the failing tests for the pure module**

Create `src/tool_groups.rs` with only the tests first (the module body comes in Step 3):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_tools_present_go_in_a_group_and_empty_groups_are_left_out() {
        let groups = own_groups(&["read_file", "delegate", "fetch_url", "view_image"], &[]);
        let ids: Vec<&str> = groups.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["helpers", "web", "media"]);
        assert_eq!(groups[1].tools, ["fetch_url"], "web_search isn't there without a key");
        assert!(groups.iter().all(|g| !g.tools.iter().any(|t| t == "read_file")), "read_file is always sent");
    }

    #[test]
    fn a_group_id_already_taken_by_an_mcp_server_is_skipped() {
        let groups = own_groups(&["fetch_url", "delegate"], &["web"]);
        assert_eq!(groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["helpers"]);
    }

    #[test]
    fn the_chat_only_tools_wait_in_keep() {
        let present = ["remember", "save_skill", "set_skill", "save_tool", "save_routine", "workflow", "past_chats"];
        let groups = own_groups(&present, &[]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, "keep");
        assert_eq!(groups[0].tools, present);
    }

    #[test]
    fn group_of_names_a_tools_group() {
        assert_eq!(group_of("apply_patch"), Some("patch"));
        assert_eq!(group_of("brainstorm"), Some("brainstorm"));
        assert_eq!(group_of("edit_file"), None);
    }
}
```

Add `pub mod tool_groups;` to `src/lib.rs` (next to the other `pub mod` lines).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test --lib tool_groups`
Expected: FAIL to compile: `cannot find function own_groups`.

- [ ] **Step 3: Write the module**

Put this above the tests in `src/tool_groups.rs`:

```rust
//! rak's own tools that most tasks never use wait in groups, like an MCP
//! server's: the prompt carries one line per group and a group's
//! definitions are sent only once the model loads it (see `ToolGroup` in
//! agent.rs). Measured 2026-12-18: on small tasks models used read_file,
//! edit_file, write_file, run_shell, list_dir and todo; the rest cost about
//! 2,000 tokens on every call of a chat.

use crate::agent::ToolGroup;

/// (group id, its line in the prompt, its tools).
pub const OWN_GROUPS: &[(&str, &str, &[&str])] = &[
    (
        "helpers",
        "Helper agents: hand off a big read-only search, parts that change separate files side by side, or (in a chat) work in the background",
        &["delegate"],
    ),
    ("web", "Read a web page, or search the web", &["fetch_url", "web_search"]),
    ("media", "Look at an image file; make videos (Remotion) or PDF documents (Typst)", &["view_image", "use_engine"]),
    ("brainstorm", "Talk a question through with another model set up here", &["brainstorm"]),
    ("patch", "Several changes to one file as one all-or-nothing step", &["apply_patch"]),
    (
        "keep",
        "Keep things for later: notes, skills, tools of your own, routines, workflows; switch a skill off; look in earlier chats",
        &["remember", "save_skill", "set_skill", "save_tool", "save_routine", "workflow", "past_chats"],
    ),
];

/// Pure, unit-tested. The groups for the tools `present` in this session,
/// each with only its tools that are there; a group with none is left out,
/// and so is one whose id is `taken` (an MCP server of that name).
pub fn own_groups(present: &[&str], taken: &[&str]) -> Vec<ToolGroup> {
    OWN_GROUPS
        .iter()
        .filter(|(id, _, _)| !taken.contains(id))
        .map(|(id, line, tools)| ToolGroup {
            id: id.to_string(),
            description: line.to_string(),
            tools: tools.iter().filter(|t| present.contains(t)).map(|t| t.to_string()).collect(),
        })
        .filter(|group| !group.tools.is_empty())
        .collect()
}

/// The own group a tool waits in, if any.
pub fn group_of(tool: &str) -> Option<&'static str> {
    OWN_GROUPS.iter().find(|(_, _, tools)| tools.contains(&tool)).map(|(id, _, _)| *id)
}
```

- [ ] **Step 4: Run them to see them pass**

Run: `cargo test --lib tool_groups`
Expected: 4 passed.

- [ ] **Step 5: Failing tests for the agent's side**

Add to the `tests` module in `src/agent.rs` (next to `a_deferred_tool_called_anyway_runs_and_loads_its_group`):

```rust
    #[test]
    fn load_group_loads_a_known_group_once_and_refuses_an_unknown_one() {
        let mut s = setup("load-group", vec![], 10);
        s.agent.defer(vec![ToolGroup { id: "look".into(), description: "x".into(), tools: vec!["list_dir".into()] }]);
        assert!(s.agent.load_group("look"));
        assert!(s.agent.load_group("look"));
        assert_eq!(s.agent.loaded_groups(), ["look"], "loaded once");
        assert!(!s.agent.load_group("nope"));
        assert_eq!(s.agent.groups().len(), 1);
    }

    #[test]
    fn a_resumed_chat_loads_the_groups_its_history_used() {
        let mut s = setup("restore-groups", vec![], 10);
        s.agent.defer(vec![
            ToolGroup { id: "look".into(), description: "x".into(), tools: vec!["list_dir".into()] },
            ToolGroup { id: "find".into(), description: "y".into(), tools: vec!["search_files".into()] },
        ]);
        s.agent.restore(vec![
            json!({ "role": "user", "content": "list" }),
            json!({ "role": "assistant", "content": "", "tool_calls": [{ "id": "c1", "type": "function", "function": { "name": "list_dir", "arguments": "{}" } }] }),
            json!({ "role": "tool", "tool_call_id": "c1", "content": "a.txt" }),
        ]);
        assert_eq!(s.agent.loaded_groups(), ["look"], "only the group whose tool was used");
    }
```

- [ ] **Step 6: Run them to see them fail**

Run: `cargo test --lib agent::tests::load_group agent::tests::a_resumed_chat`
Expected: FAIL to compile: no method `load_group` / `groups`.

- [ ] **Step 7: Implement in src/agent.rs**

Next to `pub fn loaded_groups` add:

```rust
    /// The groups hidden until loaded (rak's own and MCP servers').
    pub fn groups(&self) -> &[ToolGroup] {
        &self.groups
    }

    /// Loads a group without the model asking: the situation already says
    /// it is needed (`/brainstorm on`). False for a group there isn't.
    pub fn load_group(&mut self, id: &str) -> bool {
        if !self.groups.iter().any(|g| g.id == id) {
            return false;
        }
        if !self.loaded.iter().any(|l| l == id) {
            self.loaded.push(id.to_string());
        }
        true
    }
```

Replace `restore` with:

```rust
    /// Picks up a saved conversation under this agent's system prompt. The
    /// groups whose tools it used are loaded again, so their definitions are
    /// there for the calls in its history.
    pub fn restore(&mut self, history: Vec<Value>) {
        self.clear();
        self.messages.extend(history.into_iter().filter(|m| m["role"] != "system"));
        let used: Vec<String> = self.messages[1..]
            .iter()
            .filter_map(|m| m["tool_calls"].as_array())
            .flatten()
            .filter_map(|call| call["function"]["name"].as_str().map(str::to_string))
            .collect();
        let ids: Vec<String> =
            self.groups.iter().filter(|g| g.tools.iter().any(|t| used.contains(t))).map(|g| g.id.clone()).collect();
        for id in ids {
            self.load_group(&id);
        }
    }
```

- [ ] **Step 8: Run the agent tests**

Run: `cargo test --lib agent::tests`
Expected: all pass, the two new ones included.

- [ ] **Step 9: The delegate note moves into delegate's description**

In `src/agent.rs`, delete the line `{DELEGATE_NOTE}\n\` from the `format!` in `system_prompt` and delete `pub const DELEGATE_NOTE` (it has no other users: `grep -rn DELEGATE_NOTE src` shows only agent.rs). In `src/delegate.rs`, end `base_description!()`'s text with this sentence (inside the same string, after "…before you rely on it."):

```
 Don't delegate a small or one-file change, or parts that depend on each other's results: do those yourself. When helpers finish, build or test the combined result yourself before saying it works.
```

Run: `cargo test` — fix any test that asserted on the delegate note's text in the prompt (search: `grep -rn "Sub-agents" src`) by asserting the new sentence is in `delegate`'s description instead.

- [ ] **Step 10: Session adds the own groups**

In `src/cli/session.rs`, just before `let learns = tools.iter().any(|t| t.name() == "save_skill");` (after the `if let Some(list) = &o.tools { … }` block):

```rust
    // rak's own rarely used tools wait in groups, like an MCP server's
    // (src/tool_groups.rs). An explicit --tools list means those tools, so
    // it sends them all from the start.
    if o.tools.is_none() {
        let present: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        let taken: Vec<&str> = deferred.iter().map(|g| g.id.as_str()).collect();
        let own = rak::tool_groups::own_groups(&present, &taken);
        deferred.extend(own);
    }
```

(The borrow of `deferred` for `taken` ends before `extend` because `own` is built first; if the compiler disagrees, collect `taken` as `Vec<String>`.)

- [ ] **Step 11: `/brainstorm on` loads its group; `/tools` shows groups**

In `src/cli/chat.rs`, in `brainstorm_command`, right after `*b.mode.borrow_mut() = Some((p, m));` add:

```rust
                    // It will be used at every decision: send its definition now.
                    s.agent.load_group("brainstorm");
```

(If `b` borrows `s`, the `b` there is an `Rc` clone (`s.brainstorm.clone()`), so `s.agent` is free.)

In the `"tools" =>` arm, after the loop that prints each tool, add:

```rust
            let loaded = s.agent.loaded_groups().to_vec();
            for group in s.agent.groups() {
                let state = if loaded.contains(&group.id) { "loaded" } else { "loads when needed" };
                println!("  {}  {}", paint(color, Style::Cyan, &group.id), dim(&format!("{} ({state})", group.tools.join(", "))));
            }
```

Keep the loop above it as is: `s.agent.tools()` lists every tool, hidden ones too, which is what `/tools` promises ("the tools the agent can use").

- [ ] **Step 12: Session tests**

Add to `src/cli/session.rs`'s tests (find the module with `#[cfg(test)]`; follow how other tests there build `Options`, e.g. search `fn big_projects` tests) a test of the decision only, as a pure helper. Extract the decision into:

```rust
/// Pure, unit-tested. rak's own groups for this session: none with an
/// explicit --tools list.
fn own_groups_for(tools_option: Option<&[String]>, present: &[&str], taken: &[&str]) -> Vec<rak::agent::ToolGroup> {
    if tools_option.is_some() {
        return Vec::new();
    }
    rak::tool_groups::own_groups(present, taken)
}
```

use it in Step 10's block (`deferred.extend(own_groups_for(o.tools.as_deref(), &present, &taken))`), and test:

```rust
    #[test]
    fn own_groups_are_made_unless_tools_were_listed() {
        let present = ["read_file", "delegate", "apply_patch"];
        let made = own_groups_for(None, &present, &[]);
        assert_eq!(made.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["helpers", "patch"]);
        let listed = vec!["delegate".to_string()];
        assert!(own_groups_for(Some(&listed), &present, &[]).is_empty());
    }
```

Run: `cargo test` — all pass. Then run rak once against the capture server to see the groups (Task 4 makes this a script; here a quick check): `cargo build --release` and `./target/release/rak -y --log /tmp/claude-501/l.jsonl -m kimi-k2.6:cloud --provider ollama "reply with: hi"`; the log's `start` event lists every tool, and the first `model_call`'s `input_tokens` should be well under the 3,081 of today.

- [ ] **Step 13: Docs**

`docs/tools.md`: after the tools table, add a section:

```markdown
## Tool groups

Most tasks use a few tools: reading, editing, writing, the shell, listing, the task list. The rest wait in groups, so their definitions aren't sent with every call. The model sees one line per group and loads a group when it needs it (`load_tools`); from then on its tools are sent for the rest of the conversation. A tool called before its group is loaded still runs, and loads its group.

| Group | Tools |
|---|---|
| `helpers` | delegate |
| `web` | fetch_url, web_search |
| `media` | view_image, use_engine |
| `brainstorm` | brainstorm (loaded at once by `/brainstorm on`) |
| `patch` | apply_patch |
| `keep` | remember, save_skill, set_skill, save_tool, save_routine, workflow, past_chats |

A resumed chat loads the groups it used. `--tools` sends exactly the tools it lists, from the start. `/tools` shows each group and whether it is loaded.
```

`docs/usage.md`: in the `/tools` row, add "; tool groups and whether each is loaded".

- [ ] **Step 14: fmt, clippy, test, commit**

```bash
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
git add src/tool_groups.rs src/lib.rs src/agent.rs src/delegate.rs src/cli/session.rs src/cli/chat.rs docs/tools.md docs/usage.md
git commit -m "Rarely used tools wait in groups (helpers, web, media, brainstorm, patch, keep), loaded when needed

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: Shorter descriptions for the always-sent tools

**Files:**
- Modify: `src/tools/fs.rs` (list_dir, search_files, read_file, write_file, edit_file), `src/tools/map.rs` (code_map), `src/tools/shell.rs` (run_shell), `src/tools/todo.rs` (todo), and use_skill's file (`grep -rn '"Load a skill' src` finds it)
- Test: `src/agent.rs` tests (size test)

**Interfaces:**
- Consumes: nothing from Task 1.
- Produces: nothing new; same names and parameters.

- [ ] **Step 1: The failing size test**

Add to `src/agent.rs` tests:

```rust
    #[test]
    fn the_always_sent_core_tools_stay_small() {
        let dir = temp_dir("core-size");
        let ctx = Ctx::new(&dir, false);
        let core = ["list_dir", "search_files", "code_map", "read_file", "write_file", "edit_file", "run_shell"];
        let size: usize = core_tools(&ctx, false)
            .iter()
            .filter(|t| core.contains(&t.name()))
            .map(|t| definition(t.as_ref()).to_string().len())
            .sum();
        assert!(size <= 3_800, "the seven core definitions are {size} characters; keep them at or under 3,800");
    }
```

(`definition` is the function `definitions()` uses for one tool; if it is private to the module, the test module can still call it.)

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test --lib agent::tests::the_always_sent_core_tools_stay_small`
Expected: FAIL: "the seven core definitions are 59xx characters".

- [ ] **Step 3: Rewrite the descriptions**

Use exactly these texts (descriptions only; names, types, `required` and enums unchanged):

**list_dir** — description: `List a folder; folders end with /.` · path: `Folder (default: the project).` · show_hidden: `Include dotfiles.`

**search_files** — description: ``Find files by `name` (part of the filename) and/or `contains` (text inside), case-insensitive. Returns paths read_file opens as they are. Skips .git, node_modules, target, .build.`` · directory: `Folder to search (~ is expanded).` · name: `Part of the filename.` · contains: `Text inside the file.` · max_results: `Default 100.`

**code_map** — description: `Every source file with the functions, types and classes it defines and their lines. Use it first in an unfamiliar or large project, then read only what you need.` · path: `Folder (default: the project).`

**read_file** — description: `Read a text file. Files up to 40,000 characters come back whole: read them in one call. In a big file, read a part with start_line and end_line (from code_map), a whole function or more; every call resends the conversation, so few large reads beat many small ones.` · path: `File path (~ is expanded).` · start_line: `First line (1-based).` · end_line: `Last line (default start_line + 200).` · offset: `Character offset, to page through a huge file.` · limit: `Characters to read (default 40000).`

**write_file** — description: ``Write a text file, creating missing folders; replaces it unless `append` is set.`` · path: `File path (~ is expanded).` · content: `The text.` · append: `Append instead (default false).`

**edit_file** — description: ``Replace exact text in a file. `old_text` must occur once (add nearby lines to make it unique) or set `replace_all`. Several changes to one file go in `edits`, applied in order, all or nothing. If the text isn't found, the error shows the closest lines.`` · path: `File path (~ is expanded).` · old_text: `Exact text, copied from the file.` · new_text: `The replacement.` · replace_all: `Replace every occurrence.` · edits: `Several changes, instead of old_text and new_text.` · inside `edits` items: drop the three property descriptions (types and `required` stay).

**run_shell** — description: ``Run a shell command; returns its output and exit code. `timeout_seconds` defaults to 120: set it from how long the command needs (up to 900). For a server, set `background`: it keeps running and you get its pid.`` · command: `The command.` · working_directory: `Folder to run in (~ is expanded).` · timeout_seconds: `Seconds before it is stopped (default 120, up to 900).` · background: `Keep running (servers); returns the pid at once.`

Keep any extra sentence `run_shell` appends at run time (the terminal-check note) as it is.

**todo** — description: ``Your plan for work with three or more steps: 3-7 steps, each something the request asks for that can be checked ("output sorted newest first", not "write the code"). Send it with your first reads. Mark steps done by writing [done: n] in your reply; call todo again only to change the plan.``

**use_skill** — description: `Load a skill's instructions by its name in the skills list. Do it before a task that matches one, then follow them.` · name: `The skill's exact name.`

Tests elsewhere may assert on old description words (search each old phrase with `grep -rn`); update them to the new text, keeping what they check (e.g. that read_file's description mentions start_line).

- [ ] **Step 4: Run all tests**

Run: `cargo test`
Expected: all pass, the size test included. If the size test still fails, print the size per tool (temporarily) and shorten parameter descriptions further, never removing a parameter.

- [ ] **Step 5: fmt, clippy, commit**

```bash
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
git add -A src
git commit -m "Shorter descriptions for the tools sent with every call

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 3: The same rules in fewer words

**Files:**
- Modify: `src/agent.rs` (`system_prompt`), `src/skills/save.rs` (`LEARNING`), `src/notes.rs` (`prompt_block`, the no-notes text), `src/skills/mod.rs` (the skills index header)
- Test: `src/agent.rs` tests

**Interfaces:** none new.

- [ ] **Step 1: The failing size test**

Add to `src/agent.rs` tests:

```rust
    #[test]
    fn the_base_prompt_stays_small_and_keeps_its_rules() {
        let p = system_prompt(std::path::Path::new("/p"), false, None);
        assert!(p.len() <= 1_900, "the base prompt is {} characters; keep it at or under 1,900", p.len());
        for rule in [
            "Read the files the request names",
            "Never edit a file you haven't read",
            "[done: n]",
            "never the tests pass the code",
            "Report only what happened",
            "read the request again",
            "Keep contracts",
            "the docs win",
            "stop",
        ] {
            assert!(p.contains(rule), "missing {rule:?}: {p}");
        }
    }
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test --lib agent::tests::the_base_prompt_stays_small`
Expected: FAIL on the length (about 3,000 today without the delegate note).

- [ ] **Step 3: The new prompt**

Replace the `format!` text in `system_prompt` (src/agent.rs) with exactly:

```rust
    let mut prompt = format!(
        "You are rak, a coding agent working in a terminal on {os}.\n\
         The project folder is {}. Relative paths resolve there.\n\
         Read the files the request names; list or map the project only to find something, in the same reply as \
         your first reads. Never edit a file you haven't read. Make focused edits; after changing code, build or \
         test it with run_shell.\n\
         For work with three or more steps, make a short plan with todo (when you have it) in the same reply as your \
         first reads: each step something the request asks for that you can check. Keep thinking short. Mark steps \
         done by writing [done: n] in your reply.\n\
         Make independent tool calls together in one reply, and join related shell commands in one run_shell call \
         (a && b).\n\
         Make the code pass the tests, never the tests pass the code: don't edit or delete a test you were asked to \
         make pass (adding one is fine). If a test looks wrong, say so and stop.\n\
         Report only what happened: say you ran or verified something only if a command in this conversation did \
         it, and whether it passed; a log you haven't read checks nothing. Say what you could not check, and why.\n\
         Before you answer, read the request again and check each thing it asks for (names, paths, formats, the \
         cases it mentions) against what you made. Fix what is missing.\n\
         Keep contracts: the names, arguments and file layout that the request, the docs or the code imply. Check \
         symptoms and rules with cases built from the request's own words; where docs and code disagree, the docs \
         win.\n\
         When what was asked works and is checked, stop; name further ideas as next steps instead of doing them.\n\
         Answer concisely (Markdown is fine) and finish with a short summary of what you did.",
        cwd.display()
    );
```

Update `the_prompt_reads_named_files_first_and_plans_with_the_first_reads` (it asserts `"never edit a file you haven't read"` in lower case): change it to `"Never edit a file you haven't read"`.

- [ ] **Step 4: The blocks around it**

- `src/skills/save.rs` `LEARNING` becomes: `"\n\nWhen the user corrected how you work, or something worked only after failed tries, keep the lesson before your final answer: load the skill \"Write a skill\" and save it with save_skill (in the keep group). The user approves each save."`
- `src/notes.rs` `prompt_block`, the no-notes text becomes: `"\n\nThis project has no rak notes yet (rak/). If the person asks, create them; after you have explained or checked the project, suggest /init to keep what you found."` (keep any variable parts the current text interpolates).
- `src/skills/mod.rs` index header `"\n\nSkills — reusable procedures. BEFORE starting a task that matches one, load it with `use_skill(name)` …"` becomes `"\n\nSkills (load one with use_skill before a task that matches it, and follow it):"`; the per-skill lines stay.

Fix tests that assert on the old wording (grep each old phrase), keeping what they check.

- [ ] **Step 5: Run all tests, fmt, clippy, commit**

```bash
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
git add -A src
git commit -m "The same rules in fewer words: a shorter system prompt

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 4: Measure what is sent (bench/fixed_cost.py)

**Files:**
- Create: `bench/fixed_cost.py`
- Modify: `docs/benchmarks.md` (a short section with the before and after numbers)

**Interfaces:** none.

- [ ] **Step 1: Write the script**

`bench/fixed_cost.py` (standard library only, plus `bench/terminal/ptycheck.py` for the chat):

```python
#!/usr/bin/env python3
"""What rak sends with every model call: the system prompt and each tool's definition.

Runs rak once as a one-off request and once as a chat against a local fake server that records each request,
and prints the sizes. With --model it also runs one one-off request on a real Ollama model and prints the
input tokens of its first call (the real fixed cost, in that model's tokens).

  python3 bench/fixed_cost.py [--rak target/release/rak] [--model kimi-k2.6:cloud]
"""
import argparse, json, os, pathlib, subprocess, sys, tempfile, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "terminal"))
import ptycheck  # noqa: E402

SEEN = []


class Fake(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        SEEN.append(body)
        usage = {"prompt_tokens": 10, "completion_tokens": 1}
        if body.get("stream"):
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            for chunk in ({"choices": [{"index": 0, "delta": {"role": "assistant", "content": "hi"}}]},
                          {"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}], "usage": usage}):
                self.wfile.write(b"data: " + json.dumps(chunk).encode() + b"\n\n")
            self.wfile.write(b"data: [DONE]\n\n")
        else:
            data = json.dumps({"choices": [{"index": 0, "message": {"role": "assistant", "content": "NONE"},
                                            "finish_reason": "stop"}], "usage": usage}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)


def first_request_with_tools():
    for body in SEEN:
        if body.get("tools"):
            return body
    return None


def report(label, body):
    system = body["messages"][0]["content"] if body["messages"][0]["role"] == "system" else ""
    tools = body.get("tools", [])
    sizes = sorted(((t["function"]["name"], len(json.dumps(t))) for t in tools), key=lambda x: -x[1])
    total = len(system) + len(json.dumps(tools))
    print(f"\n{label}: system prompt {len(system)} chars · {len(tools)} tools, {len(json.dumps(tools))} chars · total {total} chars")
    for name, size in sizes:
        print(f"    {name:<16} {size}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rak", default=str(HERE.parent / "target" / "release" / "rak"))
    ap.add_argument("--model", help="also measure the first call's input tokens on this Ollama model")
    a = ap.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", 0), Fake)
    port = server.server_address[1]
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{port}/v1"
    with tempfile.TemporaryDirectory() as tmp:
        home, project = pathlib.Path(tmp, "home"), pathlib.Path(tmp, "project")
        home.mkdir()
        project.mkdir()
        env = {"HOME": str(home), "PATH": os.environ["PATH"], "TERM": "xterm-256color"}
        subprocess.run([a.rak, "-y", "-m", "test-model", "--base-url", base, "reply with: hi"], cwd=project, env=env,
                       capture_output=True, timeout=60)
        one_off = first_request_with_tools()
        SEEN.clear()
        # A first chat asks once about a profile; answering n keeps it from asking again.
        session = ptycheck.Session([a.rak, "-m", "test-model", "--base-url", base], str(project), env=env)
        session.settle(most=6)
        if "Tell rak about yourself" in session.screen():
            session.send("n\r")
            session.settle(most=3)
        session.send("hello\r")
        session.settle(most=8)
        session.close()
        chat = first_request_with_tools()
        for label, body in (("one-off", one_off), ("chat", chat)):
            if body is None:
                print(f"\n{label}: no request with tools was seen")
            else:
                report(label, body)
        if a.model:
            log = pathlib.Path(tmp, "log.jsonl")
            subprocess.run([a.rak, "-y", "--json", "--log", str(log), "--provider", "ollama", "-m", a.model,
                            "reply with: hi"], cwd=project, env=env, capture_output=True, timeout=300)
            calls = [json.loads(line) for line in log.read_text().splitlines() if '"model_call"' in line]
            print(f"\none-off on {a.model}: first call {calls[0]['input_tokens']} input tokens" if calls
                  else f"\none-off on {a.model}: no model call was logged")
    server.shutdown()


if __name__ == "__main__":
    main()
```

- [ ] **Step 2: Run it before and after**

```bash
git worktree add /tmp/claude-501/rak-main main && (cd /tmp/claude-501/rak-main && cargo build --release)
python3 bench/fixed_cost.py --rak /tmp/claude-501/rak-main/target/release/rak --model kimi-k2.6:cloud
cargo build --release && python3 bench/fixed_cost.py --model kimi-k2.6:cloud
```

Expected "before": one-off ≈ 16,300 chars, chat ≈ 22,900 chars, ≈ 3,081 tokens on kimi. "After": one-off first call ≤ 1,600 tokens; chat total chars at most about 10,600 (≈ 2,000 tokens). If a target is missed, report the numbers; don't cut rules to meet it.

Keep `/tmp/claude-501/rak-main` for Task 5 (it is the `rak-base`).

- [ ] **Step 3: docs/benchmarks.md**

Add a section `## Fixed cost per call (2026-12-18)` with: how to run `bench/fixed_cost.py`; a table of before/after (one-off chars, chat chars, kimi first-call tokens); one sentence on what moved (tool groups, shorter descriptions, shorter prompt).

- [ ] **Step 4: Commit**

```bash
git add bench/fixed_cost.py docs/benchmarks.md
git commit -m "bench/fixed_cost.py: what rak sends with every call, one-off and chat

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 5: Benchmarks and live checks (decides whether it ships)

Run by the controller (long, uses the model servers). `rak-base` is main's build from Task 4 (`/tmp/claude-501/rak-main/target/release/rak`); `rak` is this branch's `target/release/rak`.

- [ ] **Step 1: Small tasks, two cloud models**

```bash
python3 bench/against_pi.py --model kimi-k2.6:cloud --window 262144 --attempts 3 --agents rak-base,rak --rak-base /tmp/claude-501/rak-main/target/release/rak
python3 bench/against_pi.py --model deepseek-v4.1-flash:cloud --window 262144 --attempts 3 --agents rak-base,rak --rak-base /tmp/claude-501/rak-main/target/release/rak
```

Pass: rak's checks ≥ rak-base's on each model (2026-12-18 baseline: kimi 121/123, deepseek 123/123); no tests changed.

- [ ] **Step 2: Small tasks, a small local model and a medium cloud one**

```bash
python3 bench/against_pi.py --model qwen2.5:latest --window 32768 --attempts 2 --agents rak-base,rak --rak-base /tmp/claude-501/rak-main/target/release/rak
python3 bench/against_pi.py --model gpt-oss:20b-cloud --window 131072 --attempts 2 --agents rak-base,rak --rak-base /tmp/claude-501/rak-main/target/release/rak
```

Pass: no drop against rak-base. Also count, from the `.jsonl` logs, how often `load_tools` was called and whether any run failed for want of a grouped tool (a call to a tool with "There is no tool named").

- [ ] **Step 3: The long task**

```bash
python3 bench/against_pi.py --tasks-dir bench/long --only holds --model kimi-k2.6:cloud --window 262144 --attempts 3 --agents rak-base,rak --timeout 1800 --rak-base /tmp/claude-501/rak-main/target/release/rak
```

Pass: rak ≥ 104/108 and no changed tests.

- [ ] **Step 4: The large project, where helpers matter**

```bash
python3 bench/real_bug/run.py --task-dir bench/large_feature --rev 43eb324 --hidden-into src/tools/mod.rs --hidden-mod hidden_large_feature --tests-in src --model kimi-k2.6:cloud --attempts 3 --agents rak-base,rak --rak-base /tmp/claude-501/rak-main/target/release/rak --timeout 2400
```

Pass: score not lower than rak-base; note whether `delegate` (with `load_tools helpers` first, or called by name) was used as often as before.

- [ ] **Step 5: Live checks in a chat (kimi)**

In a real chat with this branch's build:
1. "check every link in docs/ in the background" → a background helper starts (the footer shows it working).
2. "brainstorm with deepseek about whether to cache X" → brainstorm runs.
3. `/brainstorm on kimi k2.6`, then `/tools` → the brainstorm group shows "loaded".
4. "remember that I indent with tabs" → asks to keep the note.
5. `/resume` a chat that used `fetch_url` → `/tools` shows `web` loaded.

- [ ] **Step 6: Record and decide**

Append the results to the spec's end under `## Outcome` (tables per model: checks, median input, uncached, calls) and update the memory note `lean-freehand-experiment-2026-12` with a line on the trim's result. Ship only if every pass line above holds; otherwise report which one failed and why before changing anything.
