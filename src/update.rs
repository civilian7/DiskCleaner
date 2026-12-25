//! 새 버전 확인과 설치 — 공용 크레이트 `ghupdate`(GitHub 릴리스)에 이 앱의 재료를 넣는다.

pub use ghupdate::{InstallError, Release};

/// 릴리스에 올린 실행 파일 이름 — 운영체제마다 다르다. macOS 는 Apple Silicon 용만 올린다(Intel 맥은 릴리스 페이지를 열게 된다).
const ASSET: &str = if cfg!(windows) {
    "DiskCleaner.exe"
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    "DiskCleaner-macos-arm64"
} else {
    "DiskCleaner-unsupported"
};

pub const SOURCE: ghupdate::Source = ghupdate::Source { repo: "civilian7/DiskCleaner", asset: ASSET };
pub const REPO_URL: &str = "https://github.com/civilian7/DiskCleaner";

/// 지금 이 프로그램의 버전. (화면 자동 점검용 빌드에서만 환경 변수로 바꿀 수 있다 — 업데이트 흐름을 시험한다.)
pub fn current() -> String {
    #[cfg(feature = "uia")]
    if let Ok(v) = std::env::var("DISKCLEANER_AS_VERSION") {
        return v;
    }
    env!("CARGO_PKG_VERSION").to_string()
}

pub fn check() -> Option<Release> {
    ghupdate::check(&SOURCE, &current())
}

/// 화면 점검용 가짜 릴리스(`DISKCLEANER_FAKE_UPDATE`).
pub fn fake(version: &str) -> Release {
    Release {
        version: version.to_string(),
        published: Some("2026-12-25".into()),
        notes: "## 바뀐 점\n- 화면 점검용 가짜 릴리스입니다\n- 실제로 내려받을 파일은 없습니다".into(),
        page: format!("{REPO_URL}/releases"),
        size: Some(7_025_152),
        has_sum: true,
    }
}

pub fn install(release: &Release) -> Result<(), String> {
    ghupdate::install(&SOURCE, release).map_err(|e| match e {
        InstallError::Download => crate::i18n::t("내려받지 못했습니다").to_string(),
        InstallError::Mismatch => crate::i18n::t("내려받은 파일이 올바르지 않아 설치하지 않았습니다").to_string(),
        InstallError::Replace(why) | InstallError::Launch(why) => crate::tf!("프로그램 파일을 바꾸지 못했습니다 — {why}", "Could not replace the program file — {why}"),
        InstallError::Unsupported => crate::i18n::t("이 운영체제에서는 자동으로 설치하지 않습니다").to_string(),
    })
}
