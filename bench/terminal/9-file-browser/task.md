Write browse.py, a full-screen file browser for the terminal using Python's curses.
- It lists the current folder's entries, folders first, each folder ending with "/".
- Up/Down move a highlight ">"; Enter on a folder opens it; Backspace goes to the parent (never above the start folder).
- The top line shows the current path relative to the start folder ("./" at the start).
- Enter on a file shows its first 10 lines; any key goes back to the list.
- "q" quits with exit code 0.
Run it with: python3 browse.py
