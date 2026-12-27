//! The `rak` command's terminal side. The library knows nothing of it.
//!
//!   args         the command line and its help
//!   session      one run: set up from the options, a request run and reported
//!   chat         the chat loop and its slash commands
//!   approval     asking before a tool changes something
//!   output       the answer as it arrives, a line per step
//!   log          --log: every step as JSON lines
//!   mcp_command  rak mcp add|list|remove|login|logout
//!   mcp_login    the browser sign-in for MCP servers that ask for one
//!   keys_command rak keys: the key file and what is set
//!   login        rak login chatgpt / rak logout chatgpt: Sign in with ChatGPT
//!   skills_command rak skills list|add|remove, and /skills add
//!   talk_command rak talk log|who|say|clear: the room of agents started with --talk
//!   settings     what is kept between runs
//!   setup        first-run setup and rak setup: provider, key, model
//!   trust        a project folder's own .rak/ and .env, used once trusted
//!   signals      Ctrl-C
//!   clipboard    Ctrl+V: an image on the clipboard saved for the request
//!   editor, menu, markdown, welcome, style, term, commands
//!                the interface's parts, each pure where it can be

pub mod add_key;
pub mod approval;
pub mod args;
pub mod brainstorm_tool;
pub mod chain;
pub mod chat;
pub mod clipboard;
pub mod commands;
pub mod editor;
pub mod engines_command;
pub mod esc;
pub mod goal_command;
pub mod keys_command;
pub mod log;
pub mod login;
pub mod markdown;
pub mod mcp_add;
pub mod mcp_command;
pub mod mcp_login;
pub mod me;
pub mod menu;
pub mod mic;
pub mod output;
pub mod picker;
pub mod remote;
pub mod session;
pub mod settings;
pub mod settings_command;
pub mod setup;
pub mod signals;
pub mod skills_command;
pub mod style;
pub mod talk_command;
pub mod telegram_command;
pub mod term;
pub mod thinking;
pub mod trust;
pub mod update;
pub mod welcome;
pub mod workflow_command;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
