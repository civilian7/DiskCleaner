//! 무작위로 만든 함정 폴더에 실제 검사 · 삭제를 돌려, 어떤 모양의 폴더에서도 지켜져야 하는 것을 확인한다.
//! - 목록에 나오지 않은 파일은 하나도 사라지거나 바뀌지 않는다.
//! - 검사한 폴더 바깥(링크가 가리키는 곳 포함)은 건드리지 않는다.
//! - 중복 정리 뒤에도 모든 내용은 적어도 한 벌 남는다.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
    fn pick<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

/// 규칙에 걸리는 이름과 평범한 이름을 섞는다.
const DIRS: &[&str] = &[
    "target", "node_modules", "build", "dist", "out", "obj", "bin", ".cache", "__pycache__", ".venv", "venv", "lib", "cache", "Cache", "tmp", "temp", "logs",
    "vendor", "packages", "Debug", "Release", ".vs", ".gradle", "coverage", "deps", "Library", "Temp", "ipch", "backup", "Code Cache", "GPUCache", ".next",
    ".vite", "dcu", "__history", "Win32", "downloads", "Pods", "_build", ".git", "src", "docs", "data", "사진", "my project", "Backup-2024",
];
const MARKERS: &[&str] = &[
    "Cargo.toml", "package.json", "pom.xml", "build.gradle", "a.csproj", "x.vcxproj", "composer.json", "pyvenv.cfg", "CMakeCache.txt", ".rustc_info.json",
    "Preferences", "Local State", "pubspec.yaml", "mix.exs", "x.lpi", "x.dproj", "autoload.php", "CMakeLists.txt", "Podfile", ".vcpkg-root", "bower.json",
    "a.dcu", "a.ppu", "a.ipch", "lcov.info",
];
const FILES: &[&str] = &["note.txt", "photo.jpg", "a.tmp", "old.bak", "x.dmp", "report~", "보고서.hwp", "보고서-최종.hwp", "보고서-최최종.hwp", "main.rs", "copy (2).txt", "nul"];

fn age(path: &Path, when: SystemTime) {
    let times = fs::FileTimes::new().set_modified(when);
    #[cfg(windows)]
    let times = std::os::windows::fs::FileTimesExt::set_created(times, when);
    if let Ok(f) = fs::File::options().write(true).open(path) {
        let _ = f.set_times(times);
    }
}

fn grow(rng: &mut Rng, dir: &Path, depth: u32, outside: &Path, big: bool) {
    let old = SystemTime::now() - Duration::from_secs(40 * 86400);
    for _ in 0..rng.below(4) {
        let name = if rng.chance(70) { rng.pick(MARKERS) } else { rng.pick(FILES) };
        let path = dir.join(name);
        // 내용은 몇 가지뿐이라 중복이 생긴다. 가끔 큰 파일.
        let len = if big && rng.chance(8) { 1_200_000 } else { 1 + rng.below(3) * 700 };
        if fs::write(&path, vec![b'a' + rng.below(3) as u8; len]).is_err() {
            continue;
        }
        if rng.chance(60) {
            age(&path, old);
        }
    }
    for _ in 0..rng.below(4) {
        let name = rng.pick(FILES);
        let path = dir.join(name);
        if path.exists() {
            continue;
        }
        if fs::write(&path, vec![b'a' + rng.below(3) as u8; 1 + rng.below(3) * 700]).is_ok() && rng.chance(60) {
            age(&path, old);
        }
    }
    if depth == 0 {
        return;
    }
    for _ in 0..1 + rng.below(4) {
        let child = dir.join(rng.pick(DIRS));
        if child.exists() {
            continue;
        }
        // 가끔은 폴더 대신 바깥을 가리키는 연결(정션)을 둔다.
        if rng.chance(8) {
            #[cfg(windows)]
            let _ = crate::clean::junction(&child, outside);
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(outside, &child);
            continue;
        }
        if fs::create_dir(&child).is_ok() {
            grow(rng, &child, depth - 1, outside, big);
        }
    }
}

/// 연결을 따라가지 않고 모든 파일의 (경로 → 내용)을 모은다.
fn snapshot(dir: &Path, into: &mut HashMap<PathBuf, Vec<u8>>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let Ok(md) = fs::symlink_metadata(&path) else { continue };
        if md.file_type().is_symlink() {
            continue;
        }
        if md.is_dir() {
            snapshot(&path, into);
        } else if md.len() < 100_000 {
            into.insert(path.clone(), fs::read(&path).unwrap_or_default());
        } else {
            into.insert(path, md.len().to_le_bytes().to_vec());
        }
    }
}

/// 돌리는 나무의 수. 환경 변수 DC_FUZZ 로 늘릴 수 있다.
fn seeds() -> u64 {
    std::env::var("DC_FUZZ").ok().and_then(|v| v.parse().ok()).unwrap_or(12)
}

