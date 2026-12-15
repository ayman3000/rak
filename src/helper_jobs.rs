//! Background helpers: delegate's helpers that keep working after the reply
//! that started them ends, so the person can go on talking to rak (from
//! Naseem's BackgroundJobCenter). Shared by `delegate`, which starts and
//! ends them, and the chat, which reports them. Apart from `Ctx::jobs`, the
//! servers run_shell started.

use crate::interrupt::Stop;
use crate::provider::Usage;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub enum JobOutcome {
    Answered(String),
    Failed(String),
    Stopped,
}

#[derive(Clone, Debug)]
pub struct Ended {
    pub outcome: JobOutcome,
    pub usage: Usage,
    pub tool_calls: usize,
    pub summary: String,
}

/// One job as /helpers shows it.
#[derive(Clone, Debug)]
pub struct JobView {
    pub number: usize,
    pub label: String,
    pub seconds: u64,
    pub tool_calls: usize,
    pub last_step: String,
    /// "done", "failed" or "stopped" once it ended.
    pub ended: Option<&'static str>,
    pub delivered: bool,
}

struct Job {
    number: usize,
    label: String,
    started: Instant,
    stop: Stop,
    tool_calls: usize,
    last_step: String,
    end: Option<Ended>,
    delivered: bool,
}

#[derive(Default)]
struct State {
    next: usize,
    jobs: Vec<Job>,
}

#[derive(Clone, Default)]
pub struct HelperJobs(Arc<Mutex<State>>);

impl HelperJobs {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new job, numbered from 1 in this chat; refused at `limit` running.
    pub fn add(&self, label: &str, stop: Stop, limit: usize) -> Result<usize, String> {
        let mut st = self.lock();
        let running = st.jobs.iter().filter(|j| j.end.is_none()).count();
        if running >= limit.max(1) {
            let (n, verb) = if running == 1 { ("1 helper".to_string(), "is") } else { (format!("{running} helpers"), "are") };
            return Err(format!(
                "{n} {verb} already running in the background (the most at once for this model). Run this one in the \
                 foreground, or start it when one has finished."
            ));
        }
        st.next += 1;
        let number = st.next;
        st.jobs.push(Job {
            number,
            label: label.to_string(),
            started: Instant::now(),
            stop,
            tool_calls: 0,
            last_step: String::new(),
            end: None,
            delivered: false,
        });
        Ok(number)
    }

    pub fn step(&self, number: usize, text: &str) {
        if let Some(job) = self.lock().jobs.iter_mut().find(|j| j.number == number) {
            job.tool_calls += 1;
            job.last_step = text.to_string();
        }
    }

    pub fn finish(&self, number: usize, ended: Ended) {
        if let Some(job) = self.lock().jobs.iter_mut().find(|j| j.number == number) {
            job.end = Some(ended);
        }
    }

    pub fn running(&self) -> Vec<(usize, String)> {
        self.lock().jobs.iter().filter(|j| j.end.is_none()).map(|j| (j.number, j.label.clone())).collect()
    }

    pub fn running_count(&self) -> usize {
        self.lock().jobs.iter().filter(|j| j.end.is_none()).count()
    }

    /// Ended and not yet reported.
    pub fn ended_waiting(&self) -> usize {
        self.lock().jobs.iter().filter(|j| j.end.is_some() && !j.delivered).count()
    }

    /// What ended since last time, to report; each job once.
    pub fn take_ended(&self) -> Vec<(usize, String, Ended)> {
        let mut st = self.lock();
        st.jobs
            .iter_mut()
            .filter(|j| !j.delivered)
            .filter_map(|j| {
                let ended = j.end.clone()?;
                j.delivered = true;
                Some((j.number, j.label.clone(), ended))
            })
            .collect()
    }

    /// False when there is no running job with that number.
    pub fn stop(&self, number: usize) -> bool {
        match self.lock().jobs.iter().find(|j| j.number == number && j.end.is_none()) {
            Some(job) => {
                job.stop.request();
                true
            }
            None => false,
        }
    }

