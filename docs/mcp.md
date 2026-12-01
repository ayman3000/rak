# MCP servers

Tools from outside rak come through the [Model Context Protocol](https://modelcontextprotocol.io). A server is a separate program or a web address; its tools join rak's own. Back to the [README](../README.md).

## Adding one

Most servers' pages show a block of JSON to "add to your MCP client". rak takes it in whichever way is easiest:

```bash
rak mcp add canva                                                    # a server rak knows by name
rak mcp add                                                          # paste the JSON, or the page's address, or answer questions
rak mcp add https://github.com/ChromeDevTools/chrome-devtools-mcp    # read it from the page
rak mcp add '{ "mcpServers": { "files": { "command": "npx", "args": ["-y", "fs-mcp", "."] } } }'
```

Whichever you use, rak shows what it found and asks before it saves, because a server is a program that runs on your machine:

```
From https://github.com/ChromeDevTools/chrome-devtools-mcp:
  chrome-devtools
    runs:  npx -y chrome-devtools-mcp@latest
This is a program rak will start on your machine. It is downloaded when it starts, so what runs is whatever its publisher last released.
Add it? y: for all projects · p: this project only · n: no ›
```

- **By name:** rak knows a few servers by name, so there is no address to look up: `canva`, `chrome-devtools`, `linear`, `notion`, `paypal`, `playwright` and `sentry` (`rak mcp --help` lists them). The web ones ask you to sign in, and your browser opens for it. A name rak doesn't know says so and lists these.
- **A page with several configs** (one per client, or with options) lists them numbered for you to pick. Repeats of the same one are shown once.
- **A value the page left blank** (`<YOUR_API_KEY>`, `/path/to/project`) is asked for; a key is typed without showing.
- **Nothing found?** Some pages have no JSON, or keep it elsewhere. rak says so and asks you to paste it, or press Enter to answer three questions: a name, the command or web address, and any variables it needs.
- **In a chat,** `/mcp add` does the same, and the server's tools are usable at once, with no restart.
- **In a script,** `-y` skips the question when the source names one server with nothing to fill in; `rak mcp add -` reads the JSON from a pipe. `-y` may also come after `NAME --url URL`, where it changes nothing.

Or name it yourself, or edit the file:

```bash
rak mcp add files -- npx -y @modelcontextprotocol/server-filesystem .        # a program
rak mcp add docs --url https://example.com/mcp -H 'Authorization: Bearer KEY'  # a web address
rak mcp list                                                                  # try each one
rak mcp remove files
```

- **Where:** `~/.config/rak/mcp.json` for all projects, or `./.rak/mcp.json` with `--project`. Same shape as Claude Code and Cursor, so entries can be pasted across. `add` connects once so a typo shows straight away; `-e KEY=VALUE` sets an environment variable for a program. The file is readable by you only, since it can hold keys.
- **Names** are `server__tool`, so a server's `read_file` can't be mistaken for rak's.
- **Approval:** a tool the server marks read-only runs freely; any other asks first (`s` at the prompt allows all of that server's tools for the session). `--read-only` keeps only read-only tools; `--no-mcp` leaves servers out.
- **Large servers load when needed.** Tool descriptions are sent on every call, so a server whose descriptions pass about 1,000 tokens is named in one line instead, and its tools are sent only after the model calls `load_tools` for it.
- **A project's servers wait for trust.** A `./.rak/mcp.json` that came with a cloned repository is used only once you trust the folder (see [Safety](safety.md)).
- **Not there yet:** MCP prompts and resources.

## Signing in

Some servers at a web address ask you to sign in first: Canva, for example. rak says so, and one command opens your browser:

```bash
rak mcp add canva --url https://mcp.canva.com/mcp   # in a terminal, your browser opens to sign in
rak mcp login canva                                 # sign in (again) at any time
rak mcp logout canva                                # forget the sign-in
```

- **No extra step.** Adding a server that wants a sign-in opens your browser at once, after the usual question about saving it. In a script or CI, where no one can use a browser, nothing waits: rak says `needs a sign-in` and to run `rak mcp login NAME`.
- **In a chat,** `/mcp add` signs in the same way, and `/mcp login canva` signs in again; the server's tools join that chat. A sign-in made from the shell (`rak mcp login`) also reaches an open chat: the waiting server is tried again before your next request.
- **What happens:** rak finds the server's sign-in page from its own description, registers itself there as "rak", and opens your browser. After you allow it, the browser comes back to rak on 127.0.0.1 and rak connects. This is the sign-in the MCP specification describes (OAuth 2.1 with PKCE); the token it gets works for that one server only.
- **The tokens** are kept in `~/.config/rak/mcp-auth.json`, readable by you only. rak renews them before they end. When a sign-in can no longer be renewed, the server says `needs a sign-in` again and `rak mcp login NAME` fixes it.
- **A key instead:** a server that gives you a key takes it in a header (`-H 'Authorization: Bearer KEY'`); rak then sends that key and never asks for a sign-in.
- **On a remote machine,** the browser must reach that machine's 127.0.0.1: open the address rak prints on a computer that can, after forwarding the port with `ssh -L`.
