//! The `rak` command: one request from the command line, or a chat when
//! started without one. Everything it does on the terminal is in src/cli;
//! the agent itself is the library (src/lib.rs).

mod cli;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("mcp") {
        cli::mcp_command::run(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("keys") {
        cli::keys_command::run(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("settings") {
        cli::settings_command::run(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("setup") {
        cli::setup::command(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("skills") {
        cli::skills_command::run(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("engines") {
        cli::engines_command::run(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("login") {
        cli::login::login_command(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("logout") {
        cli::login::logout_command(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("update") {
        cli::update::run(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("workflow") {
        cli::workflow_command::run(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("talk") && cli::talk_command::is_command(&argv[1..]) {
        cli::talk_command::run(&argv[1..]);
    }
    // `rak telegram`: its own commands, or a chat the phone follows.
    let mut argv = argv;
    if argv.first().map(String::as_str) == Some("telegram") {
        if cli::telegram_command::is_command(&argv[1..]) {
            cli::telegram_command::run(&argv[1..]);
        }
        argv[0] = "--remote".to_string();
    }
    let options = cli::args::parse_args(argv);
    std::process::exit(cli::session::run(options));
}
