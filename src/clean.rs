//! 고른 항목을 지운다. 별도 스레드에서 돈다.
//!
//! 검사 결과로 나온 경로만 받고, 그 경로가 검사한 폴더 <안쪽>일 때만 지운다.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::rules::Kind;

pub struct Job {
    /// 항목 목록에서의 자리 — 결과를 돌려줄 때 쓴다.
    pub index: usize,
    pub path: PathBuf,
    pub is_dir: bool,
    pub kind: Kind,
    /// 0 이 아니면 폴더는 남기고, 그 안에서 이 날수보다 오래 그대로인 파일만 지운다.
    pub older_days: u32,
    /// 검사를 마친 시각. 있으면, 그 뒤에 안의 파일이 바뀐 항목은 지우지 않는다(사용 중일 수 있다).
    pub scanned_at: Option<std::time::SystemTime>,
    /// 검사 때 잰 크기. `scanned_at` 이 있으면, 지금 크기가 이와 다를 때도 지우지 않는다(날짜를 옛것 그대로 두고 들어온 파일을 잡는다).
    pub size: u64,
}

pub struct Outcome {
    pub index: usize,
    /// None 이면 다 지웠다. Some 이면 남은 것이 있다(처음 만난 오류).
    pub error: Option<String>,
}

#[derive(Default)]
pub struct CleanShared {
    pub cancel: AtomicBool,
    /// 실제로 비운 바이트(휴지통으로 보낸 것은 세지 않는다).
    pub freed: AtomicU64,
    pub current: Mutex<String>,
    pub result: Mutex<Option<Vec<Outcome>>>,
}

pub fn start(root: PathBuf, jobs: Vec<Job>, to_trash: bool) -> Arc<CleanShared> {
    let shared = Arc::new(CleanShared::default());
    let sh = shared.clone();
    std::thread::spawn(move || {
        let mut out = Vec::with_capacity(jobs.len());
        for job in jobs {
            if sh.cancel.load(Ordering::Relaxed) {
                break;
            }
            *sh.current.lock().unwrap() = job.path.display().to_string();
            let error = run(&root, &job, to_trash, &sh);
            out.push(Outcome { index: job.index, error });
        }
        *sh.result.lock().unwrap() = Some(out);
    });
    shared
}

/// 검사한 폴더의 안쪽인가. 검사한 폴더 자신이나 그 바깥은 지우지 않는다.
fn inside(root: &Path, path: &Path) -> bool {
    path.starts_with(root) && path.components().count() > root.components().count()
}

