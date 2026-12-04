# Your phone follows a chat (experimental)

> [!WARNING]
> **Experimental.** Tried with a real bot and phone, but still new: it may change and may have rough edges. Report what you find in an [issue](https://github.com/ayman3000/rak/issues).

Start something in rak at your computer, walk away, and carry on from your phone through your own Telegram bot. It's the same chat, in the same folder, with the same rules: you see what rak is doing, answer its questions with a button, send the next request, or stop it. Back to the [README](../README.md).

**Contents:** [Set it up once](#set-it-up-once) · [Use it](#use-it) · [Several chats at once](#several-chats-at-once) · [On the phone](#on-the-phone) · [What the phone can and can't do](#what-the-phone-can-and-cant-do) · [How it works](#how-it-works) · [Limits](#limits)

Remote use is off unless you ask for it. A chat without `/remote` starts no thread, reads no Telegram file and makes no Telegram call.

## Set it up once

Five steps, about two minutes. Do them in this order.

1. **Make a bot.** In Telegram, open [@BotFather](https://t.me/BotFather) and send `/newbot`. It asks for:
   - a **name**, any text, such as `rak`;
   - a **username**, unique in all of Telegram and ending in `bot`, such as `rak_agent_bot` or `my_rak_bot`. If it's taken, add a few letters or digits.

   BotFather then gives you the bot's **token**, a long line like `123456789:AA…`. Copy it, and don't share it.

2. **Give rak the token.** Paste it when asked; it isn't shown, and it's saved in `~/.config/rak/.env` as `RAK_TELEGRAM_TOKEN`:

   ```bash
   rak keys set telegram
   ```

3. **Pair your phone.** Run this at the computer first:

   ```bash
   rak telegram setup
   ```

   When it says *"Waiting up to 3 minutes…"*, open your bot in Telegram on the phone and send `/start`.

   > **Run setup first, then send `/start`.** Anything sent to the bot before setup runs is skipped, and setup says so: "4 messages sent to the bot before this were skipped. Send /start now."

4. **Say it's you.** rak shows who sent `/start` and asks *"Is that you?"*. Type `y` and press Enter. The bot replies **"✅ Paired with rak on your computer."** Only that account can use rak through the bot. rak keeps your numeric Telegram id (not your username, which can change hands) in `~/.config/rak/telegram.json`, readable by you only.

5. **Start a chat your phone follows:**

   ```bash
   rak --remote
   ```

   Or type `/remote` in a chat that's already open. The bot says **"Following rak"**. Now send a request from the phone, such as `what does this project do?`. It runs at the computer, and the answer shows in both places.

`/remote off` stops following; `rak telegram forget` unpairs the phone.

## Use it

In any chat:

```
/remote
```

Your phone now follows this chat. `/remote off` stops it, and so does ending the chat; the phone is told either way. You can also start a chat that's followed from the start:

```bash
rak --remote          # or: rak telegram
```

A chat's history is saved as always, so `rak -c` continues one at the computer.

## Several chats at once

Turn on your bot's **Threaded Mode** and each chat that follows your phone gets its own **topic** in the bot's chat, named after its folder and branch. Several chats follow at once: write in a topic, and it goes to that folder's chat.

**Turn it on (once):** in Telegram, open @BotFather, tap **Open** (bottom left), choose your bot, then **Bot Settings → Threaded Mode**. The note about a fee there is for bots that sell things for Telegram Stars; rak sells nothing.

```
rak_agent_bot
  api (main)
  web (feature-login)
  docs (main)
```

- **`/remote` in a folder** opens its topic: the one it had before, when it's still there, or a new one.
- **Write inside a topic** to talk to that chat; approvals and answers come back in the same topic.
- **The main chat:** with one chat following, a message there goes to it. With several, the bot answers with the list of topics, each a link that opens it.
- **When a chat ends** (or `/remote off`), its topic is renamed "… (ended)" and keeps its history. A message there is answered "This rak chat has ended". `/remote` in that folder again opens it again.

With Threaded Mode off, one chat follows at a time: `/remote` in another chat moves the phone there, and the first one says so and goes on at the terminal only. rak says which mode you're in when a chat starts following. If you turned Threaded Mode on and rak still says one chat at a time, the line under it gives Telegram's answer.

**Turned it on, but Telegram answers "the chat is not a forum"?** Telegram's bot server can keep the bot's old settings. Make it read them again with a new token:

1. In @BotFather: **Open** → your bot → **API Token → Revoke**, and copy the new token.
2. `rak keys set telegram` and paste it. It's the same bot, so your phone stays paired.
3. Start the chats again with `rak --remote`.

## On the phone

- **Type a request** as you would in the chat. The terminal shows it marked "(from the phone)" and runs it. A request sent while one runs is queued and starts after it.
- **Progress:** one message shows the step rak is on ("edit_file calc.py…"), and is removed when the answer arrives. Requests typed at the computer show on the phone too.
- **Questions** before an edit or a command go to the phone and to the terminal; the first answer counts, and the other side shows who answered. On the phone: **Yes**, **Always for this tool**, or **No**. A command is shown whole; an edit shows the lines it removes and adds. A No stops the request, as at the terminal.
- **Answers** arrive as normal messages, code in code blocks, long ones split.
- **Photos and files:** send one, with your request as its caption ("what's wrong on this screen?"). It is saved in the chat's folder under `.rak/from-phone/` (a `.gitignore` there keeps it out of git), and the request names it; a photo goes to the model as an image. Up to 20 MB, Telegram's limit for bots. Without a caption, rak asks the model to look at it.
- **Files back:** `/file PATH` sends a file from the chat's folder, as in `/file dist/report.pdf`. Only files inside the folder, never `.env` files or anything in `.git`, and up to 50 MB.

| Command | What it does |
|---|---|
| `/stop` | Stop the running request (a question waiting counts as stopped) |
| `/new` | Start a fresh conversation |
| `/status` | The folder, model, effort and mode, and whether a request is running |
| `/ask` | Ask again before every edit and command (forgets "Always for this tool") |
| `/file PATH` | Send you a file from the chat's folder |
| `/help` | The commands and how approvals work |

## What the phone can and can't do

The phone is never a way around anything the terminal asks.

- **Only you.** Every message and every button press is checked against the paired account. Anyone else, and any group chat, is ignored and logged by id only. Without a pairing file, rak answers nobody.
- **It always asks.** Attaching turns "allow everything" off (`-y`, an `A` answer, `/yes`), and `/yes` can't turn it on while the phone follows. There is no "everything" button, and `rak --remote -y` is refused. "Always for this tool" answers given before stay.
- **Only a button for this question counts.** A press on an older question's button answers nothing and says so; typed text such as "yes" never approves anything. A question nobody answers counts as no after an hour (`RAK_REMOTE_WAIT_MINUTES` in the key file sets another length).
- **Nothing old runs.** Messages sent to the bot while no chat was following are skipped when one attaches, and rak says how many.
- **Only its own commands.** From the phone, only the commands above work; the chat's own commands (`/add-dir`, `/key`, `/exit`, …) work at the computer only. The phone can't trust a folder either.
- **The token stays put.** It is read from the shell's environment or rak's own key file only, never from a project's `.env` (a cloned project could otherwise name its own bot). It goes only to Telegram, is replaced with `<token>` in every error and log line, and is not passed to commands the agent runs. rak also checks the token belongs to the bot you paired.

## How it works

- **Nothing listens on the network.** rak asks Telegram for new messages (long polling, every 10 seconds); there is no webhook and no open port.
- **Two threads while attached:** one reads from Telegram and answers `/stop`, `/status` and `/help` at once, even while a request runs; the other sends, so the chat never waits on the network. Progress edits are made at most every 2 seconds.
- **One reader per bot.** Telegram hands a bot's messages to one reader. With topics, the first chat that follows reads for all of them and puts each message in the folder of the chat it's for (`~/.config/rak/telegram/`, readable by you only); each chat sends its own replies. When the reader ends, the next chat takes over at once, and within 45 seconds if it was killed; the reader saves where it got to, so nothing is lost or run twice. Without topics, attaching writes `~/.config/rak/telegram.lock`, and the session that had the phone sees it change and stops reading.
- **A delivery log**, `~/.config/rak/telegram.log`: one line per message sent or failed and per stranger ignored, never the text.
- No new dependencies: the Bot API is a few JSON calls over HTTPS.

## Limits

- Several chats at once need the bot's Threaded Mode; without it, one at a time.
- A chat that was killed keeps its topic's name, without "(ended)".
- Voice notes from the phone are not read yet.
- If you answer a question at the computer, the phone's copy changes to say so; if you answer on the phone, the terminal prints the answer and carries on.
- Linux and macOS, like the rest of rak.