    pub fn stop_all(&self) {
        for job in self.lock().jobs.iter().filter(|j| j.end.is_none()) {
            job.stop.request();
        }
    }

    pub fn snapshot(&self) -> Vec<JobView> {
        self.lock()
            .jobs
            .iter()
            .map(|j| JobView {
                number: j.number,
                label: j.label.clone(),
                seconds: j.started.elapsed().as_secs(),
                tool_calls: j.tool_calls,
                last_step: j.last_step.clone(),
                ended: j.end.as_ref().map(|e| match e.outcome {
                    JobOutcome::Answered(_) => "done",
                    JobOutcome::Failed(_) => "failed",
                    JobOutcome::Stopped => "stopped",
                }),
                delivered: j.delivered,
            })
            .collect()
    }
}

/// Pure — unit-tested. What the model receives when jobs end.
pub fn delivery_text(ended: &[(usize, String, Ended)], still_running: &[(usize, String)]) -> String {
    let blocks: Vec<String> = ended
        .iter()
        .map(|(n, label, e)| match &e.outcome {
            JobOutcome::Answered(answer) => format!("Background helper {n} (\"{label}\") finished. Its answer:\n\n{answer}"),
            JobOutcome::Failed(why) => format!("Background helper {n} (\"{label}\") failed: {why}"),
            JobOutcome::Stopped => format!("Background helper {n} (\"{label}\") was stopped by the person before it finished."),
        })
        .collect();
    let mut text = blocks.join("\n\n---\n\n");
    text.push_str(
        "\n\n(This message is from rak, not typed by the person. Tell them briefly what came back and anything they \
         need to decide. Don't redo the work.)",
    );
    if !still_running.is_empty() {
        text.push('\n');
        text.push_str(&running_note(still_running));
    }
    text
}

/// Pure — unit-tested. Added to a request while jobs run.
pub fn running_note(running: &[(usize, String)]) -> String {
    let list: Vec<String> = running.iter().map(|(n, label)| format!("{n} \"{label}\"")).collect();
    format!("(Background helpers still running: {}. Their answers arrive on their own; don't wait for them.)", list.join(", "))
}

/// Pure — unit-tested. The line the person sees when a job ended.
pub fn finished_line(number: usize, label: &str, ended: &Ended) -> String {
    let word = match ended.outcome {
        JobOutcome::Answered(_) => "finished",
        JobOutcome::Failed(_) => "failed",
        JobOutcome::Stopped => "stopped",
    };
    let calls = if ended.tool_calls == 1 { "1 tool call".to_string() } else { format!("{} tool calls", ended.tool_calls) };
    format!("● helper {number} {word}: {label} · {calls} · {} tokens", short_count(ended.usage.input + ended.usage.output))
}

/// Pure — unit-tested. The request's title: what logs and the next-request
/// guess see in place of the person's words.
pub fn delivery_title(ended: &[(usize, String, Ended)]) -> String {
    match ended {
        [(n, label, e)] => {
            let word = match e.outcome {
                JobOutcome::Answered(_) => "finished",
                JobOutcome::Failed(_) => "failed",
                JobOutcome::Stopped => "stopped",
            };
            format!("Background helper {n} {word}: {label}")
        }
        _ => format!("{} background helpers ended", ended.len()),
    }
}

