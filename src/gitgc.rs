//! Git 저장소 압축 — `git gc` 로 `.git` 폴더를 다시 묶어 크기를 줄인다. 별도 스레드에서 돈다.
//!
//! 지우는 기능이 아니다. 커밋 · 브랜치 · 되돌리기 기록(reflog)은 그대로 두고, 흩어진 개체를 묶음(pack)으로 다시 싼다.
//! 히스토리를 다시 쓰거나(reflog 비우기, 큰 파일 걷어내기) 하는 일은 하지 않는다.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub struct Repo {
    /// 작업 폴더(.git 이 든 곳)
    pub path: PathBuf,
    /// .git 폴더 크기
    pub size: u64,
    /// 묶이지 않은 개체의 크기 — 압축하면 주로 여기가 줄어든다
    pub loose: u64,
    /// 묶음(pack) 수 — 여럿이면 하나로 합쳐진다
    pub packs: u32,
    /// 다른 git 작업이 잠가 두었다(index.lock · gc.pid) — 건드리지 않는다
    pub busy: bool,
    pub checked: bool,
    /// 압축한 뒤의 크기
    pub after: Option<u64>,
    pub error: Option<String>,
}

impl Repo {
    /// 압축하면 줄어들 것으로 보는 크기 — 어림값이다.
    /// 흩어진 개체는 하나씩 따로 압축돼 있어서, 묶으면(서로의 차이만 남겨) 대개 절반쯤 줄어든다. 이미 묶인 것은 거의 줄지 않는다.
    pub fn estimate(&self) -> u64 {
        if self.after.is_some() {
            0
        } else {
            self.loose / 2
        }
    }
}

#[derive(Default)]
pub struct Shared {
    pub cancel: AtomicBool,
    /// 지금까지 찾은 저장소 수
    pub found: AtomicU64,
    /// 지금 보고 있는 드라이브
    pub current: Mutex<String>,
    pub result: Mutex<Option<Vec<Repo>>>,
}

/// 여러 곳(드라이브들)에서 저장소를 찾는다.
pub fn start(roots: Vec<PathBuf>) -> Arc<Shared> {
    let shared = Arc::new(Shared::default());
    let sh = shared.clone();
    std::thread::spawn(move || {
        let mut repos = Vec::new();
        for root in &roots {
            *sh.current.lock().unwrap() = root.display().to_string();
            repos.extend(find(root, &sh));
        }
        sort(&mut repos);
        *sh.result.lock().unwrap() = Some(repos);
    });
    shared
}

/// 저장소를 찾는다 — 묶이지 않은 개체가 많은 것부터.
pub fn find(root: &Path, sh: &Shared) -> Vec<Repo> {
    let protected: Vec<String> = crate::scan::protected_roots().iter().map(|p| crate::scan::path_key(p)).collect();
    let mut repos = Vec::new();
    walk(root, &protected, sh, &mut repos);
    sort(&mut repos);
    repos
}

fn sort(repos: &mut [Repo]) {
    repos.sort_by(|a, b| b.loose.cmp(&a.loose).then_with(|| b.size.cmp(&a.size)).then_with(|| a.path.cmp(&b.path)));
}

fn walk(dir: &Path, protected: &[String], sh: &Shared, out: &mut Vec<Repo>) {
    if sh.cancel.load(Ordering::Relaxed) {
        return;
    }
    let git = dir.join(".git");
    if git.join("objects").is_dir() && git.join("HEAD").is_file() {
        out.push(measure(dir, &git));
        sh.found.fetch_add(1, Ordering::Relaxed);
    }
    let Ok(entries) = fs::read_dir(crate::clean::verbatim(dir)) else { return };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        // 숨은 폴더(.git 포함) · 시스템 폴더 · 내려받은 패키지 안은 보지 않는다.
        if name.starts_with('.') || name.starts_with('$') || matches!(lower.as_str(), "node_modules" | "system volume information" | "appdata") {
            continue;
        }
        let path = dir.join(&name);
        if protected.contains(&crate::scan::path_key(&path)) {
            continue;
        }
        walk(&path, protected, sh, out);
    }
}

fn measure(work: &Path, git: &Path) -> Repo {
    let objects = git.join("objects");
    let mut loose = 0;
    let mut packs = 0;
    if let Ok(rd) = fs::read_dir(&objects) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.len() == 2 && name.chars().all(|c| c.is_ascii_hexdigit()) {
                loose += tree_size(&e.path());
            } else if name == "pack" {
                packs = fs::read_dir(e.path()).map(|rd| rd.flatten().filter(|f| f.path().extension().is_some_and(|x| x == "pack")).count() as u32).unwrap_or(0);
            }
        }
    }
    Repo {
        path: work.to_path_buf(),
        size: tree_size(git),
        loose,
        packs,
        busy: git.join("index.lock").exists() || git.join("gc.pid").exists(),
        checked: false,
        after: None,
        error: None,
    }
}

