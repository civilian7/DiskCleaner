//! 폴더를 훑어 정리 후보를 모은다. 별도 스레드에서 돈다.
//!
//! 심볼릭 링크·정션은 따라가지 않는다 — 다른 드라이브로 새거나 같은 것을 두 번 세지 않도록.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::rules::{self, Hit, Kind};

#[derive(Clone)]
pub struct Item {
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub kind: Kind,
    pub note: String,
    pub recommended: bool,
    pub locked: bool,
    pub checked: bool,
    /// 지우면 위험할 수 있다(되돌릴 수 없음 · 사용자 자료일 수 있음 · 쓰는 중일 수 있음) — 목록에 표시한다.
    pub risky: bool,
    /// 0 이 아니면 폴더 안에서 이 날수보다 오래 그대로인 파일만 대상이다(크기도 그것만 잰 값).
    pub older_days: u32,
}

#[derive(Default)]
pub struct ScanShared {
    pub cancel: AtomicBool,
    pub files: AtomicU64,
    pub current: Mutex<String>,
    /// 끝나면 채워진다(중지해도 그때까지 찾은 것으로 채운다).
    pub result: Mutex<Option<Vec<Item>>>,
}

/// `fresh_hours` — 이 시간 안에 바뀐 폴더는 사용 중일 수 있다고 보고 추천하지 않는다.
pub fn start(root: PathBuf, large: u64, fresh_hours: u32) -> Arc<ScanShared> {
    let shared = Arc::new(ScanShared::default());
    let sh = shared.clone();
    std::thread::spawn(move || {
        let user = crate::user_rules::Matcher::load();
        // 「사용 안 함」으로 둔 분류의 내장 기준은 처음부터 뺀다.
        let known: Vec<rules::Known> = rules::known_locations().into_iter().filter(|k| user.builtin_on(&k.hit)).collect();
        let w = Walker {
            large,
            fresh: SystemTime::now() - Duration::from_secs(fresh_hours.max(1) as u64 * 3600),
            known_list: known.iter().map(|k| (k.path.clone(), k.hit)).collect(),
            known: known.into_iter().map(|k| (path_key(&k.path), k.hit)).collect(),
            user,
            protected: protected_roots().iter().map(|p| path_key(p)).collect(),
            home: home_dir(),
            at_fs_root: root.parent().is_none(),
            shared: sh.clone(),
            items: Mutex::new(Vec::new()),
            last: Mutex::new(Instant::now()),
        };
        if w.is_protected(&root) {
            // 운영체제 · 프로그램 폴더를 직접 골랐을 때도 그 안은 뒤지지 않는다.
            w.known_under(&root);
        } else {
            // 폴더를 여러 스레드가 나눠 훑는다. 일감은 (폴더, 검사를 시작한 곳인가).
            crate::pool::run(vec![(root.clone(), true)], crate::pool::threads(&root), &sh.cancel, |(dir, top)| w.walk(&dir, top).into_iter().map(|d| (d, false)).collect());
        }
        let mut items = w.items.into_inner().unwrap_or_else(|e| e.into_inner());
        // 스레드마다 찾는 차례가 달라도 결과는 늘 같은 차례로.
        items.sort_by(|a, b| a.kind.cmp(&b.kind).then(b.size.cmp(&a.size)).then_with(|| a.path.cmp(&b.path)));
        *sh.result.lock().unwrap() = Some(items);
    });
    shared
}

pub fn home_dir() -> Option<PathBuf> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(key).map(PathBuf::from)
}

