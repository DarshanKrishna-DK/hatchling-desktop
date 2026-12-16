//! The job queue: actions run here, off the main thread, a few at a time.
//!
//! Workers are plain threads at lowered priority, at most half the cores (and never more than
//! four), started the first time something is fed. Each job can be cancelled; progress is
//! sent out at most about twelve times a second so the mascot window stays smooth.

use super::{Ctx, Fail, Outcome, Report, file_name, images, native};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::{Duration, Instant};

/// More waiting jobs than this are refused.
const MAX_QUEUED: usize = 24;
const PROGRESS_EVERY: Duration = Duration::from_millis(80);

pub struct Request {
    pub action: String,
    pub paths: Vec<PathBuf>,
    pub options: Value,
    /// Where outputs go. `None` means next to each input.
    pub out_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputInfo {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    /// A small picture of the output as a data URL, when one can be made quickly.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
}

/// What a job tells the window. Sent as `feed://progress`, `feed://done` and `feed://failed`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", untagged)]
pub enum Event {
    #[serde(rename_all = "camelCase")]
    Progress { job_id: u64, fraction: f32, note: String },
    #[serde(rename_all = "camelCase")]
    Done {
        job_id: u64,
        action: String,
        outputs: Vec<OutputInfo>,
        #[serde(skip_serializing_if = "Option::is_none")]
        saved_bytes: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        saved_percent: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        report: Option<Report>,
        /// How long the work took, in milliseconds.
        took_ms: u64,
    },
    #[serde(rename_all = "camelCase")]
    Failed { job_id: u64, message: String, cancelled: bool },
}

impl Event {
    pub fn name(&self) -> &'static str {
        match self {
            Event::Progress { .. } => "feed://progress",
            Event::Done { .. } => "feed://done",
            Event::Failed { .. } => "feed://failed",
        }
    }
}

struct Job {
    id: u64,
    request: Request,
    cancel: Arc<AtomicBool>,
}

type Emit = Box<dyn Fn(Event) + Send + Sync>;
type OnText = Box<dyn Fn(&str) + Send + Sync>;

struct Inner {
    queue: Mutex<VecDeque<Job>>,
    ready: Condvar,
    cancels: Mutex<HashMap<u64, Arc<AtomicBool>>>,
    next_id: AtomicU64,
    workers: usize,
    start: Once,
    emit: Emit,
    /// Called with the text of a text answer (to put it on the clipboard).
    on_text: OnText,
}

#[derive(Clone)]
pub struct Jobs(Arc<Inner>);

/// Half the cores, at least one, at most four.
pub fn worker_count() -> usize {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    (cores / 2).clamp(1, 4)
}

impl Jobs {
    pub fn new(workers: usize, emit: impl Fn(Event) + Send + Sync + 'static, on_text: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Jobs(Arc::new(Inner {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            cancels: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            workers: workers.max(1),
            start: Once::new(),
            emit: Box::new(emit),
            on_text: Box::new(on_text),
        }))
    }

    /// Queue a job. Returns its id, or a message if too much is waiting already.
    pub fn submit(&self, request: Request) -> Result<u64, String> {
        let inner = &self.0;
        inner.start.call_once(|| {
            for n in 0..inner.workers {
                let inner = inner.clone();
                let _ = std::thread::Builder::new().name(format!("feed-{n}")).spawn(move || worker(inner));
            }
        });
        let id = inner.next_id.fetch_add(1, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut queue = inner.queue.lock().unwrap();
            if queue.len() >= MAX_QUEUED {
                return Err("I am still busy. Try again in a moment.".into());
            }
            inner.cancels.lock().unwrap().insert(id, cancel.clone());
            queue.push_back(Job { id, request, cancel });
        }
        inner.ready.notify_one();
        Ok(id)
    }

    /// Ask a job to stop. It ends with a `Failed` event that says it was cancelled.
    pub fn cancel(&self, id: u64) -> bool {
        match self.0.cancels.lock().unwrap().get(&id) {
            Some(flag) => {
                flag.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// Jobs waiting or running.
    #[cfg(test)]
    pub fn active(&self) -> usize {
        self.0.cancels.lock().unwrap().len()
    }
}

fn worker(inner: Arc<Inner>) {
    native::lower_thread_priority();
    native::init_worker_thread();
    loop {
        let job = {
            let mut queue = inner.queue.lock().unwrap();
            loop {
                match queue.pop_front() {
                    Some(job) => break job,
                    None => queue = inner.ready.wait(queue).unwrap(),
                }
            }
        };
        let event = run_job(&inner, &job);
        inner.cancels.lock().unwrap().remove(&job.id);
        (inner.emit)(event);
    }
}

fn run_job(inner: &Inner, job: &Job) -> Event {
    let id = job.id;
    let started = Instant::now();
    // (last time sent, last fraction sent)
    let last = Mutex::new((Instant::now() - PROGRESS_EVERY, -1.0f32));
    let progress = |fraction: f32, note: &str| {
        let mut last = last.lock().unwrap();
        if last.0.elapsed() < PROGRESS_EVERY && fraction < 1.0 {
            return;
        }
        // Never run backwards, whatever an action reports.
        let fraction = fraction.max(last.1);
        *last = (Instant::now(), fraction);
        (inner.emit)(Event::Progress { job_id: id, fraction, note: note.to_string() });
    };
    let request = &job.request;
    let ctx = Ctx { cancel: &job.cancel, progress: &progress, out_dir: request.out_dir.as_deref() };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| super::run(&request.action, &request.paths, &request.options, &ctx)));
    match result {
        Ok(Ok(outcome)) => done_event(inner, id, &request.action, outcome, started.elapsed()),
        Ok(Err(Fail::Cancelled)) => Event::Failed { job_id: id, message: "Stopped.".into(), cancelled: true },
        Ok(Err(Fail::Msg(message))) => Event::Failed { job_id: id, message, cancelled: false },
        Err(_) => Event::Failed { job_id: id, message: "Something went wrong with that file.".into(), cancelled: false },
    }
}

