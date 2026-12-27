//! Rust Agent Kit: the agent loop, an OpenAI-compatible model client and the
//! core coding tools. The `rak` binary (main.rs and src/cli) is the terminal
//! front end: the chat, its line editor and "/" menu, and Markdown display.
//!
//! The prompts, tool descriptions and tool behaviour follow sak / SwiftAgentKit
//! closely: sak's low token use comes from those, not from its language.

pub mod agent;
pub mod anthropic;
pub mod artifacts;
pub mod brainstorm;
pub mod chatgpt;
pub mod compact;
pub mod delegate;
pub mod engines;
pub mod fallback;
pub mod goal;
pub mod helper_jobs;
pub mod http;
pub mod interrupt;
pub mod mcp;
pub mod memory;
pub mod notes;
pub mod private_file;
pub mod profile;
pub mod provider;
pub mod providers;
pub mod read_slice;
pub mod remote;
pub mod replay;
pub mod routines;
pub mod sessions;
pub mod skills;
pub mod stall;
pub mod stt;
pub mod suggest;
pub mod talk;
pub mod text;
pub mod tool_groups;
pub mod tools;
pub mod undo;
pub mod vision;
pub mod workflow;
