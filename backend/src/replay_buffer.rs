//! Shared, contiguous five-minute replay buffer. Only committed chunks are visible.
use crate::iopv::{Day, visit_parquet};
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
};
use quantstone_sdk::{DownloadOptions, QuantStoneClient};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::File,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const CLOSE: u32 = 54_000_000;
const SOURCES: [&str; 4] = [
    "zhongtai.cn.stock.l2_depth.sh",
    "zhongtai.cn.stock.l2_depth.sz",
    "zhongtai.cn.etf.l2_depth.sh",
    "zhongtai.cn.etf.l2_depth.sz",
];
struct CachedFile {
    path: PathBuf,
    _handle: File,
}
impl CachedFile {
    fn open(path: PathBuf) -> Result<Self, String> {
        let file = File::open(&path).map_err(|e| e.to_string())?;
        // Linux keeps unlinked files alive through their handles. No orphaned cache
        // files remain after a service restart, and each reader opens its own cursor.
        #[cfg(target_os = "linux")]
        let path = {
            use std::os::fd::AsRawFd;
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
            PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
        };
        Ok(Self {
            path,
            _handle: file,
        })
    }
}
#[cfg(not(target_os = "linux"))]
impl Drop for CachedFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
pub(crate) struct Chunk {
    pub start: u32,
    pub end: u32,
    files: HashMap<String, Result<Arc<CachedFile>, String>>,
}
#[cfg(test)]
impl Chunk {
    pub(crate) fn fixture(start: u32, end: u32, file: PathBuf) -> Self {
        let file = Arc::new(CachedFile::open(file).unwrap());
        Self {
            start,
            end,
            files: SOURCES
                .iter()
                .map(|s| (s.to_string(), Ok(file.clone())))
                .collect(),
        }
    }
}

struct Buffer {
    day: Option<Day>,
    chunks: Vec<Arc<Chunk>>,
    end: u32,
    running: bool,
    error: Option<String>,
    touched: Instant,
    demand: u32,
}
impl Default for Buffer {
    fn default() -> Self {
        Self {
            day: None,
            chunks: vec![],
            end: 0,
            running: false,
            error: None,
            touched: Instant::now(),
            demand: 34_200_000,
        }
    }
}
#[derive(Default)]
struct Slot {
    state: Mutex<Buffer>,
    changed: Condvar,
}
static CACHE: OnceLock<Mutex<HashMap<String, Arc<Slot>>>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(0);

