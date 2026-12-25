//! GitHub 릴리스로 하는 자체 업데이트.
//!
//! - [`check`]: 최신 릴리스를 읽어 지금 것보다 새 버전이면 돌려준다. 보내는 정보는 없다(읽기만 한다).
//! - [`install`]: (Windows · macOS) 실행 파일을 옆에 내려받아, 릴리스에 함께 올린 `<파일>.sha256` 과 같을 때만 바꿔 넣고 새로 띄운다.
//! - [`sweep`]: 지난 업데이트가 남긴 옛 실행 파일을 치운다 — 시작할 때 한 번 부른다.
//! - [`card`](기능 `egui`): 새 버전 알림 카드.
//!
//! 통신은 운영체제에 든 `curl` 을 쓴다(Windows 10 이상 · macOS 기본) — TLS 라이브러리를 끌어오지 않는다.
//!
//! 릴리스 규칙: 태그 `v1.2.3`, 자산 `<asset>` 과 `<asset>.sha256`(첫 낱말이 16진 SHA-256).
//! 운영체제마다 자산 이름을 달리해 한 릴리스에 함께 올린다(예: `MyApp.exe`, `MyApp-macos-arm64`) — 앱이 [`Source::asset`] 을 골라 준다.

#[cfg(feature = "egui")]
pub mod card;

use std::path::{Path, PathBuf};
use std::process::Command;

/// 어디서 받는가.
#[derive(Debug, Clone, Copy)]
pub struct Source {
    /// `소유자/저장소`.
    pub repo: &'static str,
    /// 릴리스에 올린 실행 파일 이름(예: `MyApp.exe`).
    pub asset: &'static str,
}

impl Source {
    pub fn repo_url(&self) -> String {
        format!("https://github.com/{}", self.repo)
    }
}

/// 릴리스 한 건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// `v` 없는 버전(`1.2.3`).
    pub version: String,
    /// 게시일(`YYYY-MM-DD`).
    pub published: Option<String>,
    /// 릴리스 노트(Markdown 원문).
    pub notes: String,
    /// 릴리스 페이지.
    pub page: String,
    /// 실행 파일 크기.
    pub size: Option<u64>,
    /// 해시 파일이 함께 올라와 있는가 — 없으면 자동 설치하지 않는다.
    pub has_sum: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    /// 내려받지 못했다.
    Download,
    /// 해시가 없거나 다르다 — 설치하지 않았다.
    Mismatch,
    /// 실행 파일을 바꾸지 못했다(쓰기 권한 등).
    Replace(String),
    /// 새 실행 파일을 띄우지 못했다.
    Launch(String),
    /// 이 운영체제에서는 자동 설치를 하지 않는다.
    Unsupported,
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

/// `v1.2.3` · `…/releases/tag/v1.2.3` 에서 `1.2.3`. 숫자와 점만 받는다.
pub fn tag_version(tag: &str) -> Option<String> {
    let tag = tag.trim();
    let tag = tag.rsplit("/releases/tag/").next().filter(|_| tag.contains("/releases/tag/")).unwrap_or(tag);
    let v = tag.trim_start_matches('v');
    (!v.is_empty() && !tag.contains('/') && v.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))).then(|| v.to_string())
}

fn parts(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// `latest` 가 `current` 보다 새 버전인가.
pub fn newer(latest: &str, current: &str) -> bool {
    parts(latest) > parts(current)
}

/// GitHub API 응답(최신 릴리스 JSON)을 읽는다.
pub fn parse_release(src: &Source, json: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let version = tag_version(v.get("tag_name")?.as_str()?)?;
    let assets = v.get("assets").and_then(|a| a.as_array()).cloned().unwrap_or_default();
    let named = |name: &str| assets.iter().find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name));
    Some(Release {
        page: format!("{}/releases/tag/v{version}", src.repo_url()),
        published: v.get("published_at").and_then(|d| d.as_str()).and_then(|d| d.get(..10)).map(str::to_string),
        notes: v.get("body").and_then(|b| b.as_str()).unwrap_or("").to_string(),
        size: named(src.asset).and_then(|a| a.get("size")).and_then(|s| s.as_u64()),
        has_sum: named(&format!("{}.sha256", src.asset)).is_some(),
        version,
    })
}

