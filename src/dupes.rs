//! 내용이 같은 파일(중복 파일) 찾기. 별도 스레드에서 돈다.
//!
//! 크기가 같은 것끼리 묶고 → 앞부분을 비교하고 → 전체 내용을 비교한다.
//! 지울 때는 남길 파일과 바이트 단위로 다시 견주어, 정말 같을 때만 지운다.
//!
//! 보수적으로 고른다:
//! - 운영체제 · 프로그램 폴더, 숨은 설정 폴더(`.` 로 시작), 저장소(.git), node_modules, 빌드 산출물 폴더는 보지 않는다.
//!   그 안의 같은 파일은 프로그램이 일부러 둔 것이다.
//! - 링크 · 클라우드 자리표시 파일(읽으면 내려받게 되는 것)은 보지 않는다.
//! - 이름만 둘인 같은 파일(하드 링크)은 중복으로 치지 않는다 — 지워도 공간이 생기지 않는다.

use std::collections::HashMap;
use std::fs::{self, File};
use std::hash::Hasher;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

pub struct DupFile {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub size: u64,
    /// 지우지 못한 까닭.
    pub error: Option<String>,
}

/// 내용이 같은 파일 한 그룹.
pub struct Group {
    pub size: u64,
    pub files: Vec<DupFile>,
    /// 원본으로 보는 파일의 자리 — 정리하면 이것만 남는다.
    pub keep: usize,
    /// 이 그룹을 정리할 것인가.
    pub checked: bool,
    /// 내용이 같은 것이 아니라 이름만 비슷한 그룹이면, 공통 이름. 이때 파일들의 내용은 서로 다르다.
    pub similar: Option<String>,
}

/// 사본에 흔히 붙는 이름 표시.
fn copy_marked(path: &Path) -> bool {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let numbered = stem.ends_with(')') && stem.rfind('(').is_some_and(|i| i > 0 && stem[i + 1..stem.len() - 1].chars().all(|c| c.is_ascii_digit()) && stem.len() - i > 2);
    numbered || ["복사본", "사본", "copy", "backup", "백업", ".bak", ".old", ".orig"].iter().any(|m| stem.contains(m))
}

/// 사본이 흔히 놓이는 폴더 안인가.
fn copy_folder(path: &Path) -> bool {
    path.parent().is_some_and(|dir| {
        dir.components().any(|c| {
            let n = c.as_os_str().to_string_lossy().to_lowercase();
            matches!(n.as_str(), "backup" | "backups" | "백업" | "bak" | "old" | "temp" | "tmp" | "downloads" | "다운로드" | "dist" | "build" | "out" | "release" | "debug" | "bin" | "obj" | "cache")
                || n.starts_with("backup")
                || n.contains("복사본")
        })
    })
}

/// 백업으로 둔 폴더 안인가.
fn backup_folder(path: &Path) -> bool {
    path.parent().is_some_and(|dir| {
        dir.components().any(|c| {
            let n = c.as_os_str().to_string_lossy().to_lowercase();
            n.contains("backup") || n.contains("백업") || n.contains("보관") || n.contains("archive") || n == "bak"
        })
    })
}

/// 어느 것이 원본일지 고른다 — 사본 표시가 없는 이름, 사본 폴더 밖, 가장 먼저 만든 것(수정한 날이 이른 것), 짧은 경로 순.
pub fn guess_original(files: &[DupFile]) -> usize {
    (0..files.len())
        .min_by_key(|&i| {
            let f = &files[i];
            (copy_marked(&f.path), copy_folder(&f.path), f.modified.is_none(), f.modified, f.path.as_os_str().len(), f.path.clone())
        })
        .unwrap_or(0)
}

impl Group {
    /// 남길 파일 하나만 두면 생기는 공간.
    pub fn wasted(&self) -> u64 {
        self.files.iter().enumerate().filter(|(i, _)| *i != self.keep).map(|(_, f)| f.size).sum()
    }
}

/// 처음 주는 예외 규칙 — 프로그램이 쓰는 파일은 여러 곳에 같은 것이 있어도 저마다 필요하다.
pub const DEFAULT_EXCLUDE: &str = "\
# 중복 파일 예외 규칙 — 한 줄에 하나. 여기 맞는 파일은 중복으로 보지 않습니다.
#   *.dll          파일 이름(* 는 아무 글자들, ? 는 한 글자)
#   vendor\\        폴더 이름 — 그 폴더 안은 보지 않습니다
#   D:\\Photos\\raw  경로 — 그 아래는 보지 않습니다
#   # 로 시작하면 설명

