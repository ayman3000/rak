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
        "Keep things for later: skills, tools of your own, routines, workflows; switch a skill off; look in earlier chats",
        &["save_skill", "set_skill", "save_tool", "save_routine", "workflow", "past_chats"],
    ),
];
// `remember` is always sent: in a chat, "remember that I use tabs" otherwise
// became a skill draft or a reply with no note (kimi, 2 of 3 tries; main 0 of 3).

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
        assert_eq!(groups[0].tools, &present[1..], "remember is always sent");
    }

    #[test]
    fn group_of_names_a_tools_group() {
        assert_eq!(group_of("apply_patch"), Some("patch"));
        assert_eq!(group_of("brainstorm"), Some("brainstorm"));
        assert_eq!(group_of("edit_file"), None);
    }
}
