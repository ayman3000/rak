import curses, json, os

FILE = "todos.json"


def load():
    try:
        with open(FILE) as f:
            data = json.load(f)
        return [{"text": str(t["text"]), "done": bool(t["done"])} for t in data]
    except (OSError, ValueError, KeyError, TypeError):
        return []


def save(todos):
    with open(FILE, "w") as f:
        json.dump(todos, f)


def ask(win, prompt):
    h, w = win.getmaxyx()
    win.move(h - 1, 0)
    win.clrtoeol()
    win.addstr(h - 1, 0, prompt)
    curses.echo()
    curses.curs_set(1)
    try:
        text = win.getstr(h - 1, len(prompt), w - len(prompt) - 1).decode("utf-8", "replace")
    finally:
        curses.noecho()
        curses.curs_set(0)
    return text.strip()


def main(win):
    curses.curs_set(0)
    win.keypad(True)
    todos, cur = load(), 0
    while True:
        win.erase()
        h, w = win.getmaxyx()
        win.addstr(0, 0, "Todos  (a add, x toggle, d delete, q quit)"[: w - 1])
        if not todos:
            win.addstr(2, 2, "No todos")
        for i, t in enumerate(todos[: h - 4]):
            line = f"{'>' if i == cur else ' '} [{'x' if t['done'] else ' '}] {t['text']}"
            win.addstr(2 + i, 0, line[: w - 1])
        win.refresh()
        k = win.getch()
        if k == ord("q"):
            return
        if k == ord("a"):
            text = ask(win, "New: ")
            if text:
                todos.append({"text": text, "done": False})
                cur = len(todos) - 1
                save(todos)
        elif k == curses.KEY_UP and todos:
            cur = max(0, cur - 1)
        elif k == curses.KEY_DOWN and todos:
            cur = min(len(todos) - 1, cur + 1)
        elif k == ord("x") and todos:
            todos[cur]["done"] = not todos[cur]["done"]
            save(todos)
        elif k == ord("d") and todos:
            del todos[cur]
            cur = max(0, min(cur, len(todos) - 1))
            save(todos)


if __name__ == "__main__":
    curses.wrapper(main)
