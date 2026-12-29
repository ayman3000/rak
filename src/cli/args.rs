//! The command line: the options and the help text.

pub use super::VERSION;
use std::path::PathBuf;

pub const HELP: &str = "\
rak — Rust Agent Kit: a small coding agent for the terminal

USAGE
  rak [options] \"what to do\"      one request, then exit
  rak [options]                   chat (type / for the commands, /exit to leave)
  echo \"what to do\" | rak         the request from a pipe
  rak setup                       pick a provider, give its key, pick a model (asked
                                  on the first chat too)

OPTIONS (the ones you will use first; the rest are under MORE)
  -m, --model NAME        model to use                      [env RAK_MODEL]
      --provider NAME     who runs the model; each gets its own address and key
                          tested: ollama, ollama-cloud, anthropic, openai, chatgpt,
                          openrouter, gemini, llamacpp
                          not tested yet: huggingface, groq, deepseek, mistral, zai,
                          zai-coding, lmstudio, vllm
                          (chatgpt: your ChatGPT plan, after `rak login chatgpt`)
                                                              [env RAK_PROVIDER]
                          default: ollama, or anthropic for a claude-* model
                          when ANTHROPIC_API_KEY is set
      --base-url URL      another address: a server rak doesn't know by name,
                          or a provider somewhere else            [env RAK_BASE_URL]
      --context N         the model's context window in tokens
                          default: what a local server says it runs, else 128000
  -y, --yes               run every tool without asking (commands can then write
                          only in the project; see --no-fence)
      --read-only         no edits and no commands: read and report
  -c, --continue          continue this folder's last chat (chats are saved
                          after every request; /resume lists them)
  -h, --help              this text
  -V, --version           the version

MORE COMMANDS
  rak settings                    change any setting from a list, no file to open
                                  (/settings in a chat; rak settings list prints them)
  rak keys                        create ~/.config/rak/.env and see which keys are set
  rak keys set NAME               give one key (pasted, not shown): a provider, tavily,
                                  or telegram (a bot's token, for --remote)
  rak telegram setup              pair your phone with your Telegram bot (once)
  rak telegram                    a chat your phone follows (the same as rak --remote)
  rak keys --update               bring an older key file up to date, keeping its values
  rak login chatgpt               sign in with ChatGPT, to use your ChatGPT plan (the
                                  chatgpt provider); rak logout chatgpt signs out
  rak mcp add|list|remove         tools from MCP servers (see `rak mcp --help`)
  rak mcp login NAME              sign in to an MCP server that asks for it (your browser
                                  opens); rak mcp logout NAME forgets it
  rak talk log|who|say|clear      the room of agents started with --talk (see `rak talk --help`)
  rak workflow FILE               run a workflow file as Naseem writes it: numbered steps,
                                  each on its model (see `rak workflow --help`)
  rak engines [install|remove]    engines kept once for every project: remotion for
                                  videos, typst for PDFs (see `rak engines --help`)
  rak skills [add|list|remove]    know-how the agent loads when a task needs it: add one
                                  by name, file or address (see `rak skills --help`)
  rak update                      install the newest release in place of this one;
                                  rak update --check only looks (see `rak update --help`)

MORE OPTIONS, BY KIND

MODEL
      --api-key-env NAME  the variable holding the key to send
                          default: the provider's own key (`rak keys` lists
                          them); RAK_API_KEY for a server named by --base-url
      --effort LEVEL      reasoning effort: low, medium, high, xhigh, max, or
                          default (none sent). A chat starts at medium, a
                          one-off run sends none                [env RAK_EFFORT]
      --max-tokens N      longest reply to ask for
      --no-stream         wait for each whole reply instead of showing it as it arrives

  In a chat, the model can be left out: rak uses the one picked last with
  /model, or lists the server's models to pick from. A chat starts with the
  provider, model and effort picked last in its folder (.rak/model).

