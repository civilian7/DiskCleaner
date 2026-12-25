//! 폴더 훑기를 여러 스레드로 나눠 하는 일꾼 무리.
//!
//! 일감(폴더) 하나를 처리하면 새 일감(하위 폴더)이 나온다. 일감이 다 떨어지고 일하는 스레드도 없으면 끝난다.
//! 재 보니 스레드 4~8개에서 하나일 때보다 3배쯤 빠르고, 그보다 늘리면 도로 느려진다(파일 시스템 잠금 다툼).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};

/// 저장 장치의 종류 — 스레드를 몇 개 쓸지 정하는 데 쓴다.
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Media {
    /// SSD · NVMe — 여러 곳을 한꺼번에 읽어도 느려지지 않는다.
    Flash,
    /// 하드 디스크 — 헤드가 하나라 여럿이 읽으면 오히려 느려진다.
    Disk,
    /// 네트워크 드라이브 — 왕복 시간이 길어 여럿이 기다리는 편이 빠르다.
    Network,
}

/// `path` 가 든 드라이브의 종류를 시스템에 물어본다. 알 수 없으면 SSD 로 본다.
#[cfg(windows)]
pub fn media(path: &std::path::Path) -> Media {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *mut u8, disp: u32, flags: u32, tmpl: isize) -> isize;
        fn DeviceIoControl(h: isize, code: u32, inp: *const u8, in_len: u32, out: *mut u8, out_len: u32, ret: *mut u32, ov: *mut u8) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }
    let text = path.to_string_lossy();
    let text = text.trim_start_matches(r"\\?\");
    if text.starts_with(r"\\") {
        return Media::Network;
    }
    let Some(letter) = text.chars().next().filter(|c| c.is_ascii_alphabetic() && text[1..].starts_with(':')) else { return Media::Flash };
    let wide = |s: String| -> Vec<u16> { std::ffi::OsStr::new(&s).encode_wide().chain(Some(0)).collect() };
    if unsafe { GetDriveTypeW(wide(format!("{letter}:\\")).as_ptr()) } == 4 {
        return Media::Network;
    }
    // 장치에 「탐색 지연이 있는가」를 묻는다(IOCTL_STORAGE_QUERY_PROPERTY · StorageDeviceSeekPenaltyProperty). 관리자 권한 없이 된다.
    let h = unsafe { CreateFileW(wide(format!(r"\\.\{letter}:")).as_ptr(), 0, 3, std::ptr::null_mut(), 3, 0, 0) };
    if h == -1 {
        return Media::Flash;
    }
    let query = [7u32, 0, 0]; // PropertyId 7, PropertyStandardQuery
    let mut out = [0u8; 12]; // Version, Size, IncursSeekPenalty
    let mut got = 0u32;
    let ok = unsafe { DeviceIoControl(h, 0x002D_1400, query.as_ptr() as *const u8, 12, out.as_mut_ptr(), 12, &mut got, std::ptr::null_mut()) };
    unsafe { CloseHandle(h) };
    if ok != 0 && got >= 9 && out[8] != 0 {
        Media::Disk
    } else {
        Media::Flash
    }
}

#[cfg(not(windows))]
pub fn media(_path: &std::path::Path) -> Media {
    Media::Flash
}

/// 폴더 훑기에 쓰는 스레드 수 — 이 컴퓨터의 논리 프로세서 수와 드라이브 종류로 정한다.
/// 환경 변수 `DISKCLEANER_THREADS` 로 직접 정할 수도 있다.
pub fn threads(path: &std::path::Path) -> usize {
    if let Some(n) = std::env::var("DISKCLEANER_THREADS").ok().and_then(|v| v.parse::<usize>().ok()).filter(|n| *n > 0) {
        return n;
    }
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    threads_for(cores, media(path))
}

pub fn threads_for(cores: usize, media: Media) -> usize {
    match media {
        Media::Flash => cores,
        // 헤드가 하나다 — 둘까지만(하나는 읽고 하나는 다음 폴더를 준비).
        Media::Disk => cores.min(2),
        // 기다리는 시간이 대부분이라 프로세서 수보다 많이 둔다.
        Media::Network => cores * 2,
    }
}

/// `seed` 에서 시작해 일감이 없어질 때까지 `work` 를 돌린다. `work` 는 새로 생긴 일감을 돌려준다.
pub fn run<T: Send>(seed: Vec<T>, threads: usize, cancel: &AtomicBool, work: impl Fn(T) -> Vec<T> + Sync) {
    // (일감 더미, 지금 일하는 스레드 수)
    let state = Mutex::new((seed, 0usize));
    let wake = Condvar::new();
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| loop {
                let job = {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            st.0.clear();
                        }
                        if let Some(job) = st.0.pop() {
                            st.1 += 1;
                            break Some(job);
                        }
                        if st.1 == 0 {
                            break None;
                        }
                        st = wake.wait(st).unwrap_or_else(|e| e.into_inner());
                    }
                };
                let Some(job) = job else {
                    wake.notify_all();
                    break;
                };
                // 일감 하나가 죽어도(panic) 나머지는 끝까지 간다 — 안 그러면 다른 스레드가 영원히 기다려 화면이 멈춘다.
                let more = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(job))).unwrap_or_default();
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.0.extend(more);
                st.1 -= 1;
                drop(st);
                wake.notify_all();
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn visits_every_job_once() {
        // 깊이 6, 가지 3 인 나무 — 마디 수 1 + 3 + … + 3^6 = 1093
        let seen = AtomicU64::new(0);
        run(vec![0u32], 8, &AtomicBool::new(false), |depth| {
            seen.fetch_add(1, Ordering::Relaxed);
            if depth < 6 {
                vec![depth + 1; 3]
            } else {
                Vec::new()
            }
        });
        assert_eq!(seen.load(Ordering::Relaxed), 1093);
        // 일감 하나가 죽어도 멈추지 않고 나머지를 마친다.
        let seen = AtomicU64::new(0);
        run((0..50u32).collect(), 4, &AtomicBool::new(false), |n| {
            if n == 7 {
                panic!("시험용");
            }
            seen.fetch_add(1, Ordering::Relaxed);
            Vec::new()
        });
        assert_eq!(seen.load(Ordering::Relaxed), 49);
        // 멈추라고 하면 더 하지 않는다.
        let seen = AtomicU64::new(0);
        run(vec![0u32], 8, &AtomicBool::new(true), |_| {
            seen.fetch_add(1, Ordering::Relaxed);
            vec![1, 1]
        });
        assert_eq!(seen.load(Ordering::Relaxed), 0);
    }
}