fn run(root: &Path, job: &Job, to_trash: bool, sh: &CleanShared) -> Option<String> {
    if !inside(root, &job.path) {
        return Some(crate::i18n::t("검사한 폴더 바깥이라 지우지 않았습니다").into());
    }
    // 이름 그대로 다루는 경로 — nul · con 같은 이름, 점 · 공백으로 끝나는 이름, 아주 긴 경로도 지워진다.
    let path = verbatim(&job.path);
    // ── 지우기 직전에 다시 본다 — 검사한 뒤에 사정이 달라졌으면 지우지 않는다 ──
    let md = match fs::symlink_metadata(&path) {
        Ok(md) => md,
        Err(e) => return Some(describe(&path, &e)),
    };
    // 링크 · 정션이면 따라 들어가 가리키는 곳(검사한 폴더 바깥일 수 있다)의 내용을 지우게 된다.
    if md.file_type().is_symlink() {
        return Some(crate::i18n::t("링크(연결) 폴더라 지우지 않았습니다 — 가리키는 곳의 내용이 지워질 수 있습니다").into());
    }
    if md.is_dir() != job.is_dir {
        return Some(crate::i18n::t("검사한 뒤에 바뀌어 지우지 않았습니다 — 다시 검사하세요").into());
    }
    if job.kind == Kind::Trash {
        // 「휴지통으로 보내기」로 정리하는 중에 휴지통을 비우면, 방금 되돌릴 수 있게 넣어 둔 것까지 영영 사라진다.
        if to_trash {
            return Some(crate::i18n::t("휴지통 비우기는 「영구 삭제」 방식에서만 합니다").into());
        }
        return empty_trash(&job.path, sh);
    }
    if let Some(at) = job.scanned_at.filter(|_| job.older_days == 0) {
        let changed = if job.is_dir {
            let mut total = 0u64;
            changed_after(&path, at, sh, &mut total) || total != job.size
        } else {
            touched_after(&md, at) || md.len() != job.size
        };
        if changed {
            return Some(crate::i18n::t("검사한 뒤에 바뀌어 지우지 않았습니다 — 다시 검사하세요").into());
        }
    }
    // 안의 프로그램이 돌고 있으면 손대지 않는다 — 지우다 말면 반쯤 지워진 폴더가 남고, 돌던 프로그램(개발 DB 등)이 죽는다.
    if job.is_dir {
        if let Some(file) = running_inside(&path, sh) {
            return Some(crate::tf!("안의 프로그램이 실행 중이라 지우지 않았습니다 — {}", "Not deleted: a program inside is running — {}", file.display()));
        }
    }
    // 휴지통이 받아 주지 않으면 Windows 는 묻지 않고 영구 삭제한다 — 그런 경우는 미리 막는다.
    let trash_limit = if to_trash {
        match trash_limit(&job.path) {
            Ok(limit) => limit,
            Err(why) => return Some(why),
        }
    } else {
        None
    };
    let mut err = None;
    if job.older_days > 0 && job.is_dir {
        remove_old(&path, crate::scan::cutoff(job.older_days), to_trash, trash_limit, sh, &mut err);
        return err;
    }
    if to_trash {
        if trash_limit.is_some_and(|max| job.size > max) {
            return Some(crate::i18n::t("휴지통보다 커서 휴지통에 넣을 수 없습니다 — 지우려면 「영구 삭제」를 선택하세요").into());
        }
        return send_to_trash(&job.path).err().map(|e| {
            if odd_path(&job.path) {
                crate::i18n::t("휴지통에 넣을 수 없는 이름입니다 — 「영구 삭제」로 지우세요").to_string()
            } else {
                e.to_string()
            }
        });
    }
    if job.is_dir {
        remove_tree(&path, true, sh, &mut err);
    } else {
        let len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        match remove_file_force(&path) {
            Ok(()) => {
                sh.freed.fetch_add(len, Ordering::Relaxed);
            }
            Err(e) => err = Some(describe(&path, &e)),
        }
    }
    err
}

/// `t` 가 `at` 보다 뚜렷이 나중인가(파일 시스템의 시각 오차 2초는 봐준다).
fn later(t: std::time::SystemTime, at: std::time::SystemTime) -> bool {
    t.duration_since(at).is_ok_and(|d| d.as_secs() >= 2)
}