/// 41200 → "41k"; below 1000 as is.
fn short_count(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{}k", (n + 500) / 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answered(text: &str) -> Ended {
        Ended {
            outcome: JobOutcome::Answered(text.into()),
            usage: Usage { input: 40_000, output: 1_200, ..Default::default() },
            tool_calls: 9,
            summary: "done".into(),
        }
    }

    #[test]
    fn jobs_are_numbered_and_limited() {
        let jobs = HelperJobs::default();
        assert_eq!(jobs.add("a", Stop::new(), 2), Ok(1));
        assert_eq!(jobs.add("b", Stop::new(), 2), Ok(2));
        let refused = jobs.add("c", Stop::new(), 2).unwrap_err();
        assert!(refused.starts_with("2 helpers are already running in the background"), "{refused}");
        jobs.finish(1, answered("x"));
        assert_eq!(jobs.add("c", Stop::new(), 2), Ok(3), "an ended job frees its place");
        assert_eq!(
            jobs.add("d", Stop::new(), 1).unwrap_err().split('.').next().unwrap(),
            "2 helpers are already running in the background (the most at once for this model)"
        );
    }

    #[test]
    fn an_ended_job_is_taken_once() {
        let jobs = HelperJobs::default();
        jobs.add("a", Stop::new(), 3).unwrap();
        jobs.add("b", Stop::new(), 3).unwrap();
        jobs.finish(2, answered("found"));
        assert_eq!(jobs.ended_waiting(), 1);
        assert_eq!(jobs.running(), vec![(1, "a".to_string())]);
        let taken = jobs.take_ended();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].0, 2);
        assert!(jobs.take_ended().is_empty());
        assert_eq!(jobs.ended_waiting(), 0);
        assert!(jobs.snapshot().iter().any(|v| v.number == 2 && v.delivered));
    }

    #[test]
    fn stopping_one_job_leaves_the_others() {
        let jobs = HelperJobs::default();
        let (a, b) = (Stop::new(), Stop::new());
        jobs.add("a", a.clone(), 3).unwrap();
        jobs.add("b", b.clone(), 3).unwrap();
        assert!(jobs.stop(1));
        assert!(a.requested() && !b.requested());
        assert!(!jobs.stop(9));
        jobs.stop_all();
        assert!(b.requested());
    }

    #[test]
    fn steps_are_counted() {
        let jobs = HelperJobs::default();
        jobs.add("a", Stop::new(), 3).unwrap();
        jobs.step(1, "read_file docs/usage.md");
        jobs.step(1, "list_dir docs");
        let view = &jobs.snapshot()[0];
        assert_eq!((view.tool_calls, view.last_step.as_str()), (2, "list_dir docs"));
    }

    #[test]
    fn the_model_is_told_what_came_back() {
        let ended = vec![
            (1, "check links".to_string(), answered("3 dead links")),
            (
                2,
                "map auth".to_string(),
                Ended {
                    outcome: JobOutcome::Failed("the server answered 500".into()),
                    usage: Usage::default(),
                    tool_calls: 0,
                    summary: "failed".into(),
                },
            ),
            (
                4,
                "old".to_string(),
                Ended { outcome: JobOutcome::Stopped, usage: Usage::default(), tool_calls: 0, summary: "stopped".into() },
            ),
        ];
        let text = delivery_text(&ended, &[(3, "scan tests".to_string())]);
        assert_eq!(text, "Background helper 1 (\"check links\") finished. Its answer:\n\n3 dead links\n\n---\n\n\
Background helper 2 (\"map auth\") failed: the server answered 500\n\n---\n\n\
Background helper 4 (\"old\") was stopped by the person before it finished.\n\n\
(This message is from rak, not typed by the person. Tell them briefly what came back and anything they need to decide. Don't redo the work.)\n\
(Background helpers still running: 3 \"scan tests\". Their answers arrive on their own; don't wait for them.)");
        assert!(!delivery_text(&ended[..1], &[]).contains("still running"));
    }

    #[test]
    fn lines_for_the_person() {
        assert_eq!(finished_line(1, "check links", &answered("x")), "● helper 1 finished: check links · 9 tool calls · 41k tokens");
        let failed = Ended { outcome: JobOutcome::Failed("x".into()), usage: Usage::default(), tool_calls: 1, summary: "failed".into() };
        assert_eq!(finished_line(2, "map", &failed), "● helper 2 failed: map · 1 tool call · 0 tokens");
        let one = vec![(1, "check links".to_string(), answered("x"))];
        assert_eq!(delivery_title(&one), "Background helper 1 finished: check links");
        let two = vec![one[0].clone(), (2, "map".to_string(), failed)];
        assert_eq!(delivery_title(&two), "2 background helpers ended");
    }
}
