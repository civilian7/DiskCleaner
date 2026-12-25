//! 새 버전 확인과 설치 — GitHub 릴리스를 본다.
//!
//! 확인은 「최신 릴리스」 주소가 어느 태그로 넘어가는지만 읽는다(내려받는 것이 없다).
//! 설치는 Windows 에서만 한다: 새 실행 파일을 옆에 내려받아 해시를 맞춰 본 뒤에만 바꿔 넣는다.

use std::path::PathBuf;
use std::process::Command;

pub const REPO_URL: &str = "https://github.com/civilian7/DiskCleaner";

/// 지금 이 프로그램의 버전. (화면 자동 점검용 빌드에서만 환경 변수로 바꿀 수 있다 — 업데이트 흐름을 시험한다.)
pub fn current() -> String {
    #[cfg(feature = "uia")]
    if let Ok(v) = std::env::var("DISKCLEANER_AS_VERSION") {
        return v;
    }
    env!("CARGO_PKG_VERSION").to_string()
}

pub fn release_page(version: &str) -> String {
    format!("{REPO_URL}/releases/tag/v{version}")
}

fn curl() -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new("curl");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // 콘솔 창을 띄우지 않는다
    }
    cmd
}

/// `…/releases/tag/v1.2.3` 에서 `1.2.3`.
fn tag_version(url: &str) -> Option<String> {
    let tag = url.trim().split("/releases/tag/").nth(1)?;
    let v = tag.trim_start_matches('v');
    (!v.is_empty() && v.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))).then(|| v.to_string())
}

fn parts(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn newer(latest: &str, current: &str) -> bool {
    parts(latest) > parts(current)
}

/// 지금 것보다 새 버전이 있으면 그 버전. 인터넷이 없거나 알 수 없으면 None — 조용히 넘어간다.
pub fn check() -> Option<String> {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let out = curl().args(["-sIL", "-m", "10", "-o", null, "-w", "%{url_effective}"]).arg(format!("{REPO_URL}/releases/latest")).output().ok()?;
    let latest = tag_version(&String::from_utf8_lossy(&out.stdout))?;
    newer(&latest, &current()).then_some(latest)
}

/// 지난 업데이트가 남긴 옛 실행 파일을 치운다.
pub fn sweep() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(side(&exe, "old"));
        let _ = std::fs::remove_file(side(&exe, "new"));
    }
}

fn side(exe: &std::path::Path, ext: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{ext}"));
    exe.with_file_name(name)
}

/// 새 버전을 내려받아 바꿔 넣고 새로 띄운다. 성공하면 부른 쪽이 프로그램을 닫는다.
#[cfg(windows)]
pub fn install(version: &str) -> Result<(), String> {
    use std::fs;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (new, old) = (side(&exe, "new"), side(&exe, "old"));
    let base = format!("{REPO_URL}/releases/download/v{version}/DiskCleaner.exe");
    let fail = |why: String| {
        let _ = fs::remove_file(&new);
        Err(why)
    };

    let got = curl().args(["-fsSL", "-m", "300", "-o"]).arg(&new).arg(&base).status();
    if !got.is_ok_and(|s| s.success()) {
        return fail(crate::i18n::t("내려받지 못했습니다").to_string());
    }
    // 릴리스에 함께 올린 해시와 같을 때만 쓴다 — 받다가 끊겼거나 다른 파일이면 버린다.
    let want = curl().args(["-fsSL", "-m", "30"]).arg(format!("{base}.sha256")).output().ok().filter(|o| o.status.success());
    let want = want.map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().next().unwrap_or("").to_lowercase()).unwrap_or_default();
    let have = sha256(&new).unwrap_or_default();
    if want.len() != 64 || want != have {
        return fail(crate::i18n::t("내려받은 파일이 올바르지 않아 설치하지 않았습니다").to_string());
    }

    // 실행 중인 파일은 덮어쓸 수 없지만 이름은 바꿀 수 있다. 새 파일을 못 넣으면 되돌린다.
    let _ = fs::remove_file(&old);
    if let Err(e) = fs::rename(&exe, &old) {
        return fail(crate::tf!("프로그램 파일을 바꾸지 못했습니다 — {e}", "Could not replace the program file — {e}"));
    }
    if let Err(e) = fs::rename(&new, &exe) {
        let _ = fs::rename(&old, &exe);
        return fail(crate::tf!("프로그램 파일을 바꾸지 못했습니다 — {e}", "Could not replace the program file — {e}"));
    }
    Command::new(&exe).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(windows)]
fn sha256(path: &std::path::Path) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = Command::new("certutil").arg("-hashfile").arg(path).arg("SHA256").creation_flags(0x0800_0000).output().ok()?;
    // 둘째 줄이 해시다(판에 따라 두 글자씩 띄어 쓴다).
    let text = String::from_utf8_lossy(&out.stdout);
    let hash: String = text.lines().nth(1)?.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
    (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then_some(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_compares_versions() {
        assert_eq!(tag_version("https://github.com/civilian7/DiskCleaner/releases/tag/v1.2.3\n").as_deref(), Some("1.2.3"));
        // 릴리스가 없으면 태그 주소로 넘어가지 않는다.
        assert_eq!(tag_version("https://github.com/civilian7/DiskCleaner/releases"), None);
        assert_eq!(tag_version("https://example.com/releases/tag/v1.x"), None);
        assert!(newer("1.0.1", "1.0.0") && newer("1.10.0", "1.9.9") && newer("2.0", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0") && !newer("0.9.9", "1.0.0"));
    }

    #[cfg(windows)]
    #[test]
    fn hashes_a_file() {
        let p = std::env::temp_dir().join(format!("dc-hash-{}.bin", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256(&p).as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        let _ = std::fs::remove_file(&p);
    }
}