/// 폴더 안에서 지금 실행 중인(다른 프로그램이 붙잡고 있는) 실행 파일 · 라이브러리를 찾는다. 없으면 None.
#[cfg(windows)]
fn running_inside(dir: &Path, sh: &CleanShared) -> Option<PathBuf> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARING_VIOLATION: i32 = 32;
    for e in fs::read_dir(dir).ok()?.flatten() {
        if sh.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let path = e.path();
        if ft.is_dir() {
            if let Some(found) = running_inside(&path, sh) {
                return Some(found);
            }
        } else if path.extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "exe" | "dll" | "node" | "pyd" | "sys" | "ocx" | "jar")) {
            // 아무와도 나눠 쓰지 않겠다고 열어 본다 — 누가 쓰고 있으면 「공유 위반」으로 거절된다.
            if let Err(err) = fs::OpenOptions::new().read(true).share_mode(0).open(&path) {
                if err.raw_os_error() == Some(SHARING_VIOLATION) {
                    return Some(path);
                }
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn running_inside(_dir: &Path, _sh: &CleanShared) -> Option<PathBuf> {
    None
}

/// 파일이 `at` 뒤에 고쳐졌거나 새로 생겼는가. 옛 날짜를 단 채 복사해 온 파일은 고친 날은 옛날이어도 만든 날이 지금이다.
fn touched_after(md: &fs::Metadata, at: std::time::SystemTime) -> bool {
    md.modified().is_ok_and(|t| later(t, at)) || md.created().is_ok_and(|t| later(t, at))
}

/// 파일이 `before` 보다 먼저 고쳐졌고, 이 디스크에 생긴 것도 그보다 먼저인가.
pub fn older_than(md: &fs::Metadata, before: std::time::SystemTime) -> bool {
    md.modified().is_ok_and(|t| t < before) && md.created().map_or(true, |t| t < before)
}

/// 이 경로를 휴지통에 넣을 수 있는가. 넣을 수 있으면 휴지통이 받는 가장 큰 크기(알 수 없으면 None), 없으면 까닭.
/// 휴지통이 없는 드라이브(USB 등)나 「휴지통에 넣지 않고 바로 지우기」로 설정된 드라이브에서는 Windows 가 묻지 않고 영구 삭제한다.
#[cfg(windows)]
pub fn trash_limit(path: &Path) -> Result<Option<u64>, String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetVolumeNameForVolumeMountPointW(mount: *const u16, out: *mut u16, len: u32) -> i32;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(key: isize, sub: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut u8, len: *mut u32) -> i32;
    }
    let text = path.to_string_lossy();
    let text = text.trim_start_matches(r"\\?\");
    let b = text.as_bytes();
    if !(b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
        return Err(crate::i18n::t("이 위치에는 휴지통이 없습니다 — 지우려면 「영구 삭제」를 선택하세요").into());
    }
    let wide = |s: &str| -> Vec<u16> { std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect() };
    let root = wide(&format!("{}:\\", b[0] as char));
    if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
        return Err(crate::i18n::t("이 드라이브에는 휴지통이 없습니다(USB · 네트워크 등) — 지우려면 「영구 삭제」를 선택하세요").into());
    }
    let mut name = [0u16; 64];
    if unsafe { GetVolumeNameForVolumeMountPointW(root.as_ptr(), name.as_mut_ptr(), 64) } == 0 {
        return Ok(None);
    }
    let name = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)]);
    // `\\?\Volume{…}\` 에서 `{…}` 만
    let Some(guid) = name.find('{').zip(name.find('}')).map(|(a, z)| &name[a..=z]) else { return Ok(None) };
    let sub = wide(&format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\BitBucket\\Volume\\{guid}"));
    let read = |value: &str| -> Option<u32> {
        let (mut data, mut len) = (0u32, 4u32);
        let hkcu = 0x8000_0001u32 as i32 as isize;
        let ok = unsafe { RegGetValueW(hkcu, sub.as_ptr(), wide(value).as_ptr(), 0x10, std::ptr::null_mut(), &mut data as *mut u32 as *mut u8, &mut len) };
        (ok == 0).then_some(data)
    };
    if read("NukeOnDelete") == Some(1) {
        return Err(crate::i18n::t("이 드라이브는 휴지통을 쓰지 않도록 설정되어 있습니다 — 지우려면 「영구 삭제」를 선택하세요").into());
    }
    // 설정이 없으면(아직 한 번도 안 쓴 휴지통) Windows 기본값보다 넉넉히 작게 잡는다 — 드라이브의 3%.
    let limit = match read("MaxCapacity") {
        Some(mb) => mb as u64 * 1024 * 1024,
        None => crate::app::disk_space(Path::new(&format!("{}:\\", b[0] as char))).map_or(0, |s| s.1 / 100 * 3),
    };
    Ok(Some(limit))
}

#[cfg(not(windows))]
pub fn trash_limit(_path: &Path) -> Result<Option<u64>, String> {
    Ok(None)
}

/// 폴더 안에 `at` 뒤에 바뀐 파일이 있는가. `total` 에는 안의 파일 크기를 더한다(검사 때와 같은 방식으로 잰다).
/// 읽지 못하는 곳은 바뀌지 않은 것으로 본다(지울 때 오류로 드러난다).
fn changed_after(dir: &Path, at: std::time::SystemTime, sh: &CleanShared, total: &mut u64) -> bool {
    let Ok(rd) = fs::read_dir(dir) else { return false };
    for e in rd.flatten() {
        if sh.cancel.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if changed_after(&e.path(), at, sh, total) {
                return true;
            }
        } else if ft.is_file() {
            let Ok(md) = e.metadata() else { continue };
            if touched_after(&md, at) {
                return true;
            }
            *total += md.len();
        }
    }
    false
}

