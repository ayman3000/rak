//! Esc stops a running request, as the first Ctrl-C does. While a request
//! runs, a thread reads the keyboard a key at a time: Esc alone asks the
//! request to stop; any other key is kept, in order, for the next prompt
//! (arrow keys too, which start with Esc). A question asked during the
//! request (an approval, "Continue with …?") pauses the reading first, so
//! the answer is typed as before.

use rak::interrupt::Stop;

/// Pure — unit-tested. What the bytes read after an Esc mean: with nothing
/// after it, the Esc key itself; otherwise a key that starts with Esc (an
/// arrow, Alt+letter), which is kept for the prompt.
pub fn lone_esc(after: &[u8]) -> bool {
    after.is_empty()
}

#[cfg(unix)]
mod unix {
    use rak::interrupt::Stop;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::thread::JoinHandle;

    struct Watch {
        on: Arc<AtomicBool>,
        thread: JoinHandle<()>,
        original: libc::termios,
    }

    static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
    /// Held by the watcher while it waits for a key, and by a question for
    /// as long as it is asked: the two never read at once.
    static GATE: Mutex<()> = Mutex::new(());
    static PAUSED: AtomicBool = AtomicBool::new(false);
    /// The terminal as it was, for a quit from the Ctrl-C handler, which
    /// must not take a lock.
    static SAVED: std::sync::OnceLock<libc::termios> = std::sync::OnceLock::new();
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    /// Keys typed during the request, for the next prompt.
    pub static TYPED: Mutex<VecDeque<u8>> = Mutex::new(VecDeque::new());

    fn get_termios() -> Option<libc::termios> {
        let mut t: libc::termios = unsafe { std::mem::zeroed() };
        (unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut t) } == 0).then_some(t)
    }

    fn set_termios(t: &libc::termios) {
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, t) };
    }

    /// Keys one at a time, not shown; Ctrl-C stays a signal.
    fn keys_mode(original: &libc::termios) -> libc::termios {
        let mut t = *original;
        t.c_lflag &= !(libc::ICANON | libc::ECHO);
        t.c_cc[libc::VMIN] = 1;
        t.c_cc[libc::VTIME] = 0;
        t
    }

    fn ready(ms: i32) -> bool {
        let mut fds = libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 };
        unsafe { libc::poll(&mut fds, 1, ms) > 0 && fds.revents & libc::POLLIN != 0 }
    }

    fn byte() -> Option<u8> {
        let mut b = 0u8;
        (unsafe { libc::read(libc::STDIN_FILENO, &mut b as *mut u8 as *mut libc::c_void, 1) } == 1).then_some(b)
    }

    fn watch(on: Arc<AtomicBool>, stop: Stop) {
        while on.load(Ordering::SeqCst) {
            if PAUSED.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(50));
                continue;
            }
            let Ok(_gate) = GATE.try_lock() else {
                std::thread::sleep(std::time::Duration::from_millis(20));
                continue;
            };
            if !ready(100) {
                continue;
            }
            let Some(key) = byte() else {
                // End of input: nothing more to read.
                return;
            };
            if key != 0x1b {
                TYPED.lock().unwrap().push_back(key);
                continue;
            }
            // An Esc alone, or the start of a longer key.
            let mut after = Vec::new();
            while ready(30) {
                match byte() {
                    Some(b) => after.push(b),
                    None => break,
                }
            }
            if super::lone_esc(&after) {
                if !stop.requested() {
                    stop.request();
                    eprint!("\n⏹ stopping… (Esc)\n");
                }
            } else {
                let mut typed = TYPED.lock().unwrap();
                typed.push_back(0x1b);
                typed.extend(after);
            }
        }
    }

    pub fn start(stop: Stop) {
        let mut slot = WATCH.lock().unwrap();
        if slot.is_some() || unsafe { libc::isatty(libc::STDIN_FILENO) } != 1 {
            return;
        }
        let Some(original) = get_termios() else { return };
        let _ = SAVED.set(original);
        set_termios(&keys_mode(&original));
        ACTIVE.store(true, Ordering::SeqCst);
        PAUSED.store(false, Ordering::SeqCst);
        let on = Arc::new(AtomicBool::new(true));
        let thread = {
            let on = on.clone();
            std::thread::spawn(move || watch(on, stop))
        };
        *slot = Some(Watch { on, thread, original });
    }

    pub fn end() {
        let Some(w) = WATCH.lock().unwrap().take() else { return };
        w.on.store(false, Ordering::SeqCst);
        let _ = w.thread.join();
        set_termios(&w.original);
        ACTIVE.store(false, Ordering::SeqCst);
    }

    /// Safe in a signal handler: puts the terminal back before rak quits.
    pub fn restore_now() {
        if ACTIVE.load(Ordering::SeqCst) {
            if let Some(original) = SAVED.get() {
                set_termios(original);
            }
        }
    }

    /// For a question during the request: the terminal is as before (lines,
    /// shown as typed) until this is dropped.
    pub struct Paused {
        _gate: Option<MutexGuard<'static, ()>>,
    }

    pub fn pause() -> Paused {
        let original = WATCH.lock().unwrap().as_ref().map(|w| w.original);
        let Some(original) = original else { return Paused { _gate: None } };
        PAUSED.store(true, Ordering::SeqCst);
        let gate = GATE.lock().unwrap_or_else(|e| e.into_inner());
        set_termios(&original);
        Paused { _gate: Some(gate) }
    }

    impl Drop for Paused {
        fn drop(&mut self) {
            if self._gate.is_none() {
                return;
            }
            if let Some(original) = WATCH.lock().unwrap().as_ref().map(|w| w.original) {
                set_termios(&keys_mode(&original));
            }
            PAUSED.store(false, Ordering::SeqCst);
        }
    }
}

/// Starts reading keys for Esc, when stdin is a terminal.
pub fn start(_stop: Stop) {
    #[cfg(unix)]
    unix::start(_stop);
}

/// Stops reading keys; the terminal is as it was.
pub fn end() {
    #[cfg(unix)]
    unix::end();
}

/// Puts the terminal back at once, for rak quitting mid-request.
pub fn restore_now() {
    #[cfg(unix)]
    unix::restore_now();
}

#[cfg(unix)]
pub use unix::Paused;
#[cfg(not(unix))]
pub struct Paused;

/// Pauses the reading while a question is asked.
pub fn pause() -> Paused {
    #[cfg(unix)]
    return unix::pause();
    #[cfg(not(unix))]
    Paused
}

/// A key typed while the request ran, for the prompt to read first.
pub fn typed_key() -> Option<u8> {
    #[cfg(unix)]
    return unix::TYPED.lock().ok()?.pop_front();
    #[cfg(not(unix))]
    None
}

/// Keys as if typed while a request ran, for tests.
#[cfg(all(test, unix))]
pub fn push_typed(keys: &[u8]) {
    unix::TYPED.lock().unwrap().extend(keys);
}

/// Drops the keys typed while the request ran.
pub fn drop_typed() {
    #[cfg(unix)]
    if let Ok(mut typed) = unix::TYPED.lock() {
        typed.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_alone_stops_and_a_key_starting_with_esc_is_kept() {
        assert!(lone_esc(&[]));
        assert!(!lone_esc(b"[A"), "an arrow key");
        assert!(!lone_esc(b"b"), "Alt+b");
    }
}
