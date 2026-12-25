//! 폴더 하나의 바로 아래 항목별 용량을 잰다(폴더 용량 그래프). 별도 스레드에서 돌고, 잰 것부터 내놓는다.
//!
//! 심볼릭 링크·정션은 따라가지 않는다.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    /// false 면 「이 폴더에 바로 든 파일」을 모은 줄이다.
    pub is_dir: bool,
    pub size: u64,
    pub files: u64,
    /// 안에 든 파일 가운데 가장 나중에 바뀐 것의 시각 — 오래 손대지 않은 폴더를 알아보는 데 쓴다.
    pub newest: Option<std::time::SystemTime>,
}

#[derive(Default)]
pub struct SizeShared {
    pub cancel: AtomicBool,
    pub done: AtomicBool,
    /// 아직 재는 중인 하위 폴더 수.
    pub pending: AtomicUsize,
    pub entries: Mutex<Vec<Entry>>,
}

pub fn start(dir: PathBuf) -> Arc<SizeShared> {
    let shared = Arc::new(SizeShared::default());
    let sh = shared.clone();
    std::thread::spawn(move || {
        let mut subdirs = Vec::new();
        let (mut fsize, mut fcount, mut fnew) = (0u64, 0u64, 0u64);
        if let Ok(rd) = fs::read_dir(crate::clean::verbatim(&dir)) {
            for e in rd.flatten() {
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_dir() {
                    subdirs.push(dir.join(e.file_name()));
                } else if ft.is_file() {
                    if let Ok(md) = e.metadata() {
                        fsize += md.len();
                        fnew = fnew.max(secs(md.modified().ok()));
                    }
                    fcount += 1;
                }
            }
        }
        if fcount > 0 {
            sh.entries.lock().unwrap().push(Entry {
                name: "(이 폴더에 바로 든 파일)".into(),
                path: dir.clone(),
                is_dir: false,
                size: fsize,
                files: fcount,
                newest: time(fnew),
            });
        }
        sh.pending.store(subdirs.len(), Ordering::Relaxed);

        // 폴더 단위로 나눠 잰다 — 큰 폴더 하나(예: Users)도 여러 스레드가 같이 잰다.
        // 맨 위 하위 폴더마다 (크기, 파일 수, 아직 남은 일감 수)를 두고, 남은 일감이 0 이 되면 그 폴더가 끝난 것이다.
        let tops: Vec<(std::sync::atomic::AtomicU64, std::sync::atomic::AtomicU64, AtomicUsize, std::sync::atomic::AtomicU64)> = subdirs.iter().map(|_| Default::default()).collect();
        for t in &tops {
            t.2.store(1, Ordering::Relaxed);
        }
        let seed: Vec<(PathBuf, usize)> = subdirs.iter().cloned().enumerate().map(|(i, p)| (p, i)).collect();
        crate::pool::run(seed, crate::pool::threads(&dir), &sh.cancel, |(path, top)| {
            let (mut size, mut files, mut newest) = (0u64, 0u64, 0u64);
            let mut more = Vec::new();
            if let Ok(rd) = fs::read_dir(crate::clean::verbatim(&path)) {
                for e in rd.flatten() {
                    let Ok(ft) = e.file_type() else { continue };
                    if ft.is_symlink() {
                        continue;
                    }
                    if ft.is_dir() {
                        more.push((path.join(e.file_name()), top));
                    } else if ft.is_file() {
                        if let Ok(md) = e.metadata() {
                            size += md.len();
                            newest = newest.max(secs(md.modified().ok()));
                        }
                        files += 1;
                    }
                }
            }
            let t = &tops[top];
            t.0.fetch_add(size, Ordering::Relaxed);
            t.1.fetch_add(files, Ordering::Relaxed);
            t.3.fetch_max(newest, Ordering::Relaxed);
            // 새 일감을 먼저 더하고 내 몫을 뺀다 — 중간에 0 으로 보이지 않게.
            t.2.fetch_add(more.len(), Ordering::SeqCst);
            if t.2.fetch_sub(1, Ordering::SeqCst) == 1 && !sh.cancel.load(Ordering::Relaxed) {
                let dir = &subdirs[top];
                let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                sh.entries.lock().unwrap().push(Entry { name, path: dir.clone(), is_dir: true, size: t.0.load(Ordering::Relaxed), files: t.1.load(Ordering::Relaxed), newest: time(t.3.load(Ordering::Relaxed)) });
                sh.pending.fetch_sub(1, Ordering::Relaxed);
            }
            more
        });
        sh.done.store(true, Ordering::Relaxed);
    });
    shared
}

/// 시각 → 1970년부터의 초(없으면 0).
fn secs(t: Option<std::time::SystemTime>) -> u64 {
    t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

fn time(secs: u64) -> Option<std::time::SystemTime> {
    (secs > 0).then(|| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
}
