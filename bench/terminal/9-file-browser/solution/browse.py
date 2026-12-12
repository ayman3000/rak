import curses, os


def entries(path):
    names = sorted(os.listdir(path), key=str.lower)
    dirs = [n + "/" for n in names if os.path.isdir(os.path.join(path, n))]
    files = [n for n in names if not os.path.isdir(os.path.join(path, n))]
    return dirs + files


def show_file(win, path):
    try:
        with open(path, errors="replace") as f:
            lines = [next(f, None) for _ in range(10)]
    except OSError as e:
        lines = [str(e)]
    win.erase()
    h, w = win.getmaxyx()
    win.addstr(0, 0, os.path.basename(path)[: w - 1])
    for i, line in enumerate(l for l in lines if l is not None):
        if 2 + i < h - 1:
            win.addstr(2 + i, 0, line.rstrip("\n").expandtabs()[: w - 1])
    win.addstr(h - 1, 0, "(any key: back)"[: w - 1])
    win.refresh()
    win.getch()


def main(win):
    curses.curs_set(0)
    win.keypad(True)
    start = os.getcwd()
    rel, cur, top = "", 0, 0
    while True:
        here = os.path.join(start, rel)
        items = entries(here)
        cur = max(0, min(cur, len(items) - 1))
        h, w = win.getmaxyx()
        rows = h - 2
        top = min(max(top, cur - rows + 1), cur)
        win.erase()
        win.addstr(0, 0, ("./" + rel)[: w - 1])
        for i, name in enumerate(items[top : top + rows]):
            win.addstr(1 + i, 0, (("> " if top + i == cur else "  ") + name)[: w - 1])
        win.refresh()
        k = win.getch()
        if k == ord("q"):
            return
        if k == curses.KEY_UP:
            cur -= 1
        elif k == curses.KEY_DOWN:
            cur += 1
        elif k in (curses.KEY_ENTER, 10, 13) and items:
            name = items[cur]
            if name.endswith("/"):
                rel, cur, top = rel + name, 0, 0
            else:
                show_file(win, os.path.join(here, name))
        elif k in (curses.KEY_BACKSPACE, 127, 8) and rel:
            parent = rel.rstrip("/").rpartition("/")[0]
            rel, cur, top = (parent + "/" if parent else ""), 0, 0


if __name__ == "__main__":
    curses.wrapper(main)
