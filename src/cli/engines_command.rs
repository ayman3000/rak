//! `/engines` and `rak engines`: the engines rak keeps in one place for
//! every project (src/engines), and installing, updating and removing them.
//! The model installs one itself (use_engine) the first time it needs it,
//! after asking; these are for doing it by hand.

use super::style::{paint, Style};
use rak::engines::{self, Engine};
use rak::interrupt::Stop;

pub const ENGINES_HELP: &str = "\
rak engines — big tools downloaded once and used from every project

  rak engines [list]          the engines, and which are installed
  rak engines install NAME    download one (the model also asks to, the first time)
  rak engines update NAME     move one to its latest version
  rak engines remove NAME     delete one; it is downloaded again when needed

ENGINES
  remotion   videos written as React code (needs Node.js 18+, about 630 MB)
  typst      PDF documents: reports, CVs, invoices, letters, books (about 45 MB)

They are kept in ~/.local/share/rak/engines (RAK_ENGINES_DIR to change it).
What you make (a video's code, a document) stays in your project's folder.
";

/// Never returns.
pub fn run(args: &[String]) -> ! {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{ENGINES_HELP}");
        std::process::exit(0);
    }
    let color = std::io::IsTerminal::is_terminal(&std::io::stdout()) && std::env::var_os("NO_COLOR").is_none();
    // Ctrl-C stops an install cleanly (its programs are in a group of their own).
    let stop = Stop::new();
    super::signals::install(stop.clone());
    super::signals::set_running(true);
    let ok = command(&args.join(" "), color, &stop);
    super::signals::set_running(false);
    std::process::exit(if ok { 0 } else { 1 });
}

/// `/engines …` in a chat or `rak engines …`. False when something failed.
pub fn command(args: &str, color: bool, stop: &Stop) -> bool {
    let dim = |text: &str| paint(color, Style::Dim, text);
    let warn = |text: &str| eprintln!("{}", paint(color, Style::Yellow, text));
    let Some(home) = engines::home() else {
        warn("No home folder to keep engines in: set RAK_ENGINES_DIR.");
        return false;
    };
    let mut words = args.split_whitespace();
    let action = words.next().unwrap_or("list");
    let named = words.next();
    // With one engine, its name can be left out.
    let engine = || -> Option<&'static Engine> {
        match named {
            Some(name) => engines::find(name),
            None if engines::ENGINES.len() == 1 => engines::ENGINES.first(),
            None => None,
        }
    };
    let unknown = || {
        let names: Vec<&str> = engines::ENGINES.iter().map(|e| e.name).collect();
        warn(&format!("Which engine? rak has: {}.", names.join(", ")));
        false
    };
    match action {
        "list" | "ls" => {
            // Broken between words to the screen's width, each line indented,
            // so a long line doesn't wrap at the edge and leave a word alone.
            let cols = super::term::size().0.max(40);
            let say = |indent: usize, text: &str| {
                for line in super::menu::wrapped(text, cols - 1 - indent, usize::MAX) {
                    println!("{}{}", " ".repeat(indent), dim(&line));
                }
            };
            for e in engines::ENGINES {
                let state = match e.installed(&home) {
                    Some(version) => {
                        let size = engines::shown_size(engines::folder_size(&e.folder(&home)));
                        paint(color, Style::Green, &format!("installed ({version}, {size})"))
                    }
                    None => dim(&format!("not installed ({} when downloaded)", e.disk)),
                };
                println!("  {}  {state}", paint(color, Style::Bold, e.name));
                say(4, e.what);
            }
            say(2, &format!("Kept in {}, for every project. /engines install|update|remove NAME", home.display()));
            say(2, "Ask for a video or a PDF and the agent uses its engine; the first time, it asks to download it.");
            true
        }
        "install" | "update" => {
            let Some(engine) = engine() else { return unknown() };
            let latest = action == "update";
            if !latest {
                if let Some(version) = engine.installed(&home) {
                    println!(
                        "{}",
                        dim(&format!("{} is installed ({version}). /engines update {} moves it to the latest.", engine.title, engine.name))
                    );
                    return true;
                }
            }
            println!(
                "{}",
                dim(&format!(
                    "Downloading {} ({}), once: every project reuses it. Ctrl-C stops.\nLicence: {}.",
                    engine.title, engine.disk, engine.licence
                ))
            );
            let say = |line: &str| eprintln!("{}", dim(line));
            match engine.install(&home, latest, stop, &say) {
                Ok(version) => {
                    let size = engines::shown_size(engines::folder_size(&engine.folder(&home)));
                    println!("{}", paint(color, Style::Green, &format!("✓ {} {version} is ready ({size}).", engine.title)));
                    true
                }
                Err(why) => {
                    warn(&why);
                    false
                }
            }
        }
        "remove" | "rm" => {
            let Some(engine) = engine() else { return unknown() };
            if !engine.folder(&home).exists() {
                println!("{}", dim(&format!("{} is not installed.", engine.title)));
                return true;
            }
            match engine.remove(&home) {
                Ok(size) => {
                    println!(
                        "{}",
                        dim(&format!(
                            "Removed {} ({} freed). It is downloaded again when needed.",
                            engine.title,
                            engines::shown_size(size)
                        ))
                    );
                    true
                }
                Err(why) => {
                    warn(&why);
                    false
                }
            }
        }
        _ => {
            warn("/engines [list] · install NAME · update NAME · remove NAME");
            false
        }
    }
}
