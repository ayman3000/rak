Write todo_tui.py, a full-screen todo list for the terminal using Python's curses (no other packages).
- It starts with an empty list and shows the line "No todos" when empty.
- "a" asks for a todo on the bottom line ("New: "), Enter adds it.
- Each todo is shown as "[ ] text", or "[x] text" once done.
- The arrow keys move a ">" marker between todos; "x" toggles the marked todo's "[ ]" / "[x]".
- "d" deletes the marked todo.
- "q" quits with exit code 0 and leaves the terminal as it was.
- Todos are kept in todos.json in the current folder (a JSON list), loaded at start and saved on every change.
Run it with: python3 todo_tui.py
