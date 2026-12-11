//! /undo: the files a request wrote, as they were before it. Each request is
//! a step; the file tools note a file before they first change it in that
//! step, and what they left after each write. /undo puts back the last
//! step's files, newest step first. A file changed since by someone else is
//! left alone and named. Commands (run_shell) are not tracked: what they
//! changed stays, and /undo says so.

use std::path::{Path, PathBuf};

/// Steps kept; older ones are dropped.
const STEPS: usize = 20;
/// A file bigger than this is not copied: its change can't be undone.
const LARGEST: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
enum Before {
    /// The file did not exist: undo removes it.
    Missing,
    Text(Vec<u8>),
    /// Too big to keep.
    TooBig,
}

#[derive(Debug, Clone)]
struct Change {
    path: PathBuf,
    before: Before,
    /// What the agent's last write left; None when unknown.
    after: Option<Vec<u8>>,
}

#[derive(Debug, Default)]
struct Step {
    /// The request, shortened, for /undo's answer.
    label: String,
    changes: Vec<Change>,
    commands: usize,
}

impl Step {
    fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.commands == 0
    }
}

/// What one /undo did.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub label: String,
    /// Put back as they were.
    pub restored: Vec<PathBuf>,
    /// Created by the request, so removed.
    pub removed: Vec<PathBuf>,
    /// Changed since the request wrote them: left alone.
    pub skipped: Vec<PathBuf>,
    /// Too big to have been kept, or could not be written.
    pub failed: Vec<(PathBuf, String)>,
    /// Commands the request ran, whose changes stay.
    pub commands: usize,
}

#[derive(Debug, Default)]
pub struct Journal {
    steps: Vec<Step>,
}

fn read(path: &Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

impl Journal {
    /// A request starts: its changes are a step of their own.
    pub fn begin(&mut self, request: &str) {
        if self.steps.last().is_some_and(Step::is_empty) {
            self.steps.pop();
        }
        let label = crate::text::one_line(request, 60);
        self.steps.push(Step { label, ..Default::default() });
        if self.steps.len() > STEPS {
            self.steps.remove(0);
        }
    }

    fn current(&mut self) -> &mut Step {
        if self.steps.is_empty() {
            self.steps.push(Step::default());
        }
        self.steps.last_mut().unwrap()
    }

    /// Before a tool writes `path`: keeps the file as it is, the first time
    /// in this step.
    pub fn before_write(&mut self, path: &Path) {
        let step = self.current();
        if step.changes.iter().any(|c| c.path == path) {
            return;
        }
        let before = match std::fs::metadata(path) {
            Err(_) => Before::Missing,
            Ok(m) if m.len() > LARGEST => Before::TooBig,
            Ok(_) => read(path).map_or(Before::TooBig, Before::Text),
        };
        step.changes.push(Change { path: path.to_path_buf(), before, after: None });
    }

    /// After a tool wrote `path`: what it left, to tell a later change by
    /// someone else.
    pub fn after_write(&mut self, path: &Path) {
        let step = self.current();
        if let Some(change) = step.changes.iter_mut().find(|c| c.path == path) {
            change.after = read(path);
        }
    }

    /// Whether `path` existed before the current request first wrote it.
    /// A file the request hasn't written yet: whether it exists now.
    pub fn existed_before(&self, path: &Path) -> bool {
        match self.steps.last().and_then(|step| step.changes.iter().find(|c| c.path == path)) {
            Some(change) => change.before != Before::Missing,
            None => path.exists(),
        }
    }

    /// The test files the current request changed that existed before it,
    /// relative to `cwd`, in the order first written.
    pub fn existing_tests_edited(&self, cwd: &Path) -> Vec<String> {
        let Some(step) = self.steps.last() else { return Vec::new() };
        step.changes
            .iter()
            .filter(|c| c.before != Before::Missing)
            .map(|c| c.path.strip_prefix(cwd).unwrap_or(&c.path).to_path_buf())
            .filter(|relative| crate::tools::is_test_path(relative))
            .map(|relative| relative.display().to_string())
            .collect()
    }

    /// A command ran in this step; what it changed is not tracked.
    pub fn command_ran(&mut self) {
        self.current().commands += 1;
    }

    /// Whether there is anything to undo.
    pub fn is_empty(&self) -> bool {
        self.steps.iter().all(Step::is_empty)
    }

    /// Takes back the last step that changed something.
    pub fn undo(&mut self) -> Option<Report> {
        while self.steps.last().is_some_and(Step::is_empty) {
            self.steps.pop();
        }
        let step = self.steps.pop()?;
        let mut report = Report { label: step.label, commands: step.commands, ..Default::default() };
        for change in step.changes.into_iter().rev() {
            let now = read(&change.path);
            if change.after.is_some() && now != change.after {
                report.skipped.push(change.path);
                continue;
            }
            match change.before {
                Before::TooBig => report.failed.push((change.path, "too big to have been kept".into())),
                Before::Missing => match std::fs::remove_file(&change.path) {
                    Ok(()) => report.removed.push(change.path),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => report.removed.push(change.path),
                    Err(e) => report.failed.push((change.path, e.to_string())),
                },
                Before::Text(bytes) => match std::fs::write(&change.path, bytes) {
                    Ok(()) => report.restored.push(change.path),
                    Err(e) => report.failed.push((change.path, e.to_string())),
                },
            }
        }
        Some(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rak-undo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(j: &mut Journal, path: &Path, text: &str) {
        j.before_write(path);
        std::fs::write(path, text).unwrap();
        j.after_write(path);
    }

    #[test]
    fn undo_puts_back_the_last_requests_files_then_the_one_before() {
        let d = dir("steps");
        let (a, b) = (d.join("a.txt"), d.join("b.txt"));
        std::fs::write(&a, "one").unwrap();
        let mut j = Journal::default();
        j.begin("first");
        write(&mut j, &a, "two");
        j.begin("second");
        write(&mut j, &a, "three");
        write(&mut j, &a, "four");
        write(&mut j, &b, "new");
        j.begin("nothing happens in this one");

        let r = j.undo().unwrap();
        assert_eq!(r.label, "second");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "two", "back to before the request, not the last write");
        assert!(!b.exists(), "a file the request made is removed");
        assert_eq!((r.restored, r.removed), (vec![a.clone()], vec![b.clone()]));

        assert_eq!(j.undo().unwrap().label, "first");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one");
        assert!(j.undo().is_none() && j.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_changed_since_is_left_alone_and_commands_are_counted() {
        let d = dir("since");
        let a = d.join("a.txt");
        std::fs::write(&a, "one").unwrap();
        let mut j = Journal::default();
        j.begin("edit");
        write(&mut j, &a, "two");
        j.command_ran();
        std::fs::write(&a, "the person's own edit").unwrap();
        let r = j.undo().unwrap();
        assert_eq!(r.skipped, vec![a.clone()]);
        assert_eq!(r.commands, 1);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "the person's own edit");
        let _ = std::fs::remove_dir_all(&d);
    }
}