/// 검사하지 않는 곳 — 운영체제와 설치된 프로그램의 폴더.
///
/// 이 안에도 node_modules · bin · cache 같은 이름의 폴더가 많지만 프로그램의 일부라서, 지우면 그 프로그램이 망가진다.
/// 그래서 이름으로 찾는 기준은 이 안에서 쓰지 않고, 자리가 정해진 것(Windows 임시 폴더 · 오류 덤프 등)만 본다.
pub fn protected_roots() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut roots: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        roots.extend(["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"].iter().filter_map(|k| env(k)));
        if let Some(local) = env("LOCALAPPDATA") {
            roots.push(local.join("Programs")); // 사용자 계정에 설치한 프로그램(VS Code 등)
            roots.push(local.join("Microsoft").join("WindowsApps"));
        }
        if let Some(drive) = env("SystemDrive") {
            for name in ["Recovery", "$WinREAgent", "$Windows.~BT", "$Windows.~WS", "$SysReset"] {
                roots.push(PathBuf::from(format!("{}\\{name}", drive.display())));
            }
        }
    } else {
        roots.extend(["/System", "/usr", "/bin", "/sbin", "/Library", "/Applications", "/etc", "/var", "/opt", "/private"].iter().map(PathBuf::from));
        if let Some(home) = home_dir() {
            roots.push(home.join("Applications"));
        }
    }
    roots
}

/// `path` 가 검사하지 않는 곳이거나 그 안인가.
pub fn is_protected_path(path: &Path) -> bool {
    let keys: Vec<String> = protected_roots().iter().map(|p| path_key(p)).collect();
    under_any(&path_key(path), &keys)
}

fn under_any(key: &str, roots: &[String]) -> bool {
    let sep = if cfg!(windows) { '\\' } else { '/' };
    roots.iter().any(|r| !r.is_empty() && (key == r || (key.starts_with(r.as_str()) && key[r.len()..].starts_with(sep))))
}

/// 경로를 비교할 열쇠 — Windows 는 대소문자를 가리지 않는다.
pub fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.trim_end_matches('\\').to_lowercase()
    } else {
        text.into_owned()
    }
}

/// `days` 일 전 시각.
pub fn cutoff(days: u32) -> SystemTime {
    SystemTime::now() - Duration::from_secs(days as u64 * 86_400)
}

struct Walker {
    large: u64,
    /// 이 시각보다 나중에 바뀐 폴더는 추천하지 않는다.
    fresh: SystemTime,
    /// 자리가 정해진 정리 대상(경로 열쇠 → 판정).
    known: std::collections::HashMap<String, Hit>,
    /// 같은 것을 경로째로 — 검사하지 않는 곳 안에 든 것을 찾을 때 쓴다.
    known_list: Vec<(PathBuf, Hit)>,
    /// 검사하지 않는 곳(운영체제 · 프로그램 폴더)의 경로 열쇠.
    protected: Vec<String>,
    /// 사용자가 더한 기준(정리 대상 · 제외).
    user: crate::user_rules::Matcher,
    home: Option<PathBuf>,
    /// 검사를 시작한 곳이 드라이브(볼륨)의 맨 위인가.
    at_fs_root: bool,
    shared: Arc<ScanShared>,
    items: Mutex<Vec<Item>>,
    last: Mutex<Instant>,
}