/// 최신 릴리스. API 가 막히면(횟수 제한 등) 「최신 릴리스」 주소가 넘어가는 태그만 읽는다 — 이때는 노트가 없다.
pub fn latest(src: &Source) -> Option<Release> {
    let api = format!("https://api.github.com/repos/{}/releases/latest", src.repo);
    let out = curl().args(["-fsSL", "-m", "10", "-H", "Accept: application/vnd.github+json", "-A", "ghupdate"]).arg(api).output().ok();
    if let Some(found) = out.filter(|o| o.status.success()).and_then(|o| parse_release(src, &String::from_utf8_lossy(&o.stdout))) {
        return Some(found);
    }
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let out = curl().args(["-sIL", "-m", "10", "-o", null, "-w", "%{url_effective}"]).arg(format!("{}/releases/latest", src.repo_url())).output().ok()?;
    let version = tag_version(&String::from_utf8_lossy(&out.stdout))?;
    // 해시 파일은 설치할 때 다시 확인한다.
    Some(Release { page: format!("{}/releases/tag/v{version}", src.repo_url()), version, published: None, notes: String::new(), size: None, has_sum: true })
}

/// 지금 것보다 새 버전이 있으면 그 릴리스. 인터넷이 없거나 알 수 없으면 None — 조용히 넘어간다.
pub fn check(src: &Source, current: &str) -> Option<Release> {
    latest(src).filter(|r| newer(&r.version, current))
}

fn side(exe: &Path, ext: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{ext}"));
    exe.with_file_name(name)
}

/// 지난 업데이트가 남긴 파일(`.old` · `.new`)을 치운다.
pub fn sweep() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(side(&exe, "old"));
        let _ = std::fs::remove_file(side(&exe, "new"));
    }
}

/// 자동 설치를 할 수 있는가 — Windows 나 macOS 이고, 실행 파일이 든 폴더에 쓸 수 있다.
pub fn can_install() -> bool {
    if !cfg!(any(windows, target_os = "macos")) {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let probe = side(&exe, "probe");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// 새 버전을 내려받아 바꿔 넣고 새로 띄운다. 성공하면 부른 쪽이 프로그램을 닫는다.
#[cfg(any(windows, target_os = "macos"))]
pub fn install(src: &Source, release: &Release) -> Result<(), InstallError> {
    use std::fs;
    let exe = std::env::current_exe().map_err(|e| InstallError::Replace(e.to_string()))?;
    let (new, old) = (side(&exe, "new"), side(&exe, "old"));
    let base = format!("{}/releases/download/v{}/{}", src.repo_url(), release.version, src.asset);
    let fail = |why: InstallError| {
        let _ = fs::remove_file(&new);
        Err(why)
    };

    let got = curl().args(["-fsSL", "-m", "300", "-o"]).arg(&new).arg(&base).status();
    if !got.is_ok_and(|s| s.success()) {
        return fail(InstallError::Download);
    }
    // 릴리스에 함께 올린 해시와 같을 때만 쓴다 — 받다가 끊겼거나 다른 파일이면 버린다.
    let want = curl().args(["-fsSL", "-m", "30"]).arg(format!("{base}.sha256")).output().ok().filter(|o| o.status.success());
    let want = want.map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().next().unwrap_or("").to_lowercase()).unwrap_or_default();
    let have = sha256(&new).unwrap_or_default();
    if want.len() != 64 || want != have {
        return fail(InstallError::Mismatch);
    }

    // 내려받은 파일에는 실행 권한이 없다(macOS).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = fs::set_permissions(&new, fs::Permissions::from_mode(0o755)) {
            return fail(InstallError::Replace(e.to_string()));
        }
    }
    // 실행 중인 파일은 덮어쓸 수 없지만 이름은 바꿀 수 있다. 새 파일을 못 넣으면 되돌린다.
    let _ = fs::remove_file(&old);
    if let Err(e) = fs::rename(&exe, &old) {
        return fail(InstallError::Replace(e.to_string()));
    }
    if let Err(e) = fs::rename(&new, &exe) {
        let _ = fs::rename(&old, &exe);
        return fail(InstallError::Replace(e.to_string()));
    }
    Command::new(&exe).spawn().map_err(|e| InstallError::Launch(e.to_string()))?;
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn install(_src: &Source, _release: &Release) -> Result<(), InstallError> {
    Err(InstallError::Unsupported)
}

