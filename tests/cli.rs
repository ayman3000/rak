//! Tests of the `rak` command as a whole program: what only shows when the
//! process itself starts and ends.

#[cfg(unix)]
mod unix {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rak-cli-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn alive(pid: &str) -> bool {
        Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    /// A stand-in MCP server that writes its pid to `pid_file`, answers the
    /// handshake and lists one tool, then waits for more. Like some real ones,
    /// it keeps running after its input closes.
    fn fake_server(pid_file: &Path) -> String {
        format!(
            r#"echo $$ > '{}'
n=0
while IFS= read -r line; do
  case "$line" in *'"id"'*) n=$((n+1)) ;; *) continue ;; esac
  case "$line" in
    *'"initialize"'*) echo '{{"jsonrpc":"2.0","id":'$n',"result":{{"protocolVersion":"2025-06-18","capabilities":{{"tools":{{}}}},"serverInfo":{{"name":"fake","version":"1"}}}}}}' ;;
    *'"tools/list"'*) echo '{{"jsonrpc":"2.0","id":'$n',"result":{{"tools":[{{"name":"look","description":"Looks.","inputSchema":{{"type":"object","properties":{{}}}}}}]}}}}' ;;
  esac
done
sleep 30"#,
            pid_file.display()
        )
    }

    /// A project with one MCP server configured, and a home of its own so the
    /// user's real config is never read. Returns (dir, project, home, pid file).
    fn project_with_server(label: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let dir = temp_dir(label);
        let (project, home, pid_file) = (dir.join("project"), dir.join("home"), dir.join("server.pid"));
        std::fs::create_dir_all(project.join(".rak")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let config = serde_json::json!({ "mcpServers": { "fake": { "command": "sh", "args": ["-c", fake_server(&pid_file)] } } });
        std::fs::write(project.join(".rak/mcp.json"), config.to_string()).unwrap();
        // The person has trusted this folder (its servers are programs).
        let trusted = std::fs::canonicalize(&project).unwrap();
        std::fs::create_dir_all(home.join(".config/rak")).unwrap();
        std::fs::write(home.join(".config/rak/trusted"), format!("{}\n", trusted.display())).unwrap();
        (dir, project, home, pid_file)
    }

    fn rak(home: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rak"));
        command.env("HOME", home).env("XDG_CONFIG_HOME", home.join(".config")).stdin(Stdio::piped());
        command
    }

    /// The server rak started has stopped (or stops within a few seconds).
    fn assert_server_stopped(pid_file: &Path) {
        let pid = std::fs::read_to_string(pid_file).expect("the server was started").trim().to_string();
        let deadline = Instant::now() + Duration::from_secs(3);
        while alive(&pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let still_alive = alive(&pid);
        if still_alive {
            let _ = Command::new("kill").args(["-9", &pid]).status();
        }
        assert!(!still_alive, "the MCP server (pid {pid}) outlived rak");
    }

    #[test]
    fn a_usage_error_after_the_mcp_servers_start_stops_them() {
        let (dir, project, home, pid_file) = project_with_server("mcp-exit");
        // No request and nothing piped in: "nothing to do", after the servers started.
        let output = rak(&home)
            .args(["-m", "test-model", "--base-url", "http://127.0.0.1:9/v1", "--no-skills", "-C"])
            .arg(&project)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(String::from_utf8_lossy(&output.stderr).contains("nothing to do"));
        assert_server_stopped(&pid_file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quitting_with_a_second_ctrl_c_stops_the_mcp_servers() {
        let (dir, project, home, pid_file) = project_with_server("mcp-ctrl-c");
        // A model server that takes the chat request and never answers, so rak
        // waits mid-request. Anything else (Ollama's /api/show) gets a 404.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (chat_sender, chat_arrived) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Write};
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut first = String::new();
                let _ = BufReader::new(&stream).read_line(&mut first);
                if first.contains("/chat/completions") {
                    let _ = chat_sender.send(stream); // held open, never answered
                } else {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            }
        });
        let mut child = rak(&home)
            .args(["-m", "test-model", "--base-url", &url, "--context", "100000", "--no-skills", "-q", "-C"])
            .arg(&project)
            .arg("say hi")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let _held = chat_arrived.recv_timeout(Duration::from_secs(10)).expect("rak sent its request");
        assert!(pid_file.exists(), "the server started before the request");

        let pid = child.id().to_string();
        let interrupt = || Command::new("kill").args(["-INT", &pid]).status().unwrap();
        interrupt(); // asks the request to stop; the silent model keeps it waiting
        std::thread::sleep(Duration::from_millis(300));
        interrupt(); // quits rak
        let deadline = Instant::now() + Duration::from_secs(5);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "rak did not quit");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(status.code(), Some(130));
        assert_server_stopped(&pid_file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_untrusted_folder_s_servers_are_never_started() {
        let (dir, project, home, pid_file) = project_with_server("untrusted");
        std::fs::remove_file(home.join(".config/rak/trusted")).unwrap();
        let output = rak(&home).args(["mcp", "list"]).current_dir(&project).output().unwrap();
        let shown = String::from_utf8_lossy(&output.stdout);
        assert!(shown.contains("not started: this folder is not trusted"), "{shown}");
        // A run with no terminal to ask in leaves them out too ("nothing to
        // do" ends it right after the servers would have started).
        let _ = rak(&home)
            .args(["-m", "test-model", "--base-url", "http://127.0.0.1:9/v1", "--no-skills", "-C"])
            .arg(&project)
            .output()
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!pid_file.exists(), "the project's MCP server was started");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rak_mcp_list_stops_the_servers_it_tried() {
        let (dir, project, home, pid_file) = project_with_server("mcp-list");
        let output = rak(&home).args(["mcp", "list"]).current_dir(&project).output().unwrap();
        assert!(String::from_utf8_lossy(&output.stdout).contains("✓ 1 tool"), "{}", String::from_utf8_lossy(&output.stdout));
        assert_server_stopped(&pid_file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What rak sent in its first chat request: the system prompt (with the
    /// project and home folders written as <PROJECT> and <HOME>) and the tool
    /// definitions. A one-off run in an empty project with a home of its own,
    /// no keys and an empty PATH, so nothing of this machine shows.
    fn first_request(label: &str, context: &str) -> (String, Vec<serde_json::Value>) {
        let dir = temp_dir(label);
        let (project, home, bin) = (dir.join("project"), dir.join("home"), dir.join("bin"));
        for folder in [&project, &home, &bin] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (sender, arrived) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Read, Write};
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let body = String::from_utf8_lossy(&body).to_string();
                if !first.contains("/chat/completions") {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let streamed = body.contains("\"stream\":true");
                let _ = sender.send(body);
                let (kind, answer) = if streamed {
                    (
                        "text/event-stream",
                        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
                            .to_string(),
                    )
                } else {
                    ("application/json", r#"{"choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#.to_string())
                };
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                        answer.len()
                    )
                    .as_bytes(),
                );
            }
        });
        let output = Command::new(env!("CARGO_BIN_EXE_rak"))
            .env_clear()
            .env("HOME", &home)
            .env("PATH", &bin)
            .args(["-m", "test-model", "--base-url", &url, "--context", context, "-q", "-C"])
            .arg(&project)
            .arg("hi")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let body = arrived
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("no request: {}", String::from_utf8_lossy(&output.stderr)));
        let request: serde_json::Value = serde_json::from_str(&body).unwrap();
        let mut prompt = request["messages"][0]["content"].as_str().unwrap().to_string();
        for (path, name) in [(&project, "<PROJECT>"), (&home, "<HOME>")] {
            let real = std::fs::canonicalize(path).unwrap();
            prompt = prompt.replace(&real.display().to_string(), name).replace(&path.display().to_string(), name);
        }
        let tools = request["tools"].as_array().cloned().unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        (prompt, tools)
    }

    /// FNV-1a, 64 bits: the same on every machine and Rust version.
    fn fnv(text: &str) -> u64 {
        text.bytes().fold(0xcbf29ce484222325, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x100000001b3))
    }

    fn names(tools: &[serde_json::Value]) -> Vec<String> {
        tools.iter().map(|t| t["function"]["name"].as_str().unwrap_or("").to_string()).collect()
    }

    /// Recorded from `main` (before small-window mode) with this same test.
    /// Main at 6418edf, the branch's base: 19 tools, 14,015 characters of
    /// definitions; a prompt of 4,244 characters.
    const MAIN_TOOLS: &[&str] = &[
        "list_dir",
        "search_files",
        "code_map",
        "read_file",
        "fetch_url",
        "write_file",
        "edit_file",
        "apply_patch",
        "run_shell",
        "use_skill",
        "set_skill",
        "save_skill",
        "use_engine",
        "save_routine",
        "remember",
        "view_image",
        "delegate",
        "todo",
        "save_tool",
    ];
    const MAIN_TOOLS_LEN: usize = 14_015;
    const MAIN_PROMPT_LEN: usize = 4_244;
    const MAIN_PROMPT_HASH: u64 = 0x9cf9_5623_3fdb_9ea1;
    /// FNV-1a of the definitions serialized as one JSON array.
    const MAIN_TOOLS_HASH: u64 = 0x52bf_0bd3_8f53_7c59;

    #[test]
    fn a_normal_window_sends_the_same_tools_and_prompt_as_before_small_window_mode() {
        for (label, context) in [("normal-256k", "262144"), ("normal-16385", "16385")] {
            let (prompt, tools) = first_request(label, context);
            let length: usize = tools.iter().map(|t| t.to_string().len()).sum();
            eprintln!("{context}: tools {:?} length {length}; prompt length {} hash {:#x}", names(&tools), prompt.len(), fnv(&prompt));
            assert_eq!(names(&tools), MAIN_TOOLS, "{context}");
            assert_eq!(length, MAIN_TOOLS_LEN, "{context}");
            assert_eq!(prompt.len(), MAIN_PROMPT_LEN, "{context}");
            assert_eq!(fnv(&prompt), MAIN_PROMPT_HASH, "{context}\n{prompt}");
            assert_eq!(fnv(&serde_json::Value::Array(tools.clone()).to_string()), MAIN_TOOLS_HASH, "{context}");
        }
    }

    #[test]
    fn a_small_window_sends_the_six_core_tools_and_lists_the_rest_as_groups() {
        for (label, context) in [("small-8k", "8192"), ("small-16384", "16384")] {
            small_window_request(label, context);
        }
    }

    fn small_window_request(label: &str, context: &str) {
        let (prompt, tools) = first_request(label, context);
        let mut sent = names(&tools);
        assert_eq!(sent.pop().as_deref(), Some("load_tools"), "{sent:?}");
        sent.sort();
        assert_eq!(sent, ["edit_file", "read_file", "run_shell", "search_files", "todo", "write_file"]);
        assert!(prompt.contains("Tool groups you can load"), "{prompt}");
        for line in [
            "- explore: list folders and map a codebase (2 tools)",
            "- helpers: hand a job to a helper with its own context (1 tools)",
            "- patch: apply a unified diff (1 tools)",
        ] {
            assert!(prompt.contains(line), "{line}\n{prompt}");
        }
        assert!(prompt.contains("This window is small: long files and outputs come back in parts. Read the next part with offset (or start_line), or run a narrower command."), "{prompt}");
        assert!(!prompt.contains("Sub-agents (the delegate tool"), "the delegate note: {prompt}");
        assert!(!prompt.contains("In a codebase you don't know yet"), "the big-projects note: {prompt}");
        // todo is still sent, so its hint stays: the plan helps most where context is short.
        assert!(prompt.contains("For work with three or more steps, keep a todo list."), "the todo hint: {prompt}");
    }
}