fn describe(path: &Path, e: &io::Error) -> String {
    let shown = path.display().to_string();
    let shown = shown.strip_prefix(r"\\?\UNC\").map(|r| format!(r"\\{r}")).or_else(|| shown.strip_prefix(r"\\?\").map(str::to_string)).unwrap_or(shown);
    format!("{shown} — {e}")
}

/// Windows 가 장치 이름으로 여기는 파일 이름(nul · con · prn · aux · com1‥9 · lpt1‥9).
/// 탐색기와 보통의 삭제 명령은 이런 이름을 못 지운다. 잘못된 출력 리다이렉트(`> nul`)로 자주 생긴다.
pub fn reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_lowercase();
    matches!(stem.as_str(), "nul" | "con" | "prn" | "aux")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit() && stem.as_bytes()[3] != b'0')
}

/// 경로 어딘가에 탐색기가 못 다루는 이름이 있는가(장치 이름, 점 · 공백으로 끝나는 이름).
pub fn odd_path(path: &Path) -> bool {
    cfg!(windows)
        && path.components().any(|c| match c {
            std::path::Component::Normal(n) => {
                let n = n.to_string_lossy();
                n.ends_with('.') || n.ends_with(' ') || reserved_name(&n)
            }
            _ => false,
        })
}

/// Windows 에서 경로를 이름 그대로 다루게 하는 꼴(`\\?\E:\…`)로 바꾼다.
/// 이 꼴이면 Windows 가 이름을 고쳐 읽지 않아서(끝의 점 · 공백을 떼거나 nul 을 장치로 보는 일), 있는 그대로 열고 지운다.
pub fn verbatim(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::path::Component as C;
        let s = path.to_string_lossy().replace('/', "\\");
        let plain = path.components().all(|c| !matches!(c, C::CurDir | C::ParentDir));
        if plain && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\") {
            let b = s.as_bytes();
            if b.len() >= 3 && b[1] == b':' && b[2] == b'\\' {
                return PathBuf::from(format!(r"\\?\{s}"));
            }
            if let Some(rest) = s.strip_prefix(r"\\") {
                return PathBuf::from(format!(r"\\?\UNC\{rest}"));
            }
        }
    }
    path.to_path_buf()
}

/// 폴더 안에서 `before` 보다 먼저 고쳐진 파일만 지운다. 그래서 빈 하위 폴더는(원래 오래된 것이면) 같이 지운다.
/// `dir` 자신은 남긴다. 쓰는 중이라 안 지워지는 파일은 처음 것만 오류로 남기고 넘어간다.
fn remove_old(dir: &Path, before: std::time::SystemTime, to_trash: bool, trash_max: Option<u64>, sh: &CleanShared, err: &mut Option<String>) {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            err.get_or_insert_with(|| describe(dir, &e));
            return;
        }
    };
    for e in rd.flatten() {
        if sh.cancel.load(Ordering::Relaxed) {
            err.get_or_insert_with(|| crate::i18n::t("중지했습니다").into());
            return;
        }
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        let Ok(md) = e.metadata() else { continue };
        let old = older_than(&md, before);
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            remove_old(&path, before, to_trash, trash_max, sh, err);
            if old {
                let _ = fs::remove_dir(&path); // 비었을 때만 지워진다
            }
        } else if ft.is_file() && old {
            if to_trash && trash_max.is_some_and(|max| md.len() > max) {
                err.get_or_insert_with(|| format!("{} — {}", path.display(), crate::i18n::t("휴지통보다 커서 휴지통에 넣을 수 없습니다 — 지우려면 「영구 삭제」를 선택하세요")));
                continue;
            }
            let res = if to_trash { send_to_trash(&path).map_err(|e| e.to_string()) } else { remove_file_force(&path).map_err(|e| e.to_string()) };
            match res {
                Ok(()) if !to_trash => {
                    sh.freed.fetch_add(md.len(), Ordering::Relaxed);
                }
                Ok(()) => {}
                Err(e) => {
                    err.get_or_insert_with(|| format!("{} — {e}", path.display()));
                }
            }
        }
    }
}