/// 파일의 SHA-256(16진 소문자) — macOS 에 든 `shasum` 으로 잰다.
#[cfg(target_os = "macos")]
pub fn sha256(path: &Path) -> Option<String> {
    let out = Command::new("shasum").args(["-a", "256"]).arg(path).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let hash = text.split_whitespace().next()?.to_lowercase();
    (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then_some(hash)
}

/// 파일의 SHA-256(16진 소문자) — Windows 에 든 `certutil` 로 잰다.
#[cfg(windows)]
pub fn sha256(path: &Path) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = Command::new("certutil").arg("-hashfile").arg(path).arg("SHA256").creation_flags(0x0800_0000).output().ok()?;
    // 둘째 줄이 해시다(판에 따라 두 글자씩 띄어 쓴다).
    let text = String::from_utf8_lossy(&out.stdout);
    let hash: String = text.lines().nth(1)?.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
    (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then_some(hash)
}

/// 릴리스 노트(Markdown)를 그림 · 링크 없는 줄글로 — 제목은 그대로, 목록은 「•」.
pub fn plain_notes(md: &str) -> String {
    let mut out = String::new();
    for line in md.lines() {
        let line = line.trim_end();
        let (indent, body) = line.split_at(line.len() - line.trim_start().len());
        let body = body.trim_start_matches('#').trim_start();
        let body = match body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
            Some(item) => format!("• {item}"),
            None => body.to_string(),
        };
        if body.starts_with("![") {
            continue;
        }
        let body = body.replace("**", "").replace('`', "");
        out.push_str(indent);
        out.push_str(&unlink(&body));
        out.push('\n');
    }
    out.trim().to_string()
}

/// `[글](주소)` → `글`.
fn unlink(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let Some(mid) = rest[open..].find("](") else { break };
        let Some(close) = rest[open + mid..].find(')') else { break };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..open + mid]);
        rest = &rest[open + mid + close + 1..];
    }
    out.push_str(rest);
    out
}

/// 바이트 → `6.7 MB`.
pub fn size_text(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: Source = Source { repo: "someone/App", asset: "App.exe" };

    #[test]
    fn reads_and_compares_versions() {
        assert_eq!(tag_version("https://github.com/someone/App/releases/tag/v1.2.3\n").as_deref(), Some("1.2.3"));
        assert_eq!(tag_version("v2.0.10").as_deref(), Some("2.0.10"));
        // 릴리스가 없으면 태그 주소로 넘어가지 않는다.
        assert_eq!(tag_version("https://github.com/someone/App/releases"), None);
        assert_eq!(tag_version("https://example.com/releases/tag/v1.x"), None);
        assert!(newer("1.0.1", "1.0.0") && newer("1.10.0", "1.9.9") && newer("2.0", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0") && !newer("0.9.9", "1.0.0"));
    }

    #[test]
    fn reads_the_api_answer() {
        let json = r###"{"tag_name":"v1.4.0","published_at":"2026-12-25T10:00:00Z","body":"## 바뀐 점\n- **빠름**\n- [문서](https://x.y)",
            "assets":[{"name":"App.exe","size":7025152},{"name":"App.exe.sha256","size":80}]}"###;
        let r = parse_release(&SRC, json).unwrap();
        assert_eq!((r.version.as_str(), r.published.as_deref(), r.size, r.has_sum), ("1.4.0", Some("2026-12-25"), Some(7025152), true));
        assert_eq!(r.page, "https://github.com/someone/App/releases/tag/v1.4.0");
        assert_eq!(plain_notes(&r.notes), "바뀐 점\n• 빠름\n• 문서");
        assert!(parse_release(&SRC, r#"{"message":"rate limit"}"#).is_none());
        let bare = parse_release(&SRC, r#"{"tag_name":"v2.0.0","assets":[{"name":"App.exe","size":1}]}"#).unwrap();
        assert!(!bare.has_sum && bare.published.is_none());
        assert_eq!(size_text(7025152), "6.7 MB");
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn hashes_a_file() {
        let p = std::env::temp_dir().join(format!("ghupdate-hash-{}.bin", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256(&p).as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        let _ = std::fs::remove_file(&p);
    }
}
