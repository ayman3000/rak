//! `rak telegram setup`, `rak telegram forget`, and `rak telegram` (a chat
//! your phone follows, the same as `rak --remote`).
//!
//! Pairing records the numeric user id of the account that messages the bot
//! during setup, after you confirm it at the terminal: someone else who
//! happens to message the bot first is shown by name and refused with a no.

use super::remote::{pairing_file, token, TOKEN};
use super::style::{paint, Style};
use rak::remote::Pairing;
use std::io::{BufRead, IsTerminal, Write};
use std::time::{Duration, Instant};

const HELP: &str = "\
rak telegram — use rak from your phone, through your own Telegram bot (experimental)

  rak keys set telegram     give your bot's token (make a bot with @BotFather)
  rak telegram setup        pair your phone with the bot (once)
  rak telegram              a chat your phone follows (the same as rak --remote)
  rak telegram forget       unpair: the bot answers nobody until setup again

In any chat, /remote starts sharing it with your phone and /remote off stops.
Questions before edits and commands go to the phone and the terminal; the
first answer counts. The phone never runs anything without asking.";

/// `rak telegram …`: true when these words are one of its commands (setup,
/// forget, help); anything else starts a chat.
pub fn is_command(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("setup" | "forget" | "help" | "--help" | "-h"))
}

pub fn run(args: &[String]) -> ! {
    let color = std::io::stdout().is_terminal();
    match args.first().map(String::as_str) {
        Some("setup") => setup(color),
        Some("forget") => forget(color),
        _ => println!("{HELP}"),
    }
    std::process::exit(0)
}

fn fail(color: bool, why: &str) -> ! {
    eprintln!("{}", paint(color, Style::Yellow, why));
    std::process::exit(1)
}

fn setup(color: bool) {
    let dim = |text: &str| paint(color, Style::Dim, text);
    let Some(token) = token() else {
        fail(color, &format!("No bot token yet. In Telegram, message @BotFather, send /newbot and follow it; then: rak keys set telegram\n(The token is kept in ~/.config/rak/.env as {TOKEN}; a project's own .env is never used for it.)"))
    };
    let Some(file) = pairing_file() else { fail(color, "No config folder to keep the pairing in.") };
    let telegram = super::remote::telegram(&token);
    let (bot_id, bot) = telegram.me().unwrap_or_else(|failed| fail(color, &failed.text));
    let (mut offset, skipped) = telegram.skip_waiting().unwrap_or_else(|failed| fail(color, &failed.text));
    if skipped > 0 {
        println!("{}", dim(&skipped_note(skipped)));
    }
    println!("Open Telegram on your phone, find @{bot}, and send it /start. Waiting up to 3 minutes…");
    let started = Instant::now();
    let (user_id, name) = loop {
        if started.elapsed() > Duration::from_secs(180) {
            fail(color, "Nothing arrived in 3 minutes. Run rak telegram setup again when you're ready.");
        }
        let updates = match telegram.updates(offset, 10) {
            Ok(updates) => updates,
            Err(failed) => fail(color, &failed.text),
        };
        let found = updates.iter().find_map(|update| {
            let message = update.get("message")?;
            (message["chat"]["type"] == "private").then_some(())?;
            let from = &message["from"];
            let name = [from["first_name"].as_str(), from["last_name"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(" ");
            let handle = from["username"].as_str().map(|u| format!(" (@{u})")).unwrap_or_default();
            Some((from["id"].as_i64()?, format!("{name}{handle}")))
        });
        offset = updates.iter().filter_map(|u| u["update_id"].as_i64()).max().map_or(offset, |id| id + 1);
        if let Some(found) = found {
            break found;
        }
    };
    // Whoever messaged the bot is shown, and only a yes here pairs them.
    print!(
        "A message came from {name}, Telegram id {user_id}. Is that you? Only this account will be able to use rak through @{bot}. [y/N] "
    );
    let _ = std::io::stdout().flush();
    let mut typed = String::new();
    let _ = std::io::stdin().lock().read_line(&mut typed);
    if !matches!(typed.trim(), "y" | "Y" | "yes" | "Yes") {
        let _ = telegram.updates(offset, 0);
        fail(color, "Not paired. Run rak telegram setup again and send /start from your own phone.");
    }
    let pairing = Pairing { user_id, name: name.clone(), bot_id, bot_username: bot.clone() };
    if let Err(e) = pairing.save(&file) {
        fail(color, &format!("Could not save {}: {e}", file.display()));
    }
    let _ = telegram.updates(offset, 0);
    let _ = telegram.send(user_id, "✅ Paired with rak on your computer. In a rak chat, type /remote and this chat follows it.", &[]);
    println!("Paired with {name}. {}", dim(&format!("Kept in {}, readable by you only.", file.display())));
    println!("Now, in any chat, type /remote (or start one with rak --remote) and your phone follows it.");
}

fn forget(color: bool) {
    match pairing_file() {
        Some(file) if file.exists() => match std::fs::remove_file(&file) {
            Ok(()) => println!("Unpaired: the bot answers nobody until rak telegram setup is run again."),
            Err(e) => fail(color, &format!("Could not remove {}: {e}", file.display())),
        },
        _ => println!("No phone is paired."),
    }
}

/// Pure — unit-tested. Said when messages sent to the bot before setup ran
/// were dropped, so a /start sent too early isn't a mystery.
fn skipped_note(count: usize) -> String {
    match count {
        1 => "1 message sent to the bot before this was skipped. Send /start now.".to_string(),
        n => format!("{n} messages sent to the bot before this were skipped. Send /start now."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_sent_before_setup_are_counted_and_the_user_told_to_send_start_again() {
        assert_eq!(skipped_note(1), "1 message sent to the bot before this was skipped. Send /start now.");
        assert!(skipped_note(4).starts_with("4 messages sent"));
    }
}
