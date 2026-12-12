"""Drive a program in a pseudo-terminal the way a person at a terminal would: keys in, the screen out.

Stdlib only. The program gets TERM=xterm-256color and a rows x cols window. What it prints is fed to a small
screen model (cursor moves, erasing, scrolling, the alternate screen, repeated characters: what ncurses sends for
xterm-256color), so a test reads the screen a person would see, not the raw bytes. A snapshot of the screen is kept
after every chunk of output, so something that was on screen for a moment is found too.

Arrow keys are sent the way a terminal sends them: ESC O A..D once the program has asked for application cursor
keys (curses' keypad mode does), ESC [ A..D otherwise. Backspace is DEL (0x7f), as terminals send it.

    s = Session([sys.executable, "app.py"], cwd)
    s.wait_for("No todos")
    s.send("a"); s.send("milk\\r")
    s.key("down")
    assert "[ ] milk" in s.screen()
    code = s.close(b"q")    # sends q, waits for the exit, kills it if it doesn't
"""
import codecs, fcntl, os, pty, re, select, signal, struct, termios, time


class Screen:
    def __init__(self, rows, cols):
        self.rows, self.cols = rows, cols
        self.main = self._blank()
        self.alt = None  # the alternate screen while it is in use
        self.y = self.x = 0
        self.saved = (0, 0)
        self.top, self.bottom = 0, rows - 1
        self.app_cursor = False
        self.last = " "
        self.wrap_next = False
        self.state, self.params = "text", ""

    def _blank(self):
        return [[" "] * self.cols for _ in range(self.rows)]

    @property
    def grid(self):
        return self.alt if self.alt is not None else self.main

    def text(self):
        return "\n".join("".join(r).rstrip() for r in self.grid)

    def _scroll_up(self, n=1):
        g = self.grid
        for _ in range(n):
            del g[self.top]
            g.insert(self.bottom, [" "] * self.cols)

    def _scroll_down(self, n=1):
        g = self.grid
        for _ in range(n):
            del g[self.bottom]
            g.insert(self.top, [" "] * self.cols)

    def _linefeed(self):
        if self.y == self.bottom:
            self._scroll_up()
        elif self.y < self.rows - 1:
            self.y += 1

    def _put(self, ch):
        if self.wrap_next:
            self.x = 0
            self._linefeed()
            self.wrap_next = False
        self.grid[self.y][self.x] = ch
        self.last = ch
        if self.x == self.cols - 1:
            self.wrap_next = True
        else:
            self.x += 1

    def feed(self, s):
        for ch in s:
            st = self.state
            if st == "text":
                if ch == "\x1b":
                    self.state = "esc"
                elif ch == "\r":
                    self.x, self.wrap_next = 0, False
                elif ch == "\n" or ch == "\x0b" or ch == "\x0c":
                    self._linefeed()
                    self.wrap_next = False
                elif ch == "\b":
                    self.x, self.wrap_next = max(0, self.x - 1), False
                elif ch == "\t":
                    self.x = min(self.cols - 1, (self.x // 8 + 1) * 8)
                elif ch < " " or ch == "\x7f":
                    pass  # bell, shift in/out, ...
                else:
                    self._put(ch)
            elif st == "esc":
                self.state = "text"
                if ch == "[":
                    self.state, self.params = "csi", ""
                elif ch == "]":
                    self.state = "osc"
                elif ch in "()*+":
                    self.state = "charset"
                elif ch == "7":
                    self.saved = (self.y, self.x)
                elif ch == "8":
                    self.y, self.x = self.saved
                elif ch == "D":
                    self._linefeed()
                elif ch == "E":
                    self.x = 0
                    self._linefeed()
                elif ch == "M":
                    if self.y == self.top:
                        self._scroll_down()
                    elif self.y > 0:
                        self.y -= 1
                elif ch == "c":
                    self.__init__(self.rows, self.cols)
            elif st == "charset":
                self.state = "text"
            elif st == "osc":
                if ch == "\x07":
                    self.state = "text"
                elif ch == "\x1b":
                    self.state = "osc_esc"
            elif st == "osc_esc":
                self.state = "text" if ch == "\\" else "osc"
            elif st == "csi":
                if "@" <= ch <= "~":
                    self.state = "text"
                    self._csi(self.params, ch)
                else:
                    self.params += ch
                    if len(self.params) > 64:
                        self.state = "text"

    def _csi(self, params, final):
        private = params.startswith("?")
        nums = []
        for p in params.lstrip("?>=").split(";"):
            try:
                nums.append(min(int(p), 10000) if p else 0)
            except ValueError:
                nums.append(0)
        n = nums[0] if nums and nums[0] else 1
        g = self.grid
        self.wrap_next = False
        if private:
            if final in "hl":
                on = final == "h"
                for m in nums:
                    if m == 1:
                        self.app_cursor = on
                    elif m in (47, 1047, 1049):
                        if on and self.alt is None:
                            if m == 1049:
                                self.saved = (self.y, self.x)
                            self.alt = self._blank()
                        elif not on and self.alt is not None:
                            self.alt = None
                            if m == 1049:
                                self.y, self.x = self.saved
            return
        if final in "Hf":
            r = (nums[0] if nums and nums[0] else 1) - 1
            c = (nums[1] if len(nums) > 1 and nums[1] else 1) - 1
            self.y, self.x = min(max(r, 0), self.rows - 1), min(max(c, 0), self.cols - 1)
        elif final == "A":
            self.y = max(0, self.y - n)
        elif final in "Be":
            self.y = min(self.rows - 1, self.y + n)
        elif final in "Ca":
            self.x = min(self.cols - 1, self.x + n)
        elif final == "D":
            self.x = max(0, self.x - n)
        elif final == "E":
            self.y, self.x = min(self.rows - 1, self.y + n), 0
        elif final == "F":
            self.y, self.x = max(0, self.y - n), 0
        elif final in "G`":
            self.x = min(self.cols - 1, n - 1)
        elif final == "d":
            self.y = min(self.rows - 1, n - 1)
        elif final == "J":
            mode = nums[0] if nums else 0
            if mode == 0:
                g[self.y][self.x:] = [" "] * (self.cols - self.x)
                for r in range(self.y + 1, self.rows):
                    g[r] = [" "] * self.cols
            elif mode == 1:
                g[self.y][: self.x + 1] = [" "] * (self.x + 1)
                for r in range(self.y):
                    g[r] = [" "] * self.cols
            else:
                for r in range(self.rows):
                    g[r] = [" "] * self.cols
        elif final == "K":
            mode = nums[0] if nums else 0
            if mode == 0:
                g[self.y][self.x:] = [" "] * (self.cols - self.x)
            elif mode == 1:
                g[self.y][: self.x + 1] = [" "] * (self.x + 1)
            else:
                g[self.y] = [" "] * self.cols
        elif final == "X":
            for c in range(self.x, min(self.cols, self.x + n)):
                g[self.y][c] = " "
        elif final == "P":
            row = g[self.y]
            del row[self.x : self.x + n]
            row.extend([" "] * (self.cols - len(row)))
        elif final == "@":
            row = g[self.y]
            for _ in range(n):
                row.insert(self.x, " ")
            del row[self.cols :]
        elif final == "L" and self.top <= self.y <= self.bottom:
            for _ in range(n):
                del g[self.bottom]
                g.insert(self.y, [" "] * self.cols)
        elif final == "M" and self.top <= self.y <= self.bottom:
            for _ in range(n):
                del g[self.y]
                g.insert(self.bottom, [" "] * self.cols)
        elif final == "S":
            self._scroll_up(n)
        elif final == "T":
            self._scroll_down(n)
        elif final == "b":
            for _ in range(n):
                self._put(self.last)
        elif final == "r":
            t = (nums[0] if nums and nums[0] else 1) - 1
            b = (nums[1] if len(nums) > 1 and nums[1] else self.rows) - 1
            if 0 <= t < b < self.rows:
                self.top, self.bottom = t, b
            self.y = self.x = 0
        elif final == "s":
            self.saved = (self.y, self.x)
        elif final == "u":
            self.y, self.x = self.saved
        # m (colours), n (reports), t, ... change nothing a test reads


KEYS = {"up": "A", "down": "B", "right": "C", "left": "D"}


class Session:
    def __init__(self, argv, cwd, rows=24, cols=80, env=None, first_output_wait=5.0):
        self.rows, self.cols = rows, cols
        self.screen_model = Screen(rows, cols)
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")
        self.snapshots = []
        self.raw = bytearray()
        self.code = None
        pid, fd = pty.fork()
        if pid == 0:
            try:
                os.chdir(cwd)
                os.environ.update(TERM="xterm-256color", LINES=str(rows), COLUMNS=str(cols))
                os.environ.pop("NO_COLOR", None)
                os.environ.update(env or {})
                os.execvp(argv[0], argv)
            finally:
                os._exit(127)
        self.pid, self.fd = pid, fd
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        self._read_until(lambda: self.raw, first_output_wait)
        self.settle()

    # -- reading
    def _read_once(self, wait):
        if self.fd is None:
            return False
        r, _, _ = select.select([self.fd], [], [], wait)
        if not r:
            return False
        try:
            data = os.read(self.fd, 65536)
        except OSError:
            data = b""
        if not data:
            self._reap(block=False)
            return None
        self.raw.extend(data)
        self.screen_model.feed(self.decoder.decode(data))
        text = self.screen_model.text()
        if not self.snapshots or self.snapshots[-1] != text:
            self.snapshots.append(text)
        return True

    def _read_until(self, done, seconds):
        end = time.time() + seconds
        while time.time() < end and not done():
            if self._read_once(0.05) is None:
                return

    def settle(self, quiet=0.3, most=4.0):
        """Read until the program has printed nothing for `quiet` seconds (at most `most` seconds)."""
        end = time.time() + most
        last = time.time()
        while time.time() < end:
            got = self._read_once(0.05)
            if got is None:
                return
            if got:
                last = time.time()
            elif time.time() - last >= quiet:
                return

    def wait_for(self, pattern, seconds=5.0):
        """True once `pattern` (a regex) is on the screen; reads until then or `seconds`."""
        rx = re.compile(pattern, re.M)
        self._read_until(lambda: rx.search(self.screen_model.text()), seconds)
        return bool(rx.search(self.screen_model.text()))

    def seen(self, pattern, seconds=5.0):
        """True once `pattern` (a regex) has been on any screen so far (it may be gone again); reads until then."""
        rx = re.compile(pattern, re.M)
        self._read_until(lambda: any(rx.search(t) for t in self.snapshots), seconds)
        return any(rx.search(t) for t in self.snapshots)

    # -- writing
    def send(self, data, settle=True):
        if isinstance(data, str):
            data = data.encode()
        try:
            os.write(self.fd, data)
        except (OSError, TypeError):
            return
        if settle:
            self.settle()

    def key(self, name, settle=True):
        """Arrow keys as a terminal sends them; "backspace", "enter", "esc" too."""
        name = name.lower()
        if name in KEYS:
            self.send(("\x1bO" if self.screen_model.app_cursor else "\x1b[") + KEYS[name], settle)
        else:
            self.send({"backspace": b"\x7f", "enter": b"\r", "esc": b"\x1b", "tab": b"\t"}[name], settle)

    # -- what a test reads
    def screen(self):
        return self.screen_model.text()

    def history(self):
        """Every screen seen so far, joined."""
        return "\n\f\n".join(self.snapshots)

    def lines(self):
        return self.screen().split("\n")

    @property
    def alt_screen(self):
        return self.screen_model.alt is not None

    # -- ending
    def _reap(self, block):
        if self.code is not None:
            return True
        try:
            done, status = os.waitpid(self.pid, 0 if block else os.WNOHANG)
        except ChildProcessError:
            return True
        if done:
            self.code = os.waitstatus_to_exitcode(status)
            return True
        return False

    def wait_exit(self, seconds=5.0):
        end = time.time() + seconds
        while time.time() < end:
            if self._reap(block=False):
                break
            self._read_once(0.05)
        self.settle(quiet=0.1, most=0.5)
        return self.code

    def close(self, keys=None, seconds=5.0):
        """Send `keys` (if any), wait for the exit; kill the program if it doesn't end. -> exit code, None if killed."""
        if keys:
            self.send(keys)
        code = self.wait_exit(seconds)
        if code is None:
            try:
                os.kill(self.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            self._reap(block=True)
            self.code = None
            code = None
        if self.fd is not None:
            os.close(self.fd)
            self.fd = None
        return code

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        if self.fd is not None:
            self.close()


def drive(argv, keys, cwd, rows=24, cols=80, timeout=10.0):
    """-> (every screen seen, joined; exit code or None if it had to be killed). `keys`: list of str/bytes, or one
    of "up"/"down"/"left"/"right"/"backspace" as ("key", name); a float means wait that long."""
    s = Session(argv, cwd, rows, cols)
    for key in keys:
        if isinstance(key, float):
            s.settle(quiet=key, most=key + 2)
        elif isinstance(key, tuple):
            s.key(key[1])
        else:
            s.send(key)
    code = s.close(seconds=min(timeout, 5.0))
    return s.history(), code