# 프로그램이 쓰는 파일
*.dll
*.exe
*.sys
*.ocx
*.pdb
*.lib
*.so
*.dylib
*.node
*.pyd
*.jar

# 프로젝트가 가져다 쓰는 폴더
vendor\\
third_party\\
packages\\
site-packages\\
";

/// 중복으로 보지 않을 것들.
#[derive(Default, Clone)]
pub struct Exclude {
    /// 파일 이름 패턴(소문자)
    files: Vec<String>,
    /// 폴더 이름 패턴(소문자)
    dirs: Vec<String>,
    /// 경로(비교용 열쇠) — 그 아래 전부
    paths: Vec<String>,
    /// 「설정」에서 「검사에서 제외」한 폴더 — 중복 찾기도 그 안을 보지 않는다.
    user: Option<Arc<crate::user_rules::Matcher>>,
}

impl Exclude {
    /// 사용자가 「검사에서 제외」한 폴더도 건너뛰게 한다.
    pub fn with_user_rules(mut self) -> Self {
        self.user = Some(Arc::new(crate::user_rules::Matcher::load()));
        self
    }

    pub fn parse(text: &str) -> Self {
        let mut ex = Self::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let has_sep = line.contains(['\\', '/']);
            let bare = line.trim_end_matches(['\\', '/']);
            if bare.is_empty() {
                continue;
            }
            if !has_sep {
                ex.files.push(bare.to_lowercase());
            } else if bare.contains(['\\', '/', ':']) || line.starts_with(['\\', '/']) {
                ex.paths.push(key(Path::new(bare)).replace('/', "\\"));
            } else {
                ex.dirs.push(bare.to_lowercase());
            }
        }
        ex
    }

    fn under_path(&self, path: &Path) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        let k = key(path).replace('/', "\\");
        self.paths.iter().any(|p| k == *p || (k.starts_with(p.as_str()) && k[p.len()..].starts_with('\\')))
    }

    fn skips_dir(&self, name: &str, full: &Path) -> bool {
        let lower = name.to_lowercase();
        self.dirs.iter().any(|p| glob(p, &lower)) || self.under_path(full)
    }

    /// 이 파일은 중복으로 보지 않는가(이름 · 놓인 폴더 · 경로).
    pub fn skips_file(&self, path: &Path) -> bool {
        let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if self.files.iter().any(|p| glob(p, &name)) || self.under_path(path) {
            return true;
        }
        !self.dirs.is_empty()
            && path.parent().is_some_and(|dir| {
                dir.components().any(|c| {
                    let n = c.as_os_str().to_string_lossy().to_lowercase();
                    self.dirs.iter().any(|p| glob(p, &n))
                })
            })
    }
}