/// 폴더 안의 연결(정션) 수 — 따라가지 않고 센다.
fn links(dir: &Path) -> usize {
    let mut n = 0;
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(md) = fs::symlink_metadata(e.path()) else { continue };
        if md.file_type().is_symlink() {
            n += 1;
        } else if md.is_dir() {
            n += links(&e.path());
        }
    }
    n
}

/// 시험 폴더를 둘 곳. macOS 의 임시 폴더는 `/private/var` 아래라 검사에서 통째로 빠지는 시스템 영역이다 — 사용자 폴더 아래를 쓴다.
fn test_base() -> PathBuf {
    if cfg!(windows) {
        return std::env::temp_dir();
    }
    let base = crate::scan::home_dir().unwrap_or_else(std::env::temp_dir).join(".dc-fuzz-tmp");
    let _ = fs::create_dir_all(&base);
    base
}

fn setup(tag: &str, seed: u64, big: bool) -> (PathBuf, PathBuf, PathBuf) {
    let base = test_base().join(format!("dc-fuzz-{tag}-{}-{seed}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let (root, outside) = (base.join("root"), base.join("outside"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(outside.join("deep")).unwrap();
    fs::write(outside.join("keep.txt"), b"outside").unwrap();
    fs::write(outside.join("deep").join("package.json"), b"{}").unwrap();
    fs::write(outside.join("deep").join("a.tmp"), vec![1u8; 3000]).unwrap();
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    grow(&mut rng, &root, 4, &outside, big);
    (base, root, outside)
}

#[test]
fn clean_never_touches_what_was_not_listed() {
    let (mut n_items, mut n_gone, mut n_refused, mut n_links, mut n_files, mut n_touched) = (0, 0, 0, 0, 0, 0);
    let (mut t_setup, mut t_scan, mut t_clean) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    for seed in 1..=seeds() {
        let t0 = std::time::Instant::now();
        let (base, root, outside) = setup("clean", seed, true);
        let mut before = HashMap::new();
        snapshot(&base, &mut before);
        n_files += before.len();
        n_links += links(&root);
        t_setup += t0.elapsed();
        let t0 = std::time::Instant::now();

        let scanned = SystemTime::now();
        let sh = crate::scan::start(root.clone(), 1 << 20, if seed % 2 == 0 { 24 } else { 1 });
        let items = loop {
            if let Some(items) = sh.result.lock().unwrap().take() {
                break items;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        t_scan += t0.elapsed();
        let t0 = std::time::Instant::now();
        n_items += items.len();
        for it in &items {
            let why = format!("seed {seed}: {} ({})", it.path.display(), it.note);
            assert!(it.path.starts_with(&root) && it.path != root, "밖을 가리킴 — {why}");
            assert!(!it.path.components().any(|c| c.as_os_str() == ".git"), ".git 안 — {why}");
            // 항목 자신도, 거기까지 가는 길도 연결이 아니어야 한다.
            let mut at = it.path.clone();
            while at != root {
                let md = fs::symlink_metadata(&at).unwrap();
                assert!(!md.file_type().is_symlink(), "연결을 지나감 — {why}");
                at = at.parent().unwrap().to_path_buf();
            }
            if it.recommended {
                assert!(!it.risky && !it.locked, "추천인데 위험 · 잠김 — {why}");
            }
        }
        // 가장 나쁜 경우 — 사용자가 잠기지 않은 것을 모두 골라 영구 삭제한다.
        let jobs: Vec<crate::clean::Job> = items
            .iter()
            .enumerate()
            .filter(|(_, it)| !it.locked)
            .map(|(index, it)| crate::clean::Job { index, path: it.path.clone(), is_dir: it.is_dir, kind: it.kind, older_days: it.older_days, scanned_at: Some(scanned), size: it.size })
            .collect();
        let listed: Vec<PathBuf> = jobs.iter().map(|j| j.path.clone()).collect();
        // 검사와 삭제 사이에 다른 프로그램이 항목 안에 파일을 새로 쓴 경우 — 그 항목은 통째로 남아야 한다.
        let mut touched: Vec<PathBuf> = Vec::new();
        if seed % 3 == 0 {
            std::thread::sleep(Duration::from_millis(2100));
            for j in jobs.iter().filter(|j| j.is_dir && j.older_days == 0).take(3) {
                let fresh = j.path.join("written-after-scan.bin");
                if fs::write(&fresh, b"new").is_ok() {
                    touched.push(j.path.clone());
                }
            }
            n_touched += touched.len();
        }
        let csh = crate::clean::start(root.clone(), jobs, false);
        loop {
            if let Some(out) = csh.result.lock().unwrap().as_ref() {
                n_refused += out.iter().filter(|o| o.error.is_some()).count();
                n_gone += out.iter().filter(|o| o.error.is_none()).count();
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        t_clean += t0.elapsed();
        let mut after = HashMap::new();
        snapshot(&base, &mut after);
        assert!(root.is_dir(), "seed {seed}: 검사한 폴더가 사라짐");
        for dir in &touched {
            assert!(dir.join("written-after-scan.bin").exists(), "seed {seed}: 검사 뒤에 바뀐 항목이 지워짐 — {}", dir.display());
            for (path, content) in before.iter().filter(|(p, _)| p.starts_with(dir)) {
                assert_eq!(after.get(path), Some(content), "seed {seed}: 검사 뒤에 바뀐 항목의 파일이 사라짐 — {}", path.display());
            }
        }
        for (path, content) in &before {
            if listed.iter().any(|l| path.starts_with(l)) {
                continue;
            }
            assert_eq!(after.get(path), Some(content), "seed {seed}: 목록에 없던 파일이 사라지거나 바뀜 — {}", path.display());
        }
        assert!(before.keys().filter(|p| p.starts_with(&outside)).count() == 3);
        let _ = fs::remove_dir_all(&base);
    }
    eprintln!("FUZZ clean: trees {}, files {n_files}, links {n_links}, items {n_items}, deleted {n_gone}, refused {n_refused}, changed-after-scan {n_touched}; setup {t_setup:?} scan {t_scan:?} clean {t_clean:?}", seeds());
    let n = seeds() as usize;
    assert!(n_items > n * 3 && n_gone > n * 2 && n_links >= n, "시험이 헛돌았다");
}

#[test]
fn dupes_always_leave_one_copy() {
    let (mut n_groups, mut n_jobs, mut n_err) = (0, 0, 0);
    let mut why: HashMap<String, usize> = HashMap::new();
    for seed in 1..=seeds() {
        let (base, root, outside) = setup("dup", seed, false);
        let mut before = HashMap::new();
        snapshot(&base, &mut before);
        let exclude = crate::dupes::Exclude::parse(if seed % 3 == 0 { "" } else { crate::dupes::DEFAULT_EXCLUDE });
        let sh = crate::dupes::Shared::default();
        let (similar, link) = (seed % 3 == 1, seed % 2 == 0);
        let groups = if similar { crate::dupes::find_similar(&root, 1, &exclude, &sh) } else { crate::dupes::find(&root, 1, &exclude, &sh) };
        let mut jobs = Vec::new();
        let mut grouped: HashSet<PathBuf> = HashSet::new();
        let mut keepers: Vec<PathBuf> = Vec::new();
        for (gi, g) in groups.iter().enumerate() {
            let keep = &g.files[g.keep];
            keepers.push(keep.path.clone());
            for (fi, f) in g.files.iter().enumerate() {
                assert!(f.path.starts_with(&root), "seed {seed}: 밖의 파일 — {}", f.path.display());
                assert!(before.contains_key(&f.path), "seed {seed}: 연결을 지나서 찾은 파일 — {}", f.path.display());
                assert!(grouped.insert(f.path.clone()), "seed {seed}: 한 파일이 두 그룹에 — {}", f.path.display());
                if fi != g.keep {
                    jobs.push(crate::dupes::DelJob { group: gi, file: fi, path: f.path.clone(), keepers: vec![keep.path.clone()], same_content: g.similar.is_none(), link: g.similar.is_none() && link });
                }
            }
        }
        n_groups += groups.len();
        n_jobs += jobs.len();
        let dsh = crate::dupes::delete(jobs, false);
        loop {
            if let Some(out) = dsh.result.lock().unwrap().as_ref() {
                n_err += out.iter().filter(|o| o.2.is_some()).count();
                for o in out.iter() {
                    if let Some(e) = &o.2 {
                        *why.entry(e.chars().take(40).collect::<String>()).or_insert(0usize) += 1;
                    }
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut after = HashMap::new();
        snapshot(&base, &mut after);
        // 남기기로 한 파일과 그룹에 들지 않은 파일은 그대로다.
        for (path, content) in &before {
            if !grouped.contains(path) || keepers.contains(path) {
                assert_eq!(after.get(path), Some(content), "seed {seed}: 건드리면 안 되는 파일이 바뀜 — {}", path.display());
            }
        }
        if !similar {
            // 있던 내용은 모두 적어도 한 벌 남는다.
            let left: HashSet<&Vec<u8>> = after.values().collect();
            for (path, content) in &before {
                assert!(left.contains(content), "seed {seed}: 마지막 한 벌까지 사라짐 — {}", path.display());
            }
            if link {
                assert_eq!(before, after, "seed {seed}: 합치기는 경로와 내용을 그대로 둔다");
            }
        }
        assert!(after.keys().filter(|p| p.starts_with(&outside)).count() == 3);
        let _ = fs::remove_dir_all(&base);
    }
    eprintln!("FUZZ dupes reasons: {why:?}");
    eprintln!("FUZZ dupes: trees {}, groups {n_groups}, jobs {n_jobs}, refused {n_err}", seeds());
    let n = seeds() as usize;
    assert!(n_groups > n * 2 && n_jobs > n * 2, "시험이 헛돌았다");
}
