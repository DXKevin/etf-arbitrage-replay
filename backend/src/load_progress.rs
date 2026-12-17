use axum::{
    Json,
    extract::{Query, State},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

#[derive(Default)]
struct Registry {
    jobs: HashMap<String, Arc<Mutex<Job>>>,
    history: HashMap<String, f64>,
}
struct Job {
    date: String,
    kind: String,
    started: Instant,
    phase_started: Instant,
    phase: String,
    completed: u64,
    total: u64,
    status: &'static str,
    expected: Option<f64>,
    elapsed: Option<f64>,
}
static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
thread_local! { static ACTIVE: RefCell<Option<Arc<Mutex<Job>>>> = const { RefCell::new(None) }; }

pub fn track<T>(
    base: &str,
    date: &str,
    kind: &str,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let history_key = format!("{base}/{kind}");
    let now = Instant::now();
    let job = {
        let mut registry = REGISTRY.get_or_init(Default::default).lock().unwrap();
        let job = Arc::new(Mutex::new(Job {
            date: date.into(),
            kind: kind.into(),
            started: now,
            phase_started: now,
            phase: "准备数据".into(),
            completed: 0,
            total: 0,
            status: "loading",
            expected: registry.history.get(&history_key).copied(),
            elapsed: None,
        }));
        registry
            .jobs
            .insert(format!("{base}/{date}/{kind}"), job.clone());
        job
    };
    let previous = ACTIVE.with(|active| active.replace(Some(job.clone())));
    let result = work();
    ACTIVE.with(|active| active.replace(previous));
    let elapsed = {
        let mut job = job.lock().unwrap();
        job.status = if result.is_ok() { "complete" } else { "error" };
        let elapsed = job.started.elapsed().as_secs_f64();
        job.elapsed = Some(elapsed);
        elapsed
    };
    if result.is_ok() {
        let mut registry = REGISTRY.get().unwrap().lock().unwrap();
        registry
            .history
            .entry(history_key)
            .and_modify(|old| *old = *old * 0.5 + elapsed * 0.5)
            .or_insert(elapsed);
    }
    result
}
pub fn phase(name: impl Into<String>, total: u64) {
    ACTIVE.with(|active| {
        if let Some(job) = active.borrow().as_ref() {
            let mut job = job.lock().unwrap();
            job.phase = name.into();
            job.phase_started = Instant::now();
            job.total = total;
            job.completed = 0;
        }
    });
}
pub fn advance(rows: u64) {
    ACTIVE.with(|active| {
        if let Some(job) = active.borrow().as_ref() {
            let mut job = job.lock().unwrap();
            job.completed = (job.completed + rows).min(job.total);
        }
    });
}
fn view(job: &Job) -> Value {
    let elapsed = job
        .elapsed
        .unwrap_or_else(|| job.started.elapsed().as_secs_f64());
    let phase_elapsed = job.phase_started.elapsed().as_secs_f64();
    let phase_remaining = if job.status == "loading"
        && job.completed > 0
        && job.completed < job.total
        && phase_elapsed >= 0.5
    {
        Some(phase_elapsed / job.completed as f64 * (job.total - job.completed) as f64)
    } else {
        None
    };
    let remaining = if job.status == "loading" {
        job.expected
            .filter(|v| *v > elapsed)
            .map(|v| v - elapsed)
            .map(|v| v.max(phase_remaining.unwrap_or(0.)))
    } else {
        None
    };
    json!({"date":job.date,"kind":job.kind,"status":job.status,"phase":job.phase,
        "completed":job.completed,"total":job.total,"phase_percent":if job.total > 0 {Some(job.completed as f64 / job.total as f64 * 100.)}else{None},
        "elapsed_seconds":elapsed.round(),"remaining_seconds":remaining.map(|v|v.ceil()),"phase_remaining_seconds":phase_remaining.map(|v|v.ceil())})
}
pub async fn query(
    State(base): State<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Json<Value> {
    let date = params.get("date").map(String::as_str).unwrap_or("");
    let kind = params.get("kind").map(String::as_str).unwrap_or("iopv");
    let job = REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .jobs
        .get(&format!("{base}/{date}/{kind}"))
        .cloned();
    Json(
        job.map(|job| view(&job.lock().unwrap()))
            .unwrap_or_else(|| json!({"status":"idle","date":date,"kind":kind})),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn estimates_distinguish_whole_load_from_phase_and_expire() {
        let now = Instant::now();
        let mut job = Job {
            date: "test".into(),
            kind: "iopv".into(),
            started: now - std::time::Duration::from_secs(10),
            phase_started: now - std::time::Duration::from_secs(5),
            phase: "解析".into(),
            completed: 20,
            total: 100,
            status: "loading",
            expected: Some(50.),
            elapsed: None,
        };
        let data = view(&job);
        assert_eq!(data["phase_percent"], 20.);
        assert!(data["phase_remaining_seconds"].as_f64().unwrap() >= 20.);
        assert!(data["remaining_seconds"].as_f64().unwrap() <= 40.);
        job.expected = Some(1.);
        assert!(view(&job)["remaining_seconds"].is_null());
        job.status = "complete";
        assert!(view(&job)["phase_remaining_seconds"].is_null());
    }
    #[test]
    fn progress_is_actual_and_history_excludes_errors() {
        track("test-progress", "one", "iopv", || {
            phase("解析", 100);
            advance(25);
            ACTIVE.with(|active| {
                let job = active.borrow();
                let job = job.as_ref().unwrap().lock().unwrap();
                let v = view(&job);
                assert_eq!(v["phase_percent"], 25.);
                assert!(v["remaining_seconds"].is_null());
            });
            Ok(())
        })
        .unwrap();
        let _ = track::<()>("test-progress", "two", "iopv", || Err("failed".into()));
        let registry = REGISTRY.get().unwrap().lock().unwrap();
        assert!(registry.history.contains_key("test-progress/iopv"));
        assert_eq!(
            view(&registry.jobs["test-progress/two/iopv"].lock().unwrap())["status"],
            "error"
        );
    }
}