/// 폴더 안을 모두 지운다. `remove_self` 면 폴더 자신도 지운다.
fn remove_tree(dir: &Path, remove_self: bool, sh: &CleanShared, err: &mut Option<String>) {
    match fs::read_dir(dir) {
        Ok(rd) => {
            for e in rd.flatten() {
                if sh.cancel.load(Ordering::Relaxed) {
                    err.get_or_insert_with(|| crate::i18n::t("중지했습니다").into());
                    return;
                }
                let path = e.path();
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() {
                    remove_tree(&path, true, sh, err);
                    continue;
                }
                // 링크는 가리키는 곳을 건드리지 않고 링크만 지운다(Windows 의 폴더 링크·정션은 remove_dir).
                let len = if ft.is_file() { e.metadata().map(|m| m.len()).unwrap_or(0) } else { 0 };
                let res = if ft.is_symlink() {
                    fs::remove_file(&path).or_else(|_| fs::remove_dir(&path))
                } else {
                    remove_file_force(&path)
                };
                match res {
                    Ok(()) => {
                        sh.freed.fetch_add(len, Ordering::Relaxed);
                    }
                    Err(e) => {
                        err.get_or_insert_with(|| describe(&path, &e));
                    }
                }
            }
        }
        Err(e) => {
            err.get_or_insert_with(|| describe(dir, &e));
        }
    }
    if remove_self {
        if let Err(e) = fs::remove_dir(dir) {
            err.get_or_insert_with(|| describe(dir, &e));
        }
    }
}

/// 읽기 전용이라 안 지워지면 그 속성을 풀고 다시 지운다(.git 의 객체 파일 등).
pub fn remove_file_force(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let mut perm = fs::metadata(path)?.permissions();
            if !perm.readonly() {
                return Err(e);
            }
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            fs::set_permissions(path, perm)?;
            fs::remove_file(path)
        }
        other => other,
    }
}

#[cfg(windows)]
fn empty_trash(path: &Path, sh: &CleanShared) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn SHEmptyRecycleBinW(hwnd: *mut core::ffi::c_void, root: *const u16, flags: u32) -> i32;
    }
    const NO_CONFIRMATION: u32 = 1;
    const NO_PROGRESS_UI: u32 = 2;
    const NO_SOUND: u32 = 4;

    // path 는 `E:\$RECYCLE.BIN` — 그 드라이브의 휴지통만 비운다.
    let drive = path.parent()?;
    let before = crate::app::disk_space(drive).map_or(0, |s| s.0);
    let wide: Vec<u16> = drive.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let hr = unsafe {
        SHEmptyRecycleBinW(std::ptr::null_mut(), wide.as_ptr(), NO_CONFIRMATION | NO_PROGRESS_UI | NO_SOUND)
    };
    if hr < 0 {
        return Some(crate::tf!("휴지통을 비우지 못했습니다 (0x{:08X})", "Could not empty the Recycle Bin (0x{:08X})", hr as u32));
    }
    let after = crate::app::disk_space(drive).map_or(before, |s| s.0);
    sh.freed.fetch_add(after.saturating_sub(before), Ordering::Relaxed);
    None
}