fn tree_size(dir: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(ft) if ft.is_dir() && !ft.is_symlink() => tree_size(&e.path()),
            Ok(ft) if ft.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// 저장소의 설정 파일에, git 을 돌리기만 해도 다른 프로그램이 실행되게 하는 항목이 있으면 그 이름.
/// 내려받은 저장소에 이런 설정이 심어져 있을 수 있다 — 모든 드라이브의 저장소를 한꺼번에 다루므로 건드리지 않는다.
fn unsafe_config(dot: &Path) -> Option<String> {
    const KEYS: [&str; 6] = ["recentobjectshook", "fsmonitor", "hookspath", "alternaterefscommand", "[include", "[includeif"];
    for name in ["config", "config.worktree"] {
        let Ok(text) = fs::read_to_string(dot.join(name)) else { continue };
        for line in text.lines().map(|l| l.trim().to_ascii_lowercase()).filter(|l| !l.starts_with('#') && !l.starts_with(';')) {
            // fsmonitor = false 는 괜찮다.
            if line.replace(' ', "").starts_with("fsmonitor=false") {
                continue;
            }
            if let Some(k) = KEYS.iter().find(|k| line.starts_with(**k)) {
                return Some(k.trim_start_matches('[').to_string());
            }
        }
    }
    None
}

fn git() -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new("git");
    // 이 환경 변수들이 잡혀 있으면 -C 로 준 폴더가 아니라 다른 저장소를 건드린다.
    for key in ["GIT_DIR", "GIT_WORK_TREE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_NAMESPACE", "GIT_CONFIG", "GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM", "GIT_CONFIG_COUNT"] {
        cmd.env_remove(key);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW — 검은 창이 뜨지 않게
    }
    cmd
}

/// git 을 쓸 수 있는가.
pub fn available() -> bool {
    git().arg("--version").output().is_ok_and(|o| o.status.success())
}

#[derive(Default)]
pub struct RunShared {
    pub cancel: AtomicBool,
    pub done: AtomicU64,
    pub current: Mutex<String>,
    /// (목록에서의 자리, 압축 뒤 크기 또는 오류)
    pub result: Mutex<Option<Vec<(usize, Result<u64, String>)>>>,
}

/// 고른 저장소를 차례로 압축한다. `aggressive` 면 더 세게(오래 걸린다).
pub fn run(jobs: Vec<(usize, PathBuf)>, aggressive: bool) -> Arc<RunShared> {
    let shared = Arc::new(RunShared::default());
    let sh = shared.clone();
    std::thread::spawn(move || {
        let mut out = Vec::with_capacity(jobs.len());
        for (index, path) in jobs {
            if sh.cancel.load(Ordering::Relaxed) {
                break;
            }
            *sh.current.lock().unwrap() = path.display().to_string();
            out.push((index, compact(&path, aggressive)));
            sh.done.fetch_add(1, Ordering::Relaxed);
        }
        *sh.result.lock().unwrap() = Some(out);
    });
    shared
}

/// `git gc` 를 돌리고 `.git` 의 새 크기를 돌려준다.
pub fn compact(work: &Path, aggressive: bool) -> Result<u64, String> {
    let dot = work.join(".git");
    if dot.join("index.lock").exists() || dot.join("gc.pid").exists() {
        return Err(crate::i18n::t("다른 Git 작업이 사용 중이라 건너뛰었습니다").into());
    }
    if let Some(key) = unsafe_config(&dot) {
        return Err(crate::tf!("저장소 설정에 프로그램을 실행하는 항목({key})이 있어 건너뛰었습니다", "Skipped: the repository config can run a program ({key})"));
    }
    let mut cmd = git();
    cmd.arg("-C").arg(work).args(["-c", "core.fsmonitor=false"]).arg("gc").arg("--quiet");
    if aggressive {
        cmd.arg("--aggressive");
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("git gc 실패").trim().to_string();
        return Err(line);
    }
    Ok(tree_size(&dot))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_repos_and_gc_keeps_history() {
        if !available() {
            return; // git 이 없는 곳에서는 건너뛴다
        }
        let root = std::env::temp_dir().join(format!("diskcleaner-git-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let work = root.join("a").join("repo");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(root.join("plain")).unwrap();
        let run = |args: &[&str]| {
            let out = git().arg("-C").arg(&work).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        run(&["init", "-q"]);
        for i in 0..5 {
            fs::write(work.join("f.txt"), format!("{}\n", "line ".repeat(2000 + i))).unwrap();
            run(&["add", "."]);
            run(&["commit", "-q", "-m", &format!("c{i}")]);
        }
        let head = run(&["rev-parse", "HEAD"]);

        let repos = find(&root, &Shared::default());
        assert_eq!(repos.len(), 1);
        assert_eq!(repos[0].path, work);
        assert!(repos[0].loose > 0 && repos[0].size >= repos[0].loose && !repos[0].busy);

        let after = compact(&work, false).unwrap();
        assert!(after > 0);
        assert_eq!(run(&["rev-parse", "HEAD"]), head);
        assert_eq!(run(&["rev-list", "--count", "HEAD"]), "5");
        run(&["fsck", "--no-progress"]);
        assert_eq!(find(&root, &Shared::default())[0].loose, 0, "흩어진 개체가 묶였다");

        // 설정에 프로그램을 실행하는 항목이 있으면 건드리지 않는다.
        let config = work.join(".git").join("config");
        let original = fs::read_to_string(&config).unwrap();
        for bad in ["[gc]\n\trecentObjectsHook = calc.exe\n", "[core]\n\tfsmonitor = evil.exe\n", "[core]\n\thooksPath = C:/x\n", "[include]\n\tpath = ../evil\n"] {
            fs::write(&config, format!("{original}{bad}")).unwrap();
            assert!(compact(&work, false).is_err(), "{bad}");
        }
        fs::write(&config, format!("{original}[core]\n\tfsmonitor = false\n")).unwrap();
        assert!(compact(&work, false).is_ok());
        fs::write(&config, &original).unwrap();

        // 잠겨 있으면 건드리지 않는다.
        fs::write(work.join(".git").join("index.lock"), b"").unwrap();
        assert!(compact(&work, false).is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