fn done_event(inner: &Inner, job_id: u64, action: &str, outcome: Outcome, took: Duration) -> Event {
    if let Some(text) = outcome.text.as_ref().filter(|_| !outcome.quiet) {
        (inner.on_text)(text);
    }
    let outputs: Vec<OutputInfo> = outcome
        .outputs
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let md = std::fs::metadata(path).ok();
            let is_dir = md.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            // Only the first output is shown on the card, so only it gets a picture.
            let thumb = if i == 0 && !is_dir { images::thumb(path, 120).or_else(|| native::pdf_thumb(path, 120)) } else { None };
            OutputInfo { path: path.display().to_string(), name: file_name(path), size: md.map(|m| if is_dir { 0 } else { m.len() }).unwrap_or(0), is_dir, thumb }
        })
        .collect();
    let (saved_bytes, saved_percent) = match outcome.saved {
        Some((before, after)) if after < before && before > 0 => (Some(before - after), Some((((before - after) as f64 / before as f64) * 100.0).round() as u32)),
        _ => (None, None),
    };
    // Long texts are on the clipboard in full; the card only needs the start.
    let text = outcome.text.map(|t| if t.chars().count() > 600 { t.chars().take(600).collect::<String>() + "…" } else { t });
    Event::Done { job_id, action: action.to_string(), outputs, saved_bytes, saved_percent, note: outcome.note, text, report: outcome.report, took_ms: took.as_millis() as u64 }
}

#[cfg(test)]
mod tests {
    use super::super::testing::TempDir;
    use super::*;
    use serde_json::json;
    use std::sync::mpsc;

    fn pool(workers: usize) -> (Jobs, mpsc::Receiver<Event>, Arc<Mutex<Vec<String>>>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let texts = Arc::new(Mutex::new(Vec::new()));
        let t2 = texts.clone();
        let jobs = Jobs::new(
            workers,
            move |e| {
                let _ = tx.lock().unwrap().send(e);
            },
            move |t| t2.lock().unwrap().push(t.to_string()),
        );
        (jobs, rx, texts)
    }

    fn wait_end(rx: &mpsc::Receiver<Event>, id: u64) -> Event {
        loop {
            let e = rx.recv_timeout(Duration::from_secs(30)).expect("the job ends");
            match &e {
                Event::Done { job_id, .. } | Event::Failed { job_id, .. } if *job_id == id => return e,
                _ => {}
            }
        }
    }