impl Walker {
    fn cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::Relaxed)
    }

    fn is_protected(&self, path: &Path) -> bool {
        under_any(&path_key(path), &self.protected)
    }

    /// 검사하지 않는 곳 `dir` 안에서, 자리가 정해진 정리 대상만 찾아 넣는다.
    fn known_under(&self, dir: &Path) {
        let here = [path_key(dir)];
        let inside: Vec<(PathBuf, Hit)> = self.known_list.iter().filter(|(p, _)| under_any(&path_key(p), &here)).cloned().collect();
        for (path, h) in inside {
            // 링크 · 정션은 따라가지 않는다(다른 곳으로 옮기고 연결만 둔 캐시 폴더 등).
            let real_dir = fs::symlink_metadata(crate::clean::verbatim(&path)).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
            if self.cancelled() || !real_dir {
                continue;
            }
            let mut newest = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
            let size = if h.older_days > 0 { self.measure_old(&path, cutoff(h.older_days)) } else { self.measure(&path, &mut newest) };
            if size > 0 {
                self.push(path, true, size, newest, h);
            }
        }
    }

    fn tick(&self, dir: &Path) {
        let mut last = self.last.lock().unwrap();
        if last.elapsed() >= Duration::from_millis(120) {
            *last = Instant::now();
            *self.shared.current.lock().unwrap() = dir.display().to_string();
        }
    }

    /// 폴더 하나를 본다 — 정리 후보는 적고, 더 들어가 볼 하위 폴더를 돌려준다.
    fn walk(&self, dir: &Path, top: bool) -> Vec<PathBuf> {
        if self.cancelled() {
            return Vec::new();
        }
        self.tick(dir);
        let Ok(rd) = fs::read_dir(crate::clean::verbatim(dir)) else { return Vec::new() };
        let mut subs = Vec::new();

        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let name_os = e.file_name();
            let name = name_os.to_string_lossy();
            let path = dir.join(&name_os); // e.path() 는 읽을 때 쓴 꼴(\\\\?\\…)이 붙는다

            if ft.is_dir() {
                let fs_top = top && self.at_fs_root;
                if skip_dir(&name, fs_top) {
                    continue;
                }
                if self.is_protected(&path) {
                    // 운영체제 · 프로그램 폴더 — 안을 뒤지지 않고, 자리가 정해진 것만 본다.
                    self.known_under(&path);
                    continue;
                }
                // 다른 드라이브 맨 위의 운영체제 · 프로그램 폴더(옛 Windows, D:\Program Files 등)도 뒤지지 않는다.
                if fs_top && system_like(&name) {
                    continue;
                }
                // 사용자 기준이 먼저다 — 제외한 폴더는 그 안도 보지 않는다.
                let mine = match self.user.find(dir, &name, &path) {
                    Some(crate::user_rules::Verdict::Exclude) => continue,
                    Some(crate::user_rules::Verdict::Clean(h)) => Some(h),
                    None => None,
                };
                let found = self
                    .trash_hit(dir, &name, fs_top)
                    .filter(|h| self.user.builtin_on(h))
                    .or(mine)
                    .or_else(|| self.known.get(&path_key(&path)).copied())
                    .or_else(|| rules::match_dir(dir, &name, &path).filter(|h| self.user.builtin_on(h)));
                if let Some(h) = found {
                    // 「최근에 바뀜」은 폴더 자신의 날짜가 아니라 안에 든 파일 가운데 가장 나중 것으로 본다 —
                    // 폴더의 날짜는 바로 아래 항목이 생기거나 없어질 때만 바뀌어서, 깊은 곳에서 쓰는 중이어도 옛 날짜로 남는다.
                    let mut newest = e.metadata().ok().and_then(|m| m.modified().ok());
                    let size = if h.older_days > 0 { self.measure_old(&path, cutoff(h.older_days)) } else { self.measure(&path, &mut newest) };
                    if size > 0 {
                        self.push(path, true, size, newest, h);
                    }
                    continue;
                }
                subs.push(path);
            } else if ft.is_file() {
                self.shared.files.fetch_add(1, Ordering::Relaxed);
                let Ok(md) = e.metadata() else { continue };
                if let Some(h) = rules::match_file(&name, md.len(), self.large).filter(|h| self.user.builtin_on(h)) {
                    self.push(path, false, md.len(), md.modified().ok(), h);
                }
            }
        }

        subs
    }

    fn trash_hit(&self, parent: &Path, name: &str, fs_top: bool) -> Option<Hit> {
        let is_trash = if cfg!(windows) {
            fs_top && name.eq_ignore_ascii_case("$RECYCLE.BIN")
        } else {
            name == ".Trash" && self.home.as_deref() == Some(parent)
        };
        is_trash.then(|| Hit {
            kind: Kind::Trash,
            note: "휴지통에 든 것 — 비우면 되돌릴 수 없음",
            // 비우면 되돌릴 수 없어서 추천하지 않는다.
            recommended: false,
            locked: false,
            older_days: 0,
        })
    }

    fn push(&self, path: PathBuf, is_dir: bool, size: u64, modified: Option<SystemTime>, h: Hit) {
        // 통째로 지우는 폴더가 최근(기본 24시간, 설정에서 바꾼다)에 바뀌었으면 사용 중일 수 있다 — 추천에서 뺀다.
        let fresh = is_dir && h.older_days == 0 && modified.is_some_and(|t| t > self.fresh);
        let (recommended, note) = if fresh && h.recommended {
            (false, format!("{}{}", h.note, crate::i18n::FRESH))
        } else {
            (h.recommended, h.note.to_string())
        };
        let risky = !recommended && (fresh || rules::risky(h.kind, &note));
        self.items.lock().unwrap().push(Item {
            risky,
            path,
            is_dir,
            size,
            modified,
            kind: h.kind,
            note,
            recommended,
            locked: h.locked,
            checked: false,
            older_days: h.older_days,
        });
    }

    /// 폴더 안에서 `before` 보다 먼저 고쳐진 파일만의 크기.
    fn measure_old(&self, dir: &Path, before: SystemTime) -> u64 {
        if self.cancelled() {
            return 0;
        }
        self.tick(dir);
        let Ok(rd) = fs::read_dir(crate::clean::verbatim(dir)) else { return 0 };
        let mut total = 0u64;
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                total += self.measure_old(&dir.join(e.file_name()), before);
            } else if ft.is_file() {
                self.shared.files.fetch_add(1, Ordering::Relaxed);
                if let Ok(md) = e.metadata() {
                    if crate::clean::older_than(&md, before) {
                        total += md.len();
                    }
                }
            }
        }
        total
    }

    /// 폴더 안 전체 크기.
    /// `newest` 에는 안에서 가장 나중에 바뀐 파일 · 폴더의 시각을 모은다.
    fn measure(&self, dir: &Path, newest: &mut Option<SystemTime>) -> u64 {
        if self.cancelled() {
            return 0;
        }
        self.tick(dir);
        let Ok(rd) = fs::read_dir(crate::clean::verbatim(dir)) else { return 0 };
        let mut total = 0u64;
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                total += self.measure(&dir.join(e.file_name()), newest);
            } else if ft.is_file() {
                self.shared.files.fetch_add(1, Ordering::Relaxed);
                if let Ok(md) = e.metadata() {
                    total += md.len();
                    // 고친 날과 만든 날 가운데 나중 것 — 옛 날짜를 단 채 방금 풀린 파일도 「최근」이다.
                    for t in [md.modified().ok(), md.created().ok()].into_iter().flatten() {
                        if newest.map_or(true, |n| t > n) {
                            *newest = Some(t);
                        }
                    }
                }
            }
        }
        total
    }
}

/// 들어가지 않는 폴더. `fs_top` 은 볼륨 맨 위에 있는 폴더일 때 true.
/// 드라이브 맨 위에 있을 때 운영체제 · 프로그램 폴더로 보는 이름.
fn system_like(name: &str) -> bool {
    if cfg!(windows) {
        let n = name.to_ascii_lowercase();
        matches!(n.as_str(), "windows" | "windows.old" | "program files" | "program files (x86)" | "programdata" | "recovery" | "boot" | "efi" | "msocache" | "perflogs")
    } else {
        matches!(name, "System" | "Library" | "Applications" | "usr" | "bin" | "sbin" | "etc" | "var" | "opt")
    }
}

fn skip_dir(name: &str, fs_top: bool) -> bool {
    if name == ".git" {
        return true;
    }
    if !fs_top {
        return false;
    }
    if cfg!(windows) {
        name.eq_ignore_ascii_case("System Volume Information")
    } else {
        // macOS: 시스템 볼륨과 다른 볼륨. 따로 고르면 그때 검사한다.
        matches!(name, "System" | "Volumes" | "dev" | "proc" | "cores" | "private")
    }
}