/// `*` 는 아무 글자들, `?` 는 한 글자. 둘 다 소문자로 넘긴다.
fn glob(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

#[derive(Default)]
pub struct Shared {
    pub cancel: AtomicBool,
    /// 0 파일을 모으는 중, 1 내용을 견주는 중
    pub stage: AtomicU8,
    /// 지금까지 본 파일 수
    pub files: AtomicU64,
    /// 견줄 바이트와 견준 바이트
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub result: Mutex<Option<Vec<Group>>>,
}

pub fn start(root: PathBuf, min_size: u64, exclude: Exclude) -> Arc<Shared> {
    let shared = Arc::new(Shared::default());
    let sh = shared.clone();
    std::thread::spawn(move || {
        let groups = find(&root, min_size, &exclude, &sh);
        *sh.result.lock().unwrap() = Some(groups);
    });
    shared
}

struct Found {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

/// 중복 그룹을 찾는다 — 줄일 수 있는 공간이 큰 그룹부터.
pub fn find(root: &Path, min_size: u64, exclude: &Exclude, sh: &Shared) -> Vec<Group> {
    let protected: Vec<String> = crate::scan::protected_roots().iter().map(|p| key(p)).collect();
    let mut found = Vec::new();
    walk(root, min_size.max(1), &protected, exclude, sh, &mut found);

    // 1) 크기가 같은 것끼리
    let mut by_size: HashMap<u64, Vec<Found>> = HashMap::new();
    for f in found {
        by_size.entry(f.size).or_default().push(f);
    }
    by_size.retain(|_, v| v.len() > 1);

    // 2) 앞부분이 같은 것끼리
    sh.stage.store(1, Ordering::Relaxed);
    let mut by_head: Vec<Vec<Found>> = Vec::new();
    for (_, files) in by_size {
        let mut heads: HashMap<u64, Vec<Found>> = HashMap::new();
        for f in files {
            if sh.cancel.load(Ordering::Relaxed) {
                return Vec::new();
            }
            if let Ok(h) = head_hash(&f.path) {
                heads.entry(h).or_default().push(f);
            }
        }
        by_head.extend(heads.into_values().filter(|v| v.len() > 1));
    }
    sh.total.store(by_head.iter().flatten().map(|f| f.size).sum(), Ordering::Relaxed);

    // 3) 전체 내용이 같은 것끼리
    let mut groups = Vec::new();
    for files in by_head {
        let size = files[0].size;
        let mut same: HashMap<(u64, u64), Vec<(Found, Option<(u64, u64)>)>> = HashMap::new();
        for f in files {
            if sh.cancel.load(Ordering::Relaxed) {
                return Vec::new();
            }
            if let Ok((hash, id)) = full_hash(&f.path, size, sh) {
                let list = same.entry(hash).or_default();
                // 이름만 다른 같은 파일(하드 링크)은 하나로 친다.
                if id.is_none() || !list.iter().any(|(_, other)| *other == id) {
                    list.push((f, id));
                }
            }
        }
        for list in same.into_values().filter(|v| v.len() > 1) {
            let mut files: Vec<DupFile> = list.into_iter().map(|(f, _)| DupFile { path: f.path, modified: f.modified, size: f.size, error: None }).collect();
            files.sort_by(|a, b| a.path.cmp(&b.path));
            let keep = guess_original(&files);
            groups.push(Group { size, files, keep, checked: false, similar: None });
        }
    }
    groups.sort_by(|a, b| b.wasted().cmp(&a.wasted()).then_with(|| a.files[0].path.cmp(&b.files[0].path)));
    groups
}

/// 이름 끝에 흔히 붙이는 판 표시 — 「보고서-최종」「보고서_최최종」「report final2」「plan (2)」「doc_v3」.
const VERSION_WORDS: &[&str] = &[
    "진짜최종", "진짜진짜최종", "최종본", "최종", "완성본", "완성", "완료", "수정본", "수정", "복사본", "사본", "원본", "백업", "임시", "new", "final", "fin", "last", "latest", "copy",
    "backup", "bak", "old", "draft", "temp", "tmp", "edit", "edited", "rev", "ver", "v",
];

/// 판 표시를 떼어 낸 이름과, 떼어 낸 것이 있었는지. 번호만 다른 이름(IMG_0001 · chapter-2)은 건드리지 않는다 — 서로 다른 자료다.
pub fn base_name(stem: &str) -> (String, bool) {
    let mut s: Vec<char> = stem.to_lowercase().chars().collect();
    let mut cut = false;
    let sep = |c: char| matches!(c, '-' | '_' | ' ' | '.' | '(' | ')' | '[' | ']' | '+' | '~');
    loop {
        while s.last().is_some_and(|c| sep(*c)) {
            s.pop();
        }
        // 끝의 숫자 — 앞에 판 표시 낱말이 있거나 괄호 안일 때만 뗀다(최종2 · v3 · (2)).
        let digits = s.iter().rev().take_while(|c| c.is_ascii_digit()).count();
        let head = s.len() - digits;
        let before: String = s[..head].iter().collect();
        let paren = digits > 0 && before.ends_with('(') && stem.trim_end().ends_with(')');
        let text = if paren { before.trim_end_matches('(').to_string() } else { before.clone() };
        // 「최최최종」처럼 '최'를 거듭 쓴 것
        let mut word_cut = None;
        if text.ends_with("최종") {
            let t = text.trim_end_matches("종").trim_end_matches('최');
            word_cut = Some(t.chars().count());
        }
        for w in VERSION_WORDS {
            if let Some(rest) = text.strip_suffix(w) {
                // 영어 낱말은 앞이 구분 기호여야 한다(「cupcake」의 「copy」가 아니게).
                let ascii = w.is_ascii();
                if !ascii || rest.is_empty() || rest.chars().last().is_some_and(sep) {
                    let n = rest.chars().count();
                    word_cut = Some(word_cut.map_or(n, |m: usize| m.min(n)));
                }
            }
        }
        match word_cut {
            Some(n) => {
                s.truncate(n);
                cut = true;
            }
            None if paren => {
                s.truncate(text.chars().count());
                cut = true;
            }
            None => break,
        }
    }
    (s.into_iter().collect(), cut)
}

/// 같은 폴더에서 이름이 판 표시만 다른 파일들(보고서 · 보고서-최종 · 보고서-최최종)을 그룹으로 모은다.
/// 내용은 서로 다르다 — 가장 나중에 고친 것을 남길 파일로 잡아 두고, 고르는 것은 사용자가 한다.
pub fn find_similar(root: &Path, min_size: u64, exclude: &Exclude, sh: &Shared) -> Vec<Group> {
    let protected: Vec<String> = crate::scan::protected_roots().iter().map(|p| key(p)).collect();
    let mut found = Vec::new();
    walk(root, min_size.max(1), &protected, exclude, sh, &mut found);
    // (폴더, 확장자, 판 표시를 뗀 이름)
    let mut by_name: HashMap<(PathBuf, String, String), Vec<(Found, bool)>> = HashMap::new();
    for f in found {
        let stem = f.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = f.path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let (base, cut) = base_name(&stem);
        if base.chars().count() < 2 {
            continue;
        }
        let dir = f.path.parent().map(Path::to_path_buf).unwrap_or_default();
        by_name.entry((dir, ext, base)).or_default().push((f, cut));
    }
    let mut groups = Vec::new();
    for ((_, _, base), list) in by_name {
        // 둘 이상이고, 그 가운데 판 표시가 붙은 것이 있어야 한다.
        if list.len() < 2 || !list.iter().any(|(_, cut)| *cut) {
            continue;
        }
        let mut files: Vec<DupFile> = list.into_iter().map(|(f, _)| DupFile { path: f.path, modified: f.modified, size: f.size, error: None }).collect();
        files.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
        // 가장 나중에 고친 것(맨 앞)을 남긴다.
        groups.push(Group { size: 0, files, keep: 0, checked: false, similar: Some(base) });
    }
    groups.sort_by(|a, b| b.wasted().cmp(&a.wasted()).then_with(|| a.files[0].path.cmp(&b.files[0].path)));
    groups
}

pub fn start_similar(root: PathBuf, min_size: u64, exclude: Exclude) -> Arc<Shared> {
    let shared = Arc::new(Shared::default());
    let sh = shared.clone();
    std::thread::spawn(move || {
        let groups = find_similar(&root, min_size, &exclude, &sh);
        *sh.result.lock().unwrap() = Some(groups);
    });
    shared
}

fn key(path: &Path) -> String {
    let s = path.display().to_string();
    let s = s.trim_end_matches(['\\', '/']).to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// 들여다보지 않는 폴더.
fn skip_dir(parent: &Path, name: &str, full: &Path, protected: &[String], exclude: &Exclude) -> bool {
    if exclude.skips_dir(name, full) {
        return true;
    }
    if exclude.user.as_ref().is_some_and(|m| matches!(m.find(parent, name, full), Some(crate::user_rules::Verdict::Exclude))) {
        return true;
    }
    if name.starts_with('.') || name.starts_with('$') {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    if matches!(lower.as_str(), "node_modules" | "system volume information" | "appdata" | "__pycache__") {
        return true;
    }
    if cfg!(target_os = "macos") && (lower == "library" || lower.ends_with(".app") || lower.ends_with(".photoslibrary")) {
        return true;
    }
    let k = key(full);
    if protected.iter().any(|p| !p.is_empty() && *p == k) {
        return true;
    }
    // 빌드 산출물 · 캐시로 판정되는 폴더 — 「정리 후보」에서 다룬다.
    crate::rules::match_dir(parent, name, full).is_some()
}

fn walk(dir: &Path, min_size: u64, protected: &[String], exclude: &Exclude, sh: &Shared, out: &mut Vec<Found>) {
    if sh.cancel.load(Ordering::Relaxed) {
        return;
    }
    let Ok(entries) = fs::read_dir(crate::clean::verbatim(dir)) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let path = dir.join(&name);
        let Ok(meta) = entry.metadata() else { continue };
        if meta.file_type().is_symlink() || special(&meta) {
            continue;
        }
        if meta.is_dir() {
            if !skip_dir(dir, &name.to_string_lossy(), &path, protected, exclude) {
                walk(&path, min_size, protected, exclude, sh, out);
            }
        } else if meta.is_file() {
            sh.files.fetch_add(1, Ordering::Relaxed);
            if meta.len() >= min_size && !exclude.skips_file(&path) {
                out.push(Found { path, size: meta.len(), modified: meta.modified().ok() });
            }
        }
    }
}

/// 링크 · 클라우드 자리표시처럼 읽으면 안 되는 것.
#[cfg(windows)]
fn special(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // REPARSE_POINT | OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS
    meta.file_attributes() & (0x400 | 0x1000 | 0x4_0000 | 0x40_0000) != 0
}

#[cfg(not(windows))]
fn special(_meta: &fs::Metadata) -> bool {
    false
}

const FNV_SEED: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv(mut hash: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        hash = (hash ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 버퍼를 채울 수 있는 만큼 채운다.
fn fill(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

fn open(path: &Path) -> io::Result<File> {
    File::open(crate::clean::verbatim(path))
}

fn head_hash(path: &Path) -> io::Result<u64> {
    let mut buf = vec![0u8; 64 << 10];
    let n = fill(&mut open(path)?, &mut buf)?;
    Ok(fnv(FNV_SEED, &buf[..n]))
}

/// 전체 내용의 해시 두 가지(서로 다른 방식)와 파일의 정체. 읽는 동안 크기가 달라졌으면 오류.
fn full_hash(path: &Path, size: u64, sh: &Shared) -> io::Result<((u64, u64), Option<(u64, u64)>)> {
    let mut file = open(path)?;
    let id = identity(&file);
    let mut buf = vec![0u8; 1 << 20];
    let mut a = FNV_SEED;
    let mut b = std::collections::hash_map::DefaultHasher::new();
    let mut read = 0u64;
    loop {
        if sh.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = fill(&mut file, &mut buf)?;
        if n == 0 {
            break;
        }
        a = fnv(a, &buf[..n]);
        b.write(&buf[..n]);
        read += n as u64;
        sh.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    if read != size {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "size changed"));
    }
    Ok(((a, b.finish()), id))
}

/// 파일의 정체(볼륨, 파일 번호) — 이름이 달라도 같은 파일이면 같다.
#[cfg(windows)]
fn identity(file: &File) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        attrs: u32,
        created: [u32; 2],
        accessed: [u32; 2],
        written: [u32; 2],
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(handle: *mut std::ffi::c_void, info: *mut Info) -> i32;
    }
    let mut info = Info::default();
    // SAFETY: 열려 있는 파일의 핸들과, 크기가 맞는 구조체를 넘긴다.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as *mut _, &mut info) };
    (ok != 0).then(|| (info.volume as u64, (info.index_high as u64) << 32 | info.index_low as u64))
}

#[cfg(unix)]
fn identity(file: &File) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    file.metadata().ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(any(windows, unix)))]
fn identity(_file: &File) -> Option<(u64, u64)> {
    None
}

/// 두 파일이 서로 다른 파일이면서 내용이 바이트 단위로 같은가.
fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut fa, mut fb) = (open(a)?, open(b)?);
    match (identity(&fa), identity(&fb)) {
        (Some(x), Some(y)) if x != y => {}
        // 같은 파일이거나 알 수 없다 — 남길 사본으로 치지 않는다.
        _ => return Ok(false),
    }
    if fa.metadata()?.len() != fb.metadata()?.len() {
        return Ok(false);
    }
    let (mut ba, mut bb) = (vec![0u8; 256 << 10], vec![0u8; 256 << 10]);
    loop {
        let (na, nb) = (fill(&mut fa, &mut ba)?, fill(&mut fb, &mut bb)?);
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

pub struct DelJob {
    pub group: usize,
    pub file: usize,
    pub path: PathBuf,
    /// 이 그룹에서 남기는 파일들 — 이 가운데 하나와 내용이 같아야 지운다.
    pub keepers: Vec<PathBuf>,
    /// 내용이 같은지 확인하는가. 이름이 비슷한 그룹은 내용이 다르므로 확인하지 않고, 남길 파일이 있는지만 본다.
    pub same_content: bool,
    /// 지우는 대신 남길 파일의 하드 링크로 바꾼다 — 경로는 남고 공간만 줄어든다.
    pub link: bool,
}

#[derive(Default)]
pub struct DelShared {
    pub cancel: AtomicBool,
    pub done: AtomicU64,
    /// 실제로 비운 바이트(휴지통으로 보낸 것은 세지 않는다).
    pub freed: AtomicU64,
    /// (그룹, 파일, 오류) — None 이면 지웠다.
    pub result: Mutex<Option<Vec<(usize, usize, Option<String>)>>>,
}

pub fn delete(jobs: Vec<DelJob>, to_trash: bool) -> Arc<DelShared> {
    let shared = Arc::new(DelShared::default());
    let sh = shared.clone();
    std::thread::spawn(move || {
        let mut out = Vec::with_capacity(jobs.len());
        for job in jobs {
            if sh.cancel.load(Ordering::Relaxed) {
                break;
            }
            let error = delete_one(&job, to_trash, &sh);
            out.push((job.group, job.file, error));
            sh.done.fetch_add(1, Ordering::Relaxed);
        }
        *sh.result.lock().unwrap() = Some(out);
    });
    shared
}

fn delete_one(job: &DelJob, to_trash: bool, sh: &DelShared) -> Option<String> {
    // 지우기 직전에 다시 견준다 — 찾은 뒤에 바뀌었거나, 남길 파일이 없어졌으면 지우지 않는다.
    if job.same_content {
        let kept = job.keepers.iter().find(|k| same_content(&job.path, k).unwrap_or(false));
        let Some(kept) = kept else {
            return Some(crate::i18n::t("남길 파일과 내용이 같지 않아 지우지 않았습니다").into());
        };
        if job.link {
            // 백업으로 둔 사본을 원본과 한 파일로 합치면, 원본이 망가질 때 백업도 같이 망가진다.
            if backup_folder(&job.path) || backup_folder(kept) {
                return Some(crate::i18n::t("백업 폴더의 사본이라 합치지 않았습니다 — 합치면 원본과 같이 바뀌어 백업 구실을 못 합니다").into());
            }
            let len = fs::metadata(crate::clean::verbatim(&job.path)).map(|m| m.len()).unwrap_or(0);
            return match link_to(kept, &job.path) {
                Ok(()) => {
                    sh.freed.fetch_add(len, Ordering::Relaxed);
                    None
                }
                Err(e) => Some(crate::tf!("하드 링크로 바꾸지 못했습니다: {e}", "Could not replace with a hard link: {e}")),
            };
        }
    } else if job.link {
        return Some(crate::i18n::t("내용이 다른 파일은 하드 링크로 합칠 수 없습니다").into());
    } else if !job.keepers.iter().any(|k| *k != job.path && crate::clean::verbatim(k).is_file()) {
        return Some(crate::i18n::t("남길 파일이 없어 지우지 않았습니다").into());
    }
    let len = fs::metadata(crate::clean::verbatim(&job.path)).map(|m| m.len()).unwrap_or(0);
    if to_trash {
        // 휴지통이 받아 주지 않으면 Windows 는 묻지 않고 영구 삭제한다 — 그런 경우는 미리 막는다.
        match crate::clean::trash_limit(&job.path) {
            Err(why) => return Some(why),
            Ok(Some(max)) if len > max => return Some(crate::i18n::t("휴지통보다 커서 휴지통에 넣을 수 없습니다 — 지우려면 「영구 삭제」를 선택하세요").into()),
            Ok(_) => {}
        }
        return crate::clean::send_to_trash(&job.path).err().map(|e| e.to_string());
    }
    match crate::clean::remove_file_force(&crate::clean::verbatim(&job.path)) {
        Ok(()) => {
            sh.freed.fetch_add(len, Ordering::Relaxed);
            None
        }
        Err(e) => Some(e.to_string()),
    }
}

/// `target` 을 `keeper` 의 하드 링크로 바꾼다. 먼저 옆에 링크를 만들고 그것으로 덮어써서, 중간에 실패해도 `target` 은 그대로 남는다.
fn link_to(keeper: &Path, target: &Path) -> io::Result<()> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let (k, t) = (crate::clean::verbatim(keeper), crate::clean::verbatim(target));
    let tmp = t.with_file_name(format!(".dc-link-{}-{}.tmp", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    fs::hard_link(&k, &tmp)?;
    if let Err(e) = fs::rename(&tmp, &t) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("diskcleaner-dupes-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn finds_only_files_with_same_content() {
        let root = temp("find");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        let body = vec![7u8; 200_000];
        let mut other = body.clone();
        other[199_999] = 8; // 크기와 앞부분은 같고 끝만 다르다
        fs::write(root.join("a.bin"), &body).unwrap();
        fs::write(root.join("sub").join("b.bin"), &body).unwrap();
        fs::write(root.join("c.bin"), &other).unwrap();
        fs::write(root.join(".hidden").join("d.bin"), &body).unwrap(); // 숨은 폴더는 보지 않는다
        fs::write(root.join("small.bin"), b"xx").unwrap();
        fs::write(root.join("small2.bin"), b"xx").unwrap(); // 기준보다 작다
        fs::hard_link(root.join("a.bin"), root.join("a-link.bin")).unwrap(); // 같은 파일의 다른 이름

        fs::create_dir_all(root.join("vendor")).unwrap();
        fs::write(root.join("vendor").join("v.bin"), &body).unwrap(); // 예외 폴더
        fs::write(root.join("x.dll"), &body).unwrap(); // 예외 이름
        let exclude = Exclude::parse("# 설명\n*.DLL\nvendor\\\n");
        assert_eq!(find(&root, 1000, &Exclude::default(), &Shared::default())[0].files.len(), 4);
        let groups = find(&root, 1000, &exclude, &Shared::default());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].size, 200_000);
        let names: Vec<String> = groups[0].files.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&"b.bin".to_string()));
        assert!(names.iter().any(|n| n == "a.bin" || n == "a-link.bin"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn exclude_rules() {
        let ex = Exclude::parse(DEFAULT_EXCLUDE);
        assert!(ex.skips_file(Path::new("C:/a/b/Flutter_Windows.DLL")));
        assert!(ex.skips_file(Path::new("C:/a/vendor/lib/x.txt")));
        assert!(!ex.skips_file(Path::new("C:/a/b/photo.jpg")));
        let ex = Exclude::parse("D:\\Photos\\raw\nIMG_????.jpg\n");
        assert!(ex.skips_file(Path::new("D:\\Photos\\raw\\sub\\a.png")));
        assert!(!ex.skips_file(Path::new("D:\\Photos\\rawer\\a.png")));
        assert!(ex.skips_file(Path::new("E:/x/img_0001.JPG")));
        assert!(!ex.skips_file(Path::new("E:/x/img_00012.jpg")));
        assert!(glob("*", "") && glob("a*b*c", "axxbyyc") && !glob("a*b", "axc"));
    }

    #[test]
    fn version_marks_in_names() {
        let base = |s: &str| base_name(s);
        assert_eq!(base("보고서"), ("보고서".into(), false));
        assert_eq!(base("보고서-최종"), ("보고서".into(), true));
        assert_eq!(base("보고서_최최종"), ("보고서".into(), true));
        assert_eq!(base("보고서 최종2"), ("보고서".into(), true));
        assert_eq!(base("보고서-진짜최종-수정"), ("보고서".into(), true));
        assert_eq!(base("Report Final"), ("report".into(), true));
        assert_eq!(base("report_v3"), ("report".into(), true));
        assert_eq!(base("plan (2)"), ("plan".into(), true));
        assert_eq!(base("사진 - 복사본"), ("사진".into(), true));
        // 번호만 다른 이름과, 낱말 속에 든 글자는 그대로.
        assert_eq!(base("IMG_0001"), ("img_0001".into(), false));
        assert_eq!(base("chapter-2"), ("chapter-2".into(), false));
        assert_eq!(base("cupcopy"), ("cupcopy".into(), false));
        assert_eq!(base("review"), ("review".into(), false));
    }

    #[test]
    fn finds_files_named_like_versions() {
        let root = temp("similar");
        for (name, body) in [("보고서.txt", "a"), ("보고서-최종.txt", "bb"), ("보고서-최최종.txt", "ccc"), ("보고서-최종.md", "x"), ("IMG_0001.txt", "p"), ("IMG_0002.txt", "q"), ("혼자-최종.txt", "z")] {
            fs::write(root.join(name), body.repeat(600)).unwrap();
        }
        let groups = find_similar(&root, 100, &Exclude::default(), &Shared::default());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].similar.as_deref(), Some("보고서"));
        assert_eq!(groups[0].files.len(), 3);
        // 남길 파일은 있되 내용이 달라도 지운다. 남길 파일이 없으면 지우지 않는다.
        let sh = DelShared::default();
        let (a, b) = (root.join("보고서.txt"), root.join("보고서-최종.txt"));
        assert!(delete_one(&DelJob { group: 0, file: 0, path: a.clone(), keepers: vec![root.join("없음.txt")], same_content: false, link: false }, false, &sh).is_some());
        assert!(a.exists());
        assert!(delete_one(&DelJob { group: 0, file: 0, path: a.clone(), keepers: vec![b.clone()], same_content: false, link: false }, false, &sh).is_none());
        assert!(!a.exists() && b.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn guesses_the_original() {
        let at = |p: &str, secs: u64| DupFile { path: PathBuf::from(p), modified: Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs)), size: 0, error: None };
        // 사본 표시가 붙은 이름은 더 오래됐어도 원본이 아니다.
        assert_eq!(guess_original(&[at("d/report (1).docx", 10), at("d/report.docx", 20)]), 1);
        assert_eq!(guess_original(&[at("d/사진 - 복사본.jpg", 10), at("d/사진.jpg", 20)]), 1);
        // 백업 · 내려받기 폴더 밖의 것이 원본.
        assert_eq!(guess_original(&[at("x/backup/a.bin", 10), at("x/work/a.bin", 20)]), 1);
        // 나머지가 같으면 먼저 만든 것.
        assert_eq!(guess_original(&[at("x/b/a.bin", 30), at("x/c/a.bin", 20)]), 1);
        // 이름의 괄호가 번호가 아니면 사본 표시가 아니다.
        assert_eq!(guess_original(&[at("d/plan (final).txt", 10), at("d/zz.txt", 20)]), 0);
    }

    #[test]
    fn links_instead_of_deleting() {
        let root = temp("link");
        fs::create_dir_all(root.join("p1")).unwrap();
        fs::create_dir_all(root.join("p2")).unwrap();
        let (a, b) = (root.join("p1").join("logo.png"), root.join("p2").join("logo.png"));
        fs::write(&a, vec![3u8; 9000]).unwrap();
        fs::write(&b, vec![3u8; 9000]).unwrap();
        let sh = DelShared::default();
        let job = |link| DelJob { group: 0, file: 1, path: b.clone(), keepers: vec![a.clone()], same_content: true, link };
        assert!(delete_one(&job(true), false, &sh).is_none());
        // 경로는 둘 다 남고, 이제 같은 파일이다.
        assert!(a.exists() && b.exists());
        assert_eq!(fs::read(&b).unwrap(), vec![3u8; 9000]);
        assert_eq!(identity(&open(&a).unwrap()), identity(&open(&b).unwrap()));
        assert_eq!(sh.freed.load(Ordering::Relaxed), 9000);
        // 임시 파일이 남지 않는다.
        assert_eq!(fs::read_dir(root.join("p2")).unwrap().count(), 1);
        // 백업 폴더의 사본은 합치지 않는다.
        fs::create_dir_all(root.join("Backup-2024")).unwrap();
        let c = root.join("Backup-2024").join("logo.png");
        fs::write(&c, vec![3u8; 9000]).unwrap();
        let backup = DelJob { group: 0, file: 2, path: c.clone(), keepers: vec![a.clone()], same_content: true, link: true };
        assert!(delete_one(&backup, false, &sh).is_some());
        assert_ne!(identity(&open(&a).unwrap()), identity(&open(&c).unwrap()));
        // 이미 같은 파일이면(또는 내용이 달라졌으면) 손대지 않는다.
        assert!(delete_one(&job(true), false, &sh).is_some());
        fs::write(&a, vec![4u8; 9000]).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deletes_only_when_a_kept_copy_still_matches() {
        let root = temp("delete");
        let (a, b, c) = (root.join("a.bin"), root.join("b.bin"), root.join("c.bin"));
        for p in [&a, &b, &c] {
            fs::write(p, vec![1u8; 5000]).unwrap();
        }
        // 남길 파일 a 가 찾은 뒤에 바뀌었다 → b 는 지우지 않는다.
        fs::write(&a, vec![2u8; 5000]).unwrap();
        let sh = DelShared::default();
        let refused = delete_one(&DelJob { group: 0, file: 1, path: b.clone(), keepers: vec![a.clone()], same_content: true, link: false }, false, &sh);
        assert!(refused.is_some());
        assert!(b.exists());
        // 자기 자신만 남길 파일로 주면 지우지 않는다.
        assert!(delete_one(&DelJob { group: 0, file: 1, path: b.clone(), keepers: vec![b.clone()], same_content: true, link: false }, false, &sh).is_some());
        assert!(b.exists());
        // 내용이 같은 c 가 남으면 지운다.
        assert!(delete_one(&DelJob { group: 0, file: 1, path: b.clone(), keepers: vec![a.clone(), c.clone()], same_content: true, link: false }, false, &sh).is_none());
        assert!(!b.exists() && c.exists());
        assert_eq!(sh.freed.load(Ordering::Relaxed), 5000);
        fs::remove_dir_all(&root).unwrap();
    }
}
