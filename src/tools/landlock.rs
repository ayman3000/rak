//! The fence on Linux: Landlock, the kernel's own way for a program to give
//! up rights without being root. Nothing to install: three system calls.
//!
//! A set of rules names the folders that stay writable; a command started
//! under it, and everything that command starts, is refused any other write
//! (create, change, delete, rename). Reading and the network are left alone.
//!
//! Landlock can only open folders, not close one inside an open folder. So
//! where keys live inside a writable folder (the project is the home folder),
//! that folder is opened piece by piece, leaving the keys out: see `rules`.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};

// Stable numbers, the same on every architecture.
const CREATE_RULESET: libc::c_long = 444;
const ADD_RULE: libc::c_long = 445;
const RESTRICT_SELF: libc::c_long = 446;
const VERSION_FLAG: u32 = 1;
const PATH_BENEATH: libc::c_int = 1;

const WRITE_FILE: u64 = 1 << 1;
const REMOVE_DIR: u64 = 1 << 4;
const REMOVE_FILE: u64 = 1 << 5;
const MAKE_CHAR: u64 = 1 << 6;
const MAKE_DIR: u64 = 1 << 7;
const MAKE_REG: u64 = 1 << 8;
const MAKE_SOCK: u64 = 1 << 9;
const MAKE_FIFO: u64 = 1 << 10;
const MAKE_BLOCK: u64 = 1 << 11;
const MAKE_SYM: u64 = 1 << 12;
const REFER: u64 = 1 << 13; // moving between folders: version 2
const TRUNCATE: u64 = 1 << 14; // version 3

/// The oldest Landlock the fence is built on (Linux 5.19). Version 1 refuses
/// every move between two folders, inside the project too, which breaks git.
const OLDEST: i64 = 2;

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
}

#[repr(C, packed)]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

/// The Landlock version this kernel runs, or 0 when it has none (an old
/// kernel, switched off at boot, or refused by a container's filter).
pub fn version() -> i64 {
    // SAFETY: a system call with no pointers; it only returns a number.
    let v = unsafe { libc::syscall(CREATE_RULESET, std::ptr::null::<RulesetAttr>(), 0usize, VERSION_FLAG) };
    v.max(0) as i64
}

pub fn works() -> bool {
    version() >= OLDEST && ruleset(&[std::env::temp_dir()]).is_some()
}

/// Every kind of write this kernel's Landlock can refuse.
fn writes(version: i64) -> u64 {
    let mut all =
        WRITE_FILE | REMOVE_DIR | REMOVE_FILE | MAKE_CHAR | MAKE_DIR | MAKE_REG | MAKE_SOCK | MAKE_FIFO | MAKE_BLOCK | MAKE_SYM | REFER;
    if version >= 3 {
        all |= TRUNCATE;
    }
    all
}

/// Pure but for reading folders — unit-tested. The paths to open so that
/// `writable` can be written and `never` can not. A writable folder with a
/// `never` folder inside it is replaced by what it holds, except the way to
/// that folder; new entries can then not be made at those levels.
pub fn rules(writable: &[PathBuf], never: &[PathBuf]) -> Vec<PathBuf> {
    let mut open = Vec::new();
    for folder in writable {
        if never.iter().any(|n| folder.starts_with(n)) {
            continue;
        }
        if never.iter().any(|n| n.starts_with(folder)) {
            around(folder, never, &mut open);
        } else {
            open.push(folder.clone());
        }
    }
    let mut seen = std::collections::HashSet::new();
    open.retain(|p| seen.insert(p.clone()));
    open
}

fn around(folder: &Path, never: &[PathBuf], open: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        // A link is left out: opening it would open what it points to.
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() || never.contains(&path) {
            continue;
        }
        if never.iter().any(|n| n.starts_with(&path)) {
            around(&path, never, open);
        } else {
            open.push(path);
        }
    }
}

/// A set of rules that leaves only `open` (and /dev and /proc) writable, or
/// None where Landlock is missing. A path that isn't there is skipped.
pub fn ruleset(open: &[PathBuf]) -> Option<OwnedFd> {
    let version = version();
    if version < OLDEST {
        return None;
    }
    let all = writes(version);
    let attr = RulesetAttr { handled_access_fs: all };
    // SAFETY: `attr` lives through the call and its size is given.
    let fd = unsafe { libc::syscall(CREATE_RULESET, &attr as *const RulesetAttr, std::mem::size_of::<RulesetAttr>(), 0u32) };
    if fd < 0 {
        return None;
    }
    // SAFETY: a new descriptor that nothing else owns.
    let set = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    // Devices (the terminal, /dev/null) and a process's own entries.
    let system = [PathBuf::from("/dev"), PathBuf::from("/proc")];
    for path in open.iter().chain(&system) {
        use std::os::unix::fs::OpenOptionsExt;
        let Ok(file) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_CLOEXEC).open(path) else { continue };
        let is_dir = file.metadata().map(|m| m.is_dir()).unwrap_or(false);
        // A rule for a file takes only what can be done to a file.
        let allowed = if is_dir { all } else { all & (WRITE_FILE | TRUNCATE) };
        let rule = PathBeneathAttr { allowed_access: allowed, parent_fd: file.as_raw_fd() };
        // SAFETY: `rule` and both descriptors live through the call.
        unsafe { libc::syscall(ADD_RULE, set.as_raw_fd(), PATH_BENEATH, &rule as *const PathBeneathAttr, 0u32) };
    }
    Some(set)
}

/// Puts the calling process under `set` for good. Meant for the moment
/// between fork and exec: two system calls and nothing else.
pub fn enter(set: &OwnedFd) -> std::io::Result<()> {
    // SAFETY: system calls with plain numbers. Giving up new rights is what
    // Landlock asks for first (so a setuid program can't step outside).
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 || libc::syscall(RESTRICT_SELF, set.as_raw_fd(), 0u32) != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::testing::temp_dir;
    use super::*;

    #[test]
    fn a_folder_that_holds_keys_is_opened_around_them() {
        let home = super::super::real_path(&temp_dir("landlock-home"));
        for dir in [".ssh", ".config/rak", ".config/other", "code/app"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        std::fs::write(home.join("notes.txt"), "").unwrap();
        std::os::unix::fs::symlink(home.join(".ssh"), home.join("keys-link")).unwrap();
        let never = [home.join(".ssh"), home.join(".config/rak")];
        let mut open = rules(&[home.clone(), PathBuf::from("/elsewhere"), home.clone(), home.join(".ssh/inside")], &never);
        open.sort();
        let mut want = vec![PathBuf::from("/elsewhere"), home.join(".config/other"), home.join("code"), home.join("notes.txt")];
        want.sort();
        assert_eq!(open, want);
        // With no keys inside, a folder is opened whole.
        assert_eq!(rules(&[home.join("code")], &never), [home.join("code")]);
    }

    #[test]
    fn truncating_is_refused_only_where_the_kernel_can() {
        assert_eq!(writes(2) & TRUNCATE, 0);
        assert_ne!(writes(3) & TRUNCATE, 0);
        assert_ne!(writes(2) & REFER, 0);
    }
}