    #[test]
    fn a_job_reports_progress_then_done() {
        let dir = TempDir::new("jobs");
        let f = dir.path("a.txt");
        std::fs::write(&f, "hello ".repeat(5000)).unwrap();
        let (jobs, rx, texts) = pool(2);
        let id = jobs.submit(Request { action: "any.zip".into(), paths: vec![f.clone()], options: json!({}), out_dir: None }).unwrap();
        let mut saw_progress = false;
        let done = loop {
            match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
                Event::Progress { job_id, fraction, .. } => {
                    assert_eq!(job_id, id);
                    assert!((0.0..=1.0).contains(&fraction));
                    saw_progress = true;
                }
                e => break e,
            }
        };
        assert!(saw_progress);
        let Event::Done { outputs, saved_percent, note, .. } = done else { panic!("{done:?}") };
        assert_eq!(outputs[0].name, "a.zip");
        assert!(!outputs[0].is_dir && outputs[0].size > 0);
        assert!(saved_percent.unwrap() > 90);
        assert_eq!(note.as_deref(), Some("1 file inside"));
        assert_eq!(jobs.active(), 0);

        // A text answer goes to the clipboard hook, and failures carry a plain message.
        let id = jobs.submit(Request { action: "any.checksum".into(), paths: vec![f], options: json!({}), out_dir: None }).unwrap();
        let Event::Done { text, outputs, .. } = wait_end(&rx, id) else { panic!() };
        assert_eq!(text.as_ref().unwrap().len(), 64);
        assert!(outputs.is_empty());
        assert_eq!(texts.lock().unwrap().as_slice(), [text.unwrap()]);
        let id = jobs.submit(Request { action: "pdf.split".into(), paths: vec![dir.path("gone.pdf")], options: json!({}), out_dir: None }).unwrap();
        let Event::Failed { message, cancelled, .. } = wait_end(&rx, id) else { panic!() };
        assert_eq!(message, "I cannot find that file any more.");
        assert!(!cancelled);
    }

    #[test]
    fn outputs_can_go_to_a_chosen_folder() {
        let dir = TempDir::new("jobs-out");
        let f = dir.path("a.txt");
        std::fs::write(&f, "hello").unwrap();
        let out = dir.path("results");
        std::fs::create_dir_all(&out).unwrap();
        let (jobs, rx, _) = pool(1);
        let id = jobs.submit(Request { action: "any.zip".into(), paths: vec![f], options: json!({}), out_dir: Some(out.clone()) }).unwrap();
        let Event::Done { outputs, .. } = wait_end(&rx, id) else { panic!() };
        assert_eq!(PathBuf::from(&outputs[0].path), out.join("a.zip"));
    }

    #[test]
    fn a_running_job_can_be_cancelled() {
        let dir = TempDir::new("jobs-cancel");
        // Big enough that hashing takes a moment, so the cancel lands while it runs.
        let big = dir.path("big.bin");
        {
            use std::io::Write;
            let mut f = std::io::BufWriter::new(std::fs::File::create(&big).unwrap());
            let block = vec![0x5Au8; 1024 * 1024];
            for _ in 0..192 {
                f.write_all(&block).unwrap();
            }
        }
        let (jobs, rx, texts) = pool(1);
        let id = jobs.submit(Request { action: "any.checksum".into(), paths: vec![big.clone()], options: json!({}), out_dir: None }).unwrap();
        // A second job waits behind it and is cancelled before it starts.
        let waiting = jobs.submit(Request { action: "any.zip".into(), paths: vec![big], options: json!({}), out_dir: None }).unwrap();
        loop {
            if let Event::Progress { job_id, .. } = rx.recv_timeout(Duration::from_secs(30)).unwrap() {
                if job_id == id {
                    break;
                }
            }
        }
        assert!(jobs.cancel(id));
        assert!(jobs.cancel(waiting));
        let Event::Failed { cancelled, .. } = wait_end(&rx, id) else { panic!("the first job was cancelled") };
        assert!(cancelled);
        let Event::Failed { cancelled, .. } = wait_end(&rx, waiting) else { panic!("the waiting job was cancelled") };
        assert!(cancelled);
        assert!(texts.lock().unwrap().is_empty());
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1, "no half written zip is left");
        assert!(!jobs.cancel(id), "a finished job is gone");
    }

    #[test]
    fn events_serialise_for_the_window() {
        let e = Event::Progress { job_id: 3, fraction: 0.5, note: "Page 1 of 2".into() };
        assert_eq!(e.name(), "feed://progress");
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "jobId": 3, "fraction": 0.5, "note": "Page 1 of 2" }));
        let e = Event::Failed { job_id: 4, message: "No.".into(), cancelled: false };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "jobId": 4, "message": "No.", "cancelled": false }));
        assert!((1..=4).contains(&worker_count()));
    }
}