fn next_end(start: u32) -> u32 {
    match start {
        0 => 34_500_000,
        41_400_000 => 47_100_000, // Include the lunchtime boundary, resume at 13:00.
        _ => (start + 300_000).min(CLOSE + 1),
    }
}
fn prefetch_end(time: u32) -> u32 {
    let elapsed = if time <= 41_400_000 {
        time.saturating_sub(34_200_000)
    } else {
        7_200_000 + time.saturating_sub(46_800_000)
    };
    let target = ((elapsed / 300_000 + 2) * 300_000).min(14_400_000);
    if target >= 14_400_000 {
        CLOSE + 1
    } else if target <= 7_200_000 {
        34_200_000 + target
    } else {
        46_800_000 + target - 7_200_000
    }
}
fn timestamp(date: &str, time: u32, sh: bool) -> String {
    if sh {
        let seconds = time.div_ceil(1000);
        format!(
            "{}{:02}{:02}{:02}",
            date.replace('-', ""),
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!(
            "{date}T{:02}:{:02}:{:02}.{:03}",
            time / 3_600_000,
            time / 60_000 % 60,
            time / 1000 % 60,
            time % 1000
        )
    }
}
pub(crate) fn missing(error: &str) -> bool {
    error.contains("暂无已发布")
        || error.contains("没有已发布")
        || error.contains("无已发布")
        || error.contains("没有可下载")
        || error.contains("没有匹配")
        || error.contains("no published")
}
fn download(base: &str, date: &str, start: u32, end: u32) -> Result<Chunk, String> {
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = SOURCES
            .iter()
            .map(|source| {
                scope.spawn(move || {
                    let path = std::env::temp_dir().join(format!(
                        "etf-buffer-{}-{}.parquet",
                        std::process::id(),
                        NEXT.fetch_add(1, Ordering::Relaxed)
                    ));
                    let result = QuantStoneClient::new(base).and_then(|client| {
                        client.download(
                            source,
                            &path,
                            &DownloadOptions::new()
                                .start(date)
                                .end(date)
                                .time_field(if source.ends_with(".sh") {
                                    "snapshot_time"
                                } else {
                                    "send_time"
                                })
                                .time_start(timestamp(date, start, source.ends_with(".sh")))
                                .time_end(timestamp(date, end, source.ends_with(".sh"))),
                        )
                    });
                    match result {
                        Ok(_) => ((*source).to_owned(), CachedFile::open(path).map(Arc::new)),
                        Err(e) => {
                            let _ = std::fs::remove_file(path);
                            ((*source).to_owned(), Err(e.to_string()))
                        }
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<HashMap<_, _>>()
    });
    let chunk = Chunk {
        start,
        end,
        files: results,
    };
    if let Some((source, Err(error))) = chunk
        .files
        .iter()
        .find(|(_, value)| value.as_ref().is_err_and(|e| !missing(e)))
    {
        return Err(format!("{source}: {error}"));
    }
    Ok(chunk)
}
fn request(base: &str, date: &str, time: u32) -> Result<Arc<Slot>, String> {
    if date.len() != 10
        || !date.bytes().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return Err("无效日期".into());
    }
    let slot = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(format!("{base}/{date}"))
        .or_default()
        .clone();
    let mut state = slot.state.lock().unwrap();
    state.demand = state.demand.max(time.min(CLOSE));
    // Errors remain visible for a short retry interval rather than launching duplicate downloads.
    let retry = state.error.is_none() || state.touched.elapsed() > Duration::from_secs(5);
    if retry {
        state.touched = Instant::now();
    }
    if !state.running && state.end < prefetch_end(state.demand) && retry {
        state.running = true;
        state.error = None;
        let slot = slot.clone();
        let base = base.to_owned();
        let date = date.to_owned();
        std::thread::spawn(move || {
            let result =
                crate::load_progress::track(&base, &date, "iopv", || -> Result<(), String> {
                    if slot.state.lock().unwrap().day.is_none() {
                        let day = Day::load(&base, &date)?;
                        slot.state.lock().unwrap().day = Some(day);
                    }
                    loop {
                        let (start, end) = {
                            let s = slot.state.lock().unwrap();
                            if s.end >= prefetch_end(s.demand)
                                || s.touched.elapsed() > Duration::from_secs(20)
                            {
                                break;
                            }
                            (
                                s.end,
                                next_end(s.end)
                                    .max(((s.demand / 300_000 + 1) * 300_000).min(CLOSE + 1)),
                            )
                        };
                        let chunk = Arc::new(download(&base, &date, start, end)?);
                        let mut s = slot.state.lock().unwrap();
                        s.day.as_mut().unwrap().append_chunk(&chunk)?;
                        s.end = chunk.end;
                        s.chunks.push(chunk);
                        slot.changed.notify_all();
                    }
                    Ok(())
                });
            let mut s = slot.state.lock().unwrap();
            s.running = false;
            if let Err(error) = result {
                s.error = Some(error);
                s.touched = Instant::now();
            }
            slot.changed.notify_all();
        });
    }
    drop(state);
    Ok(slot)
}
pub(crate) fn with_day<T>(
    base: &str,
    date: &str,
    time: u32,
    f: impl FnOnce(&Day) -> Result<T, String>,
) -> Result<T, String> {
    if time > CLOSE {
        return Err("回放时间超出交易时段".into());
    }
    let slot = request(base, date, time)?;
    let mut state = slot.state.lock().unwrap();
    while state.end <= time {
        if let Some(error) = &state.error {
            return Err(error.clone());
        }
        // Keep an explicit seek request alive until its contiguous history is complete.
        state.touched = Instant::now();
        state = slot
            .changed
            .wait_timeout(state, Duration::from_secs(5))
            .unwrap()
            .0;
        if !state.running && state.end <= time {
            return Err("行情缓冲已暂停，请重试".into());
        }
    }
    f(state.day.as_ref().unwrap())
}
pub(crate) fn chunks(base: &str, date: &str, time: u32) -> Result<Vec<Arc<Chunk>>, String> {
    with_day(base, date, time, |_| Ok(()))?;
    let slot = request(base, date, time)?;
    let state = slot.state.lock().unwrap();
    // Never hand execution future chunks beyond the requested five-minute window.
    Ok(state
        .chunks
        .iter()
        .take_while(|c| c.start <= time)
        .cloned()
        .collect())
}
pub(crate) fn visit_chunk(
    chunk: &Chunk,
    dataset: &str,
    fields: &[&str],
    consume: impl FnMut(Value),
) -> Result<(), String> {
    let path = chunk
        .files
        .get(dataset)
        .ok_or("未知行情数据集")?
        .as_ref()
        .map_err(Clone::clone)?;
    visit_parquet(
        File::open(&path.path).map_err(|e| e.to_string())?,
        fields,
        consume,
    )
}
pub(crate) fn visit_symbol(
    chunk: &Chunk,
    dataset: &str,
    fields: &[&str],
    symbol: &str,
    consume: impl FnMut(Value),
) -> Result<(), String> {
    let path = chunk
        .files
        .get(dataset)
        .ok_or("未知行情数据集")?
        .as_ref()
        .map_err(Clone::clone)?;
    crate::iopv::visit_parquet_symbol(
        File::open(&path.path).map_err(|e| e.to_string())?,
        fields,
        Some(symbol),
        consume,
    )
}
pub async fn query(
    State(base): State<String>,
    Query(params): Query<HashMap<String, String>>,
) -> crate::ApiResult {
    let date = params.get("date").cloned().unwrap_or_default();
    let result=tokio::task::spawn_blocking(move || {
        let slot=request(&base,&date,params.get("time").and_then(|t|t.parse().ok()).unwrap_or(34_200_000))?; let state=slot.state.lock().unwrap();
        Ok::<_,String>(json!({"date":date,"buffered_until":state.end.checked_sub(1),"complete":state.end>CLOSE,"loading":state.running,"error":state.error}))
    }).await.map_err(|e|(StatusCode::INTERNAL_SERVER_ERROR,Json(json!({"error":e.to_string()}))))?;
    result
        .map(Json)
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error":e}))))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_are_contiguous_and_include_close() {
        assert_eq!(prefetch_end(34_200_000), 34_800_000);
        assert_eq!(prefetch_end(41_100_000), 47_100_000);
        assert_eq!(prefetch_end(CLOSE), CLOSE + 1);
        let mut start = 0;
        let mut ends = vec![];
        while start <= CLOSE {
            let end = next_end(start);
            assert!(end > start);
            ends.push(end);
            start = end;
        }
        assert_eq!(ends[0], 34_500_000);
        assert!(ends.contains(&41_400_000));
        assert!(ends.contains(&47_100_000));
        assert_eq!(ends.last(), Some(&(CLOSE + 1)));
        assert_eq!(timestamp("2025-11-13", 34_200_000, true), "20251113093000");
        assert_eq!(
            timestamp("2025-11-13", CLOSE + 1, false),
            "2025-11-13T15:00:00.001"
        );
    }
}