#[cfg(not(windows))]
fn empty_trash(path: &Path, sh: &CleanShared) -> Option<String> {
    // macOS 의 ~/.Trash 는 보통 폴더다. 폴더는 남기고 안만 비운다.
    let mut err = None;
    remove_tree(path, false, sh, &mut err);
    err
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(path: PathBuf, is_dir: bool) -> Job {
        Job { index: 0, path, is_dir, kind: Kind::Build, older_days: 0, scanned_at: None, size: 0 }
    }

    #[test]
    fn removes_tree_with_readonly_file_and_counts_bytes() {
        let root = std::env::temp_dir().join(format!("diskcleaner-test-{}", std::process::id()));
        let target = root.join("proj").join("target");
        fs::create_dir_all(target.join("deep")).unwrap();
        fs::write(target.join("a.bin"), vec![0u8; 1000]).unwrap();
        let ro = target.join("deep").join("ro.bin");
        fs::write(&ro, vec![0u8; 500]).unwrap();
        let mut perm = fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&ro, perm).unwrap();
        fs::write(root.join("proj").join("keep.txt"), b"keep").unwrap();

        let sh = CleanShared::default();
        assert_eq!(run(&root, &job(target.clone(), true), false, &sh), None);
        assert!(!target.exists());
        assert!(root.join("proj").join("keep.txt").exists());
        assert_eq!(sh.freed.load(Ordering::Relaxed), 1500);
        fs::remove_dir_all(&root).unwrap();
    }

    /// 탐색기가 못 지우는 이름 — 장치 이름(nul · aux), 점 · 공백으로 끝나는 이름.
    #[cfg(windows)]
    #[test]
    fn removes_names_explorer_cannot() {
        let root = std::env::temp_dir().join(format!("dc-odd-{}", std::process::id()));
        let v = verbatim(&root);
        fs::create_dir_all(v.join("junk").join("aux")).unwrap();
        fs::create_dir_all(v.join("junk").join("sp ")).unwrap();
        fs::write(v.join("junk").join("nul"), b"x").unwrap();
        fs::write(v.join("junk").join("aux").join("con.txt"), b"xy").unwrap();
        fs::write(v.join("junk").join("dot."), b"xyz").unwrap();
        fs::write(v.join("nul"), b"1234").unwrap();
        assert!(v.join("nul").is_file() && v.join("junk").join("dot.").is_file());
        assert!(reserved_name("NUL") && reserved_name("com1") && reserved_name("nul.txt") && !reserved_name("null") && !reserved_name("com0"));
        assert!(odd_path(&root.join("junk").join("sp ")) && !odd_path(&root.join("junk")));

        let sh = CleanShared::default();
        assert_eq!(run(&root, &job(root.join("junk"), true), false, &sh), None);
        assert_eq!(run(&root, &job(root.join("nul"), false), false, &sh), None);
        assert!(!v.join("junk").exists() && !v.join("nul").exists());
        assert_eq!(sh.freed.load(Ordering::Relaxed), 1 + 2 + 3 + 4);
        fs::remove_dir_all(&root).unwrap();
    }

    /// 정션은 따라 들어가지 않는다 — 가리키는 곳의 내용이 남아야 한다.
    #[cfg(windows)]
    #[test]
    fn refuses_a_junction_and_keeps_its_target() {
        let root = std::env::temp_dir().join(format!("dc-junction-{}", std::process::id()));
        let outside = std::env::temp_dir().join(format!("dc-junction-out-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("proj")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("precious.txt"), b"keep me").unwrap();
        let link = root.join("proj").join("target");
        let made = junction(&link, &outside).unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        let sh = CleanShared::default();
        assert!(run(&root, &job(link.clone(), true), false, &sh).is_some());
        assert!(outside.join("precious.txt").exists(), "가리키는 곳은 그대로다");
        // 지우는 폴더 안에 든 정션은 링크만 지워지고 가리키는 곳은 남는다.
        fs::create_dir_all(root.join("cache")).unwrap();
        let inner = root.join("cache").join("link");
        assert!(junction(&inner, &outside).unwrap().status.success());
        assert_eq!(run(&root, &job(root.join("cache"), true), false, &sh), None);
        assert!(!root.join("cache").exists() && outside.join("precious.txt").exists());
        let _ = fs::remove_dir(&link);
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    /// 휴지통이 없는 드라이브(이동식 · 네트워크)는 「휴지통으로 보내기」를 거절하고, 고정 디스크는 받는다. 읽기만 한다.
    #[cfg(windows)]
    #[test]
    fn trash_is_refused_where_there_is_no_bin() {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        let mut seen = String::new();
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
            let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
            if kind <= 1 {
                continue;
            }
            let got = trash_limit(Path::new(&format!("{root}some\\file.bin")));
            seen.push_str(&format!("{root}={kind}:{} ", if got.is_ok() { "ok" } else { "refused" }));
            if kind == 3 {
                if let Ok(limit) = &got {
                    assert!(limit.is_some_and(|n| n > 0), "{root}");
                }
            } else {
                assert!(got.is_err(), "{root} (type {kind}) 에는 휴지통이 없다");
            }
        }
        eprintln!("TRASH {seen}");
        assert!(trash_limit(Path::new("\\\\server\\share\\x.bin")).is_err());
    }

    #[test]
    fn refuses_what_changed_after_the_scan() {
        let root = std::env::temp_dir().join(format!("dc-changed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (quiet, busy) = (root.join("quiet"), root.join("busy"));
        fs::create_dir_all(quiet.join("deep")).unwrap();
        fs::create_dir_all(busy.join("deep")).unwrap();
        fs::write(quiet.join("deep").join("a.bin"), b"aaaa").unwrap();
        fs::write(busy.join("deep").join("b.bin"), b"bbbb").unwrap();
        // 여기서 검사했고, 3초 뒤에 busy 가 바뀌었다. quiet 는 그대로다.
        let scanned = std::time::SystemTime::now();
        std::thread::sleep(std::time::Duration::from_secs(3));
        fs::write(busy.join("deep").join("b.bin"), b"BBBB").unwrap();
        let sh = CleanShared::default();
        let at = |path: PathBuf, is_dir: bool| Job { index: 0, path, is_dir, kind: Kind::Build, older_days: 0, scanned_at: Some(scanned), size: 4 };
        assert!(run(&root, &at(busy.clone(), true), false, &sh).is_some());
        assert!(busy.join("deep").join("b.bin").exists());
        assert!(run(&root, &at(busy.join("deep").join("b.bin"), false), false, &sh).is_some());
        // 폴더인 줄 알았는데 파일이 되어 있으면 지우지 않는다.
        assert!(run(&root, &at(busy.join("deep").join("b.bin"), true), false, &sh).is_some());
        // 날짜는 옛것인데 크기가 검사 때와 다르면(그 사이에 들어온 파일) 지우지 않는다.
        let grown = Job { size: 3, ..at(quiet.clone(), true) };
        assert!(run(&root, &grown, false, &sh).is_some());
        assert!(quiet.exists());
        // 안의 프로그램이 돌고 있으면(파일을 누가 붙잡고 있으면) 폴더째 그대로 둔다.
        #[cfg(windows)]
        {
            fs::write(quiet.join("deep").join("server.exe"), b"MZ").unwrap();
            let held = fs::File::open(quiet.join("deep").join("server.exe")).unwrap();
            let live = Job { scanned_at: None, ..at(quiet.clone(), true) };
            assert!(run(&root, &live, false, &sh).is_some());
            assert!(quiet.join("deep").join("a.bin").exists());
            drop(held);
            fs::remove_file(quiet.join("deep").join("server.exe")).unwrap();
        }
        // 휴지통으로 보내는 중에는 휴지통을 비우지 않는다.
        let bin = Job { kind: Kind::Trash, scanned_at: None, ..at(quiet.clone(), true) };
        assert!(run(&root, &bin, true, &sh).is_some());
        assert!(quiet.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refuses_root_itself_and_outside() {
        let root = std::env::temp_dir().join(format!("diskcleaner-guard-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sh = CleanShared::default();
        assert!(run(&root, &job(root.clone(), true), false, &sh).is_some());
        assert!(run(&root, &job(root.parent().unwrap().to_path_buf(), true), false, &sh).is_some());
        assert!(root.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn older_days_keeps_recent_files_and_the_folder() {
        let root = std::env::temp_dir().join(format!("diskcleaner-old-{}", std::process::id()));
        let dir = root.join("Temp");
        fs::create_dir_all(dir.join("sub")).unwrap();
        let old = dir.join("sub").join("old.bin");
        let new = dir.join("new.bin");
        fs::write(&old, vec![0u8; 700]).unwrap();
        fs::write(&new, vec![0u8; 300]).unwrap();
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 86_400);
        // 고친 날과 만든 날이 모두 오래돼야 오래된 파일이다.
        let times = fs::FileTimes::new().set_modified(long_ago);
        #[cfg(windows)]
        let times = std::os::windows::fs::FileTimesExt::set_created(times, long_ago);
        fs::File::options().write(true).open(&old).unwrap().set_times(times).unwrap();
        // 고친 날만 옛날이고 방금 생긴 파일(옛 날짜를 단 채 풀린 것)은 남긴다.
        let landed = dir.join("landed.bin");
        fs::write(&landed, vec![0u8; 50]).unwrap();
        fs::File::options().write(true).open(&landed).unwrap().set_modified(long_ago).unwrap();

        let sh = CleanShared::default();
        let job = Job { index: 0, path: dir.clone(), is_dir: true, kind: Kind::Temp, older_days: 7, scanned_at: None, size: 0 };
        assert!(run(&root, &job, false, &sh).is_none());
        assert!(!old.exists(), "오래된 파일은 지운다");
        assert!(new.exists(), "새 파일은 남긴다");
        #[cfg(windows)]
        assert!(landed.exists(), "방금 생긴 파일은 날짜가 옛것이어도 남긴다");
        assert!(dir.exists(), "폴더 자신은 남긴다");
        // macOS(APFS)는 고친 날을 만든 날보다 앞으로 돌리면 만든 날도 함께 돌아간다 — 「방금 생긴 파일」을 가려낼 수 없어 함께 지워진다.
        assert_eq!(sh.freed.load(Ordering::Relaxed), if cfg!(windows) { 700 } else { 750 });
        fs::remove_dir_all(&root).unwrap();
    }
}

/// 휴지통에 든 것의 (크기, 개수) — 모든 드라이브. 알 수 없으면 None.
#[cfg(windows)]
pub fn trash_usage() -> Option<(u64, u64)> {
    #[repr(C)]
    struct Info {
        cb: u32,
        size: i64,
        items: i64,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHQueryRecycleBinW(root: *const u16, info: *mut Info) -> i32;
    }
    let mut info = Info { cb: std::mem::size_of::<Info>() as u32, size: 0, items: 0 };
    let hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
    (hr >= 0).then_some((info.size.max(0) as u64, info.items.max(0) as u64))
}

#[cfg(not(windows))]
pub fn trash_usage() -> Option<(u64, u64)> {
    let dir = crate::scan::home_dir()?.join(".Trash");
    let (mut size, mut items) = (0u64, 0u64);
    for e in fs::read_dir(&dir).ok()?.flatten() {
        items += 1;
        size += tree_size(&e.path());
    }
    Some((size, items))
}

/// 모든 드라이브의 휴지통을 비운다. 돌려주는 값은 비운 크기.
pub fn empty_all_trash() -> Result<u64, String> {
    let before = trash_usage().map_or(0, |u| u.0);
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        extern "system" {
            fn SHEmptyRecycleBinW(hwnd: *mut core::ffi::c_void, root: *const u16, flags: u32) -> i32;
        }
        // 묻는 창 · 진행 창 · 소리 없이. 물어보는 일은 이 앱의 확인 창이 한다.
        let hr = unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), 1 | 2 | 4) };
        // 이미 비어 있으면 E_UNEXPECTED 를 돌려준다 — 오류로 보지 않는다.
        if hr < 0 && trash_usage().is_some_and(|u| u.1 > 0) {
            return Err(crate::tf!("휴지통을 비우지 못했습니다 (0x{:08X})", "Could not empty the Recycle Bin (0x{:08X})", hr as u32));
        }
    }
    #[cfg(not(windows))]
    {
        let dir = crate::scan::home_dir().ok_or("no home")?.join(".Trash");
        let sh = CleanShared::default();
        if let Some(e) = empty_trash(&dir, &sh) {
            return Err(e);
        }
    }
    Ok(before.saturating_sub(trash_usage().map_or(0, |u| u.0)))
}

#[cfg(not(windows))]
fn tree_size(path: &Path) -> u64 {
    let Ok(md) = fs::symlink_metadata(path) else { return 0 };
    if !md.is_dir() {
        return md.len();
    }
    fs::read_dir(path).into_iter().flatten().flatten().map(|e| tree_size(&e.path())).sum()
}

/// 휴지통으로 보낸다.
///
/// macOS 에서는 Finder 를 조종하는 기본 방식을 쓰지 않는다 — 그 방식은 「Finder 를 제어하려고 합니다」 권한 창을 띄우고,
/// 답할 때까지 지우기가 멈춘다. 대신 파일 관리자(NSFileManager)에 직접 맡긴다(권한 창이 없다. Finder 의 「되돌려 놓기」는 없다).
pub fn send_to_trash(path: &Path) -> Result<(), trash::Error> {
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut ctx = trash::TrashContext::default();
        ctx.set_delete_method(DeleteMethod::NsFileManager);
        ctx.delete(path)
    }
    #[cfg(not(target_os = "macos"))]
    trash::delete(path)
}

/// 시험용 — 정션을 만든다. 콘솔 창을 띄우지 않는다(시험 실행 파일에는 콘솔이 없어, 그냥 부르면 부를 때마다 터미널 창이 열린다).
#[cfg(all(test, windows))]
pub fn junction(link: &Path, target: &Path) -> io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).creation_flags(CREATE_NO_WINDOW).output()
}