KEYS (run `rak keys` to create the key file from a template)
  Read from the environment, then ./.env in the project, then
  ~/.config/rak/.env. Values from the files are not passed on to commands.
  Each provider has its own key (ANTHROPIC_API_KEY, OPENROUTER_API_KEY,
  OLLAMA_API_KEY, …); `rak keys` lists them all. RAK_PROVIDER, RAK_MODEL,
  RAK_EFFORT, RAK_BASE_URL, RAK_ALLOW_HOURS (hours a continued chat keeps
  what you allowed; default 24) and RAK_UPDATE_CHECK (0: a chat does not
  look for a newer release) may be set there too.
  TAVILY_API_KEY                                   web_search (https://tavily.com)

BEHAVIOUR
      --check-only        read-only, plus run_shell for tests and builds; on macOS the
                          sandbox refuses any write to the project (elsewhere: read-only)
      --add-dir PATH      let file tools and fenced commands reach this folder too
                          (repeatable); in a chat, /add-dir PATH does the same
      --any-path          let file tools reach outside the project folder; no fence either
      --no-fence          commands that run without asking (-y, /yes, always) may write
                          anywhere. Otherwise they write only in the project, added
                          folders, temporary folders and download caches (macOS,
                          and Linux 5.19 or newer)
                                                        [env RAK_FENCE=0]
      --no-mcp            don't connect the MCP servers for this run
      --no-skills         no skills for this run, built-in ones included
      --trust             use this folder's own .rak/ and .env settings this run, as if
                          trusted (rak asks once in a terminal; see rak --help trust)
      --tools LIST        only these tools, comma-separated (read_file,search_files);
                          none: no tools at all, just the model
      --no-memory         no notes from earlier sessions, and no `remember`
      --no-notes          don't update rak/journal.md and rak/roadmap.md after a request
      --no-suggest        don't guess the next request in a chat's prompt (Tab takes the guess)
  -C, --cwd DIR           the project folder (default: where rak was started)
      --max-calls N       model calls allowed per request (default: 30 in a chat,
                          more while its plan's steps are being finished; no
                          limit for one request; 0: no limit)
      --helper-budget N   input tokens one delegate helper may spend (default 200000; 0: no cap)
      --time-limit SECS   the time this run has, counted from start: the model is told,
                          and warned at 70% and 90% (for benchmarks and CI with a timeout)
      --double-check      before a one-off run answers, send the model back once to check each
                          requirement, rule and symptom of the request and its docs (costs
                          more calls; off by default)
      --terminal-check    offer run_terminal, which checks interactive programs in a real
                          terminal (off by default; costs more calls)
      --vision-provider P the provider of the model that looks at images for a model that
                          can't (default RAK_VISION_PROVIDER, else the main provider)
      --vision-model M    that model (default RAK_VISION_MODEL); a model that sees needs none
      --helper-provider P the provider of the model delegate's helpers use
                          (default RAK_HELPER_PROVIDER, else the chat's provider)
      --helper-model M    that model (default RAK_HELPER_MODEL; none: the chat's model)

TALK (several rak sessions in one folder, messaging each other)
      --talk              join this folder's room: the agent gets send_message and
                          wait_message, and sees who else is there
      --name NAME         this agent's name in the room (default agent-1, agent-2, …)
      --role TEXT         one line the other agents see next to the name;
                          builder or reviewer also gives the agent that job
                          (a reviewer's chat starts with its request ready)
      --talk-limit N      messages this agent may send (default 40; 0: no limit)
  --name, --role and --talk-limit turn talk mode on. Start one session per
  agent, each in its own terminal; `rak talk log` shows the conversation.

REMOTE (your phone follows a chat, through your Telegram bot)
      --remote            start a chat your phone follows: requests from the phone,
                          approvals with buttons there or here (the first counts);
                          /remote in a chat does the same. Never with -y.

OUTPUT
      --json              print one JSON object with the answer and the numbers
      --log FILE          append every step to FILE as JSON lines
      --record FILE       write the model's replies to FILE (for --replay)
      --replay FILE       play recorded replies instead of asking a model
  -q, --quiet             no progress lines, only the answer

EXIT CODES
  0 done   1 failed   2 bad usage   3 a tool was not approved   4 turn limit   5 stuck repeating a call
  130 stopped with Ctrl-C
";

#[derive(Clone)]
pub struct Options {
    pub task: Option<String>,
    /// `rak workflow FILE`: the workflow to run instead of one request.
    pub workflow: Option<std::sync::Arc<super::workflow_command::Plan>>,
    pub model: Option<String>,
    /// "openai" or "anthropic"; None: decided from the model and address.
    pub provider: Option<String>,
    /// None: the provider's default address.
    pub base_url: Option<String>,
    /// OLLAMA_HOST, as set: where the `ollama` provider goes when no address is given.
    pub ollama_host: Option<String>,
    /// --provider / --base-url were on the command line, not defaults from
    /// RAK_PROVIDER / RAK_BASE_URL: a flag never mixes with the other's
    /// default, so one provider's key never reaches another's server.
    pub provider_flag: bool,
    pub base_url_flag: bool,
    /// -m was on the command line: it wins over the last pick and RAK_MODEL.
    pub model_flag: bool,
    pub api_key_env: Option<String>,
    pub effort: Option<String>,
    /// The effort was set to "default" on purpose: send none, even in a chat.
    pub effort_none: bool,
    /// The effort is the chat's own default (medium), not one the person set:
    /// a model whose server refuses the field gets none instead.
    pub effort_auto: bool,
    pub max_tokens: Option<u64>,
    pub context: Option<usize>,
    pub no_stream: bool,
    pub yes: bool,
    pub read_only: bool,
    /// --check-only: read-only, and run_shell runs where the OS refuses
    /// writes to the project. Always set together with `read_only`.
    pub check_only: bool,
    pub any_path: bool,
    /// Commands that run without asking may write anywhere.
    pub no_fence: bool,
    /// Folders the file tools may reach besides the project (--add-dir).
    pub add_dirs: Vec<String>,
    pub no_mcp: bool,
    pub no_skills: bool,
    /// Only these tools (--tools a,b); Some(empty) is --tools none.
    pub tools: Option<Vec<String>>,
    /// Use the project folder's own .rak/ and .env this run, as if trusted.
    pub trust: bool,
    pub no_memory: bool,
    pub no_notes: bool,
    /// No guess of the next request in the prompt.
    pub no_suggest: bool,
    pub continue_last: bool,
    pub cwd: Option<PathBuf>,
    /// Model calls allowed per request; None: 30 in a chat, no limit for a
    /// one-off run (an unattended task must not stop half-way).
    pub max_turns: Option<usize>,
    /// Input tokens one delegate helper may spend; 0 is no cap.
    pub helper_budget: u64,
    /// Seconds this run has (--time-limit); None: no limit.
    pub time_limit: Option<u64>,
    /// --review: a one-off run is reviewed once before its answer.
    pub review: bool,
    /// Offer run_terminal (checking interactive programs in a real terminal). Opt-in.
    pub terminal_check: bool,
    /// Offer delegate's background helpers in a chat (RAK_BACKGROUND_HELPERS; on by default).
    pub background_helpers: bool,
    /// The model that looks at images when the main one can't, and its
    /// provider (--vision-model / RAK_VISION_MODEL, --vision-provider /
    /// RAK_VISION_PROVIDER).
    pub vision_model: Option<String>,
    pub vision_provider: Option<String>,
    /// The model delegate's helpers run on, and its provider
    /// (--helper-model / RAK_HELPER_MODEL, --helper-provider /
    /// RAK_HELPER_PROVIDER). None: helpers use the chat's model.
    pub helper_model: Option<String>,
    pub helper_provider: Option<String>,
    pub json: bool,
    pub log: Option<PathBuf>,
    pub record: Option<PathBuf>,
    pub replay: Option<PathBuf>,
    pub quiet: bool,
    /// Talk mode: this session joins the folder's room (--talk, or any of the
    /// options below).
    pub talk: bool,
    /// The phone follows this chat from the start (--remote, rak telegram).
    pub remote: bool,
    pub talk_name: Option<String>,
    pub talk_role: Option<String>,
    /// Messages this agent may send; 0 is no limit.
    pub talk_limit: usize,
}

/// Pure — unit-tested. `--tools` as names: "none" (or nothing) is no tools.
pub fn tool_list(text: &str) -> Vec<String> {
    let names: Vec<String> = text.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect();
    if names.len() == 1 && names[0].eq_ignore_ascii_case("none") {
        Vec::new()
    } else {
        names
    }
}

/// The reasoning efforts rak passes on (`reasoning_effort`, or Anthropic's
/// `output_config.effort`). xhigh and max are not taken by every model.
pub const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// Pure — unit-tested. A level as typed ("High", " low ") in its sent form;
/// None when it is not one.
pub fn effort_level(typed: &str) -> Option<String> {
    let level = typed.trim().to_lowercase();
    EFFORTS.contains(&level.as_str()).then_some(level)
}

/// Pure — unit-tested. "default" (or "none"): send no effort, the model decides.
pub fn is_default_effort(typed: &str) -> bool {
    matches!(typed.trim().to_lowercase().as_str(), "default" | "none" | "off")
}

/// The effort a chat starts with when none is set. One-off runs send none
/// unless asked, so a scripted or benchmark run gets the model's own default.
pub const CHAT_EFFORT: &str = "medium";

pub fn usage_error(message: &str) -> ! {
    eprintln!("rak: {message}\nTry `rak --help`.");
    std::process::exit(2);
}

pub fn parse_args(args: Vec<String>) -> Options {
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let mut o = Options {
        task: None,
        workflow: None,
        model: env("RAK_MODEL"),
        provider: env("RAK_PROVIDER"),
        base_url: env("RAK_BASE_URL"),
        ollama_host: env("OLLAMA_HOST"),
        provider_flag: false,
        base_url_flag: false,
        model_flag: false,
        api_key_env: None,
        effort: None,
        effort_none: false,
        effort_auto: false,
        max_tokens: None,
        context: None,
        no_stream: false,
        yes: false,
        read_only: false,
        check_only: false,
        any_path: false,
        no_fence: false,
        add_dirs: Vec::new(),
        no_mcp: false,
        no_skills: false,
        tools: None,
        trust: false,
        no_memory: false,
        no_notes: false,
        no_suggest: false,
        terminal_check: false,
        background_helpers: true,
        continue_last: false,
        cwd: None,
        max_turns: None,
        helper_budget: 200_000,
        time_limit: None,
        review: false,
        vision_model: None,
        vision_provider: None,
        helper_model: None,
        helper_provider: None,
        json: false,
        log: None,
        record: None,
        replay: None,
        quiet: false,
        talk: false,
        remote: false,
        talk_name: None,
        talk_role: None,
        talk_limit: rak::talk::DEFAULT_LIMIT,
    };
    let mut words: Vec<String> = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().unwrap_or_else(|| usage_error(&format!("{name} needs a value")));
        fn number<T: std::str::FromStr>(name: &str, text: String) -> T {
            text.parse().unwrap_or_else(|_| usage_error(&format!("{name} needs a number, not `{text}`")))
        }
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("rak {VERSION}");
                std::process::exit(0);
            }
            "-m" | "--model" => {
                o.model = Some(value("--model"));
                o.model_flag = true;
            }
            "--base-url" => {
                o.base_url = Some(value("--base-url"));
                o.base_url_flag = true;
            }
            "--provider" => {
                o.provider = Some(value("--provider"));
                o.provider_flag = true;
            }
            "--api-key-env" => o.api_key_env = Some(value("--api-key-env")),
            "--effort" => match value("--effort") {
                typed if is_default_effort(&typed) => o.effort_none = true,
                typed => match effort_level(&typed) {
                    Some(level) => o.effort = Some(level),
                    None => usage_error("--effort is low, medium, high, xhigh, max or default"),
                },
            },
            "--max-tokens" => o.max_tokens = Some(number("--max-tokens", value("--max-tokens"))),
            "--context" => o.context = Some(number("--context", value("--context"))),
            "--no-stream" => o.no_stream = true,
            "-y" | "--yes" => o.yes = true,
            "--read-only" => o.read_only = true,
            "--check-only" => (o.read_only, o.check_only) = (true, true),
            "--any-path" => o.any_path = true,
            "--no-fence" => o.no_fence = true,
            "--add-dir" => o.add_dirs.push(value("--add-dir")),
            "--no-mcp" => o.no_mcp = true,
            "--no-skills" => o.no_skills = true,
            "--trust" => o.trust = true,
            "--tools" => o.tools = Some(tool_list(&value("--tools"))),
            "--no-memory" => o.no_memory = true,
            "--no-notes" => o.no_notes = true,
            "--no-suggest" => o.no_suggest = true,
            "-c" | "--continue" => o.continue_last = true,
            "-C" | "--cwd" => o.cwd = Some(PathBuf::from(value("--cwd"))),
            // --max-turns is the name it had before alpha.92, and still works.
            "--max-calls" | "--max-turns" => o.max_turns = Some(number::<usize>(&arg, value(&arg))),
            "--helper-budget" => o.helper_budget = number::<u64>("--helper-budget", value("--helper-budget")),
            "--time-limit" => o.time_limit = Some(number::<u64>("--time-limit", value("--time-limit"))).filter(|s| *s > 0),
            // --review is the name it had before alpha.92, and still works.
            "--double-check" | "--review" => o.review = true,
            "--vision-model" => o.vision_model = Some(value("--vision-model")),
            "--vision-provider" => o.vision_provider = Some(value("--vision-provider")),
            "--helper-model" => o.helper_model = Some(value("--helper-model")),
            "--helper-provider" => o.helper_provider = Some(value("--helper-provider")),
            // The default from alpha.20; kept so older scripts still run.
            "--no-double-check" | "--no-review" => o.review = false,
            "--terminal-check" => o.terminal_check = true,
            "--json" => o.json = true,
            "--log" => o.log = Some(PathBuf::from(value("--log"))),
            "--record" => o.record = Some(PathBuf::from(value("--record"))),
            "--replay" => o.replay = Some(PathBuf::from(value("--replay"))),
            "-q" | "--quiet" => o.quiet = true,
            "--talk" => o.talk = true,
            "--remote" => o.remote = true,
            "--name" => {
                let name = value("--name");
                if let Err(why) = rak::talk::valid_name(&name) {
                    usage_error(&format!("--name: {why}"));
                }
                (o.talk, o.talk_name) = (true, Some(name));
            }
            "--role" => (o.talk, o.talk_role) = (true, Some(value("--role"))),
            "--talk-limit" => (o.talk, o.talk_limit) = (true, number::<usize>("--talk-limit", value("--talk-limit"))),
            "--" => words.extend(args.by_ref()),
            flag if flag.starts_with('-') && flag.len() > 1 => usage_error(&format!("unknown option {flag}")),
            _ => words.push(arg),
        }
    }
    if !words.is_empty() {
        o.task = Some(words.join(" "));
    }
    // Running without asking stays a decision made at the keyboard.
    if o.remote && o.yes {
        usage_error("--remote and -y don't go together: a chat your phone follows always asks before edits and commands");
    }
    if o.remote && o.task.is_some() {
        usage_error("--remote is for a chat: start rak --remote with no request, then type or send one");
    }
    if let Some(provider) = o.provider.as_deref().filter(|p| rak::providers::find(p).is_none()) {
        usage_error(&format!("unknown provider `{provider}`. Known: {}", rak::providers::names()));
    }
    o
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_effort_is_one_of_the_levels_however_it_is_typed() {
        assert_eq!(super::effort_level(" High ").as_deref(), Some("high"));
        assert_eq!(super::effort_level("max").as_deref(), Some("max"));
        assert_eq!(super::effort_level("extreme"), None);
        assert_eq!(super::effort_level(""), None);
        assert!(super::is_default_effort("Default") && super::is_default_effort("none") && !super::is_default_effort("low"));
    }

    #[test]
    fn talk_mode_is_off_unless_asked_and_any_talk_option_turns_it_on() {
        let plain = super::parse_args(["fix it"].map(String::from).to_vec());
        assert!(!plain.talk && plain.talk_name.is_none() && plain.talk_limit == rak::talk::DEFAULT_LIMIT);
        assert!(super::parse_args(["--talk"].map(String::from).to_vec()).talk);
        assert!(super::parse_args(["--remote"].map(String::from).to_vec()).remote);
        let named = super::parse_args(["--name", "B", "--role", "tests the code", "--talk-limit", "0"].map(String::from).to_vec());
        assert!(named.talk);
        assert_eq!((named.talk_name.as_deref(), named.talk_role.as_deref(), named.talk_limit), (Some("B"), Some("tests the code"), 0));
    }

    #[test]
    fn the_help_names_every_provider() {
        let normalized = super::HELP.replace(['\n', ' '], ",");
        for provider in rak::providers::all() {
            assert!(normalized.split(',').any(|word| word == provider.name), "--help does not name {}", provider.name);
        }
    }

    #[test]
    fn a_task_after_double_dash_may_start_with_a_dash() {
        let args = ["-y", "--json", "--", "- Fix the bug\n- Add a test"].map(String::from).to_vec();
        let o = super::parse_args(args);
        assert_eq!(o.task.as_deref(), Some("- Fix the bug\n- Add a test"));
        assert!(o.json);
        assert!(!o.review, "the review is opt-in");
        let o = super::parse_args(["--review", "fix it"].map(String::from).to_vec());
        assert!(o.review);
        let old = super::parse_args(["--double-check", "--max-calls", "7", "fix it"].map(String::from).to_vec());
        assert!(old.review && old.max_turns == Some(7));
        let old = super::parse_args(["--max-turns", "9", "fix it"].map(String::from).to_vec());
        assert_eq!(old.max_turns, Some(9), "the name before alpha.92 still works");
        let o = super::parse_args(["--no-review", "fix it"].map(String::from).to_vec());
        assert!(!o.review);
        let o = super::parse_args(["--vision-provider", "ollama", "--vision-model", "qwen-vl", "look"].map(String::from).to_vec());
        assert_eq!((o.vision_provider.as_deref(), o.vision_model.as_deref()), (Some("ollama"), Some("qwen-vl")));
    }

    #[test]
    fn helper_model_flags_are_read() {
        let o = super::parse_args(["--helper-provider", "ollama-cloud", "--helper-model", "glm-4.6", "look"].map(String::from).to_vec());
        assert_eq!((o.helper_provider.as_deref(), o.helper_model.as_deref()), (Some("ollama-cloud"), Some("glm-4.6")));
    }

    #[test]
    fn terminal_check_is_an_opt_in_flag() {
        let o = super::parse_args(["--terminal-check", "fix it"].map(String::from).to_vec());
        assert!(o.terminal_check);
        assert!(!super::parse_args(["fix it"].map(String::from).to_vec()).terminal_check);
    }

    #[test]
    fn check_only_is_read_only_with_commands() {
        let o = super::parse_args(["--check-only", "--name", "Checker"].map(String::from).to_vec());
        assert!(o.read_only && o.check_only && o.talk);
        let plain = super::parse_args(["--read-only"].map(String::from).to_vec());
        assert!(plain.read_only && !plain.check_only);
    }
}
