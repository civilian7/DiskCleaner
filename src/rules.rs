//! 무엇이 「지워도 되는 것」인지 정하는 규칙.
//!
//! 폴더 이름만으로는 판단하지 않는다 — `target`·`build`·`obj` 같은 이름은 흔해서,
//! 옆에 `Cargo.toml`·`build.gradle`·`*.csproj` 같은 표지가 있을 때만 후보로 잡는다.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    /// 다시 빌드하면 생기는 것
    Build = 0,
    /// 다시 내려받으면 생기는 것
    Package = 1,
    /// 임시 파일 · 덤프
    Temp = 2,
    /// 휴지통
    Trash = 3,
    /// 큰 파일 (참고용)
    Large = 4,
}

pub const KIND_COUNT: usize = 5;

pub const KIND_TITLES: [&str; KIND_COUNT] = [
    "빌드 산출물 · 캐시",
    "패키지 (다시 내려받아야 함)",
    "임시 파일 · 덤프",
    "휴지통",
    "큰 파일 (참고용)",
];

#[derive(Clone, Copy)]
pub struct Hit {
    pub kind: Kind,
    pub note: &'static str,
    /// 「추천 선택」에 들어가는가 — 잃을 것이 없는 것만 true.
    pub recommended: bool,
    /// 앱에서 지울 수 없게 잠그는가 (가상 디스크 등).
    pub locked: bool,
    /// 0 이면 통째로. 아니면 그 폴더 안에서 이 날수보다 오래 그대로인 파일만 대상이다.
    pub older_days: u32,
}

fn hit(kind: Kind, note: &'static str, recommended: bool) -> Option<Hit> {
    Some(Hit { kind, note, recommended, locked: false, older_days: 0 })
}

fn has(dir: &Path, name: &str) -> bool {
    dir.join(name).is_file()
}

fn has_any(dir: &Path, names: &[&str]) -> bool {
    names.iter().any(|n| has(dir, n))
}

/// `dir` 바로 아래(또는 한 단계 아래)에 확장자가 `ext` 인 파일이 있는가. 많이 훑지 않는다.
pub(crate) fn has_ext(dir: &Path, ext: &str, depth: u32) -> bool {
    let Ok(rd) = fs::read_dir(dir) else { return false };
    for e in rd.flatten().take(300) {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_file() {
            if e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
                return true;
            }
        } else if ft.is_dir() && depth > 0 && has_ext(&e.path(), ext, depth - 1) {
            return true;
        }
    }
    false
}

/// 폴더가 정리 후보인가. `parent` 는 그 폴더가 든 곳, `full` 은 폴더 자신.
pub fn match_dir(parent: &Path, name: &str, full: &Path) -> Option<Hit> {
    let lower = name.to_ascii_lowercase();
    let node = || has(parent, "package.json");
    let gradle = || {
        has_any(
            parent,
            &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"],
        )
    };

    // 사용자 폴더 · 드라이브 바로 아래의 폴더는 이름으로 판정하지 않는다 — 거기 잘못 놓인 package.json 하나 때문에
    // `~/.cache`(모델 · 도구 자료가 모이는 곳) 같은 폴더가 통째로 「추천」이 되는 일을 막는다.
    let top = parent.parent().is_none() || home_dir().is_some_and(|h| crate::scan::path_key(h) == crate::scan::path_key(parent));
    match if top { "" } else { lower.as_str() } {
        "target" => {
            if has(parent, "Cargo.toml") || has(full, ".rustc_info.json") || has(full, "CACHEDIR.TAG") {
                return hit(Kind::Build, "Rust 빌드 결과 — cargo build 로 다시 생김", false);
            }
            if has(parent, "pom.xml") {
                return hit(Kind::Build, "Maven 빌드 결과 — mvn package 로 다시 생김", false);
            }
            if has(parent, "build.sbt") || parent.file_name().is_some_and(|n| n == "project") {
                if has(parent, "build.sbt") || has(parent, "build.properties") {
                    return hit(Kind::Build, "sbt(Scala) 빌드 결과", false);
                }
            }
        }
        "node_modules" => {
            if node() {
                return hit(Kind::Package, "npm 패키지 — npm/pnpm install 로 다시 받음", false);
            }
        }
        ".next" | ".nuxt" | ".turbo" | ".parcel-cache" | ".svelte-kit" | ".angular" | ".expo" | ".docusaurus" | ".vite" => {
            if node() {
                // 배포에 쓰는 빌드 결과(.next 등)는 추천하지 않는다 — 순수 캐시만 추천.
                let cache = matches!(lower.as_str(), ".turbo" | ".parcel-cache" | ".vite" | ".angular");
                return hit(Kind::Build, if cache { "웹 빌드 캐시 — 다시 생김" } else { "웹 빌드 결과 — 다시 빌드해야 함" }, cache);
            }
        }
        "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" => {
            return hit(Kind::Build, "Python 캐시", true);
        }
        "venv" | ".venv" => {
            if has(full, "pyvenv.cfg") {
                return hit(Kind::Package, "Python 가상환경 — 다시 만들고 패키지를 받아야 함", false);
            }
        }
        "dcu" => {
            if has_ext(full, "dcu", 2) {
                // 추천에서 뺀다 — 소스 없이 DCU 로만 받은 컴포넌트면 다시 만들 수 없다.
                return hit(Kind::Build, "Delphi 컴파일 결과(DCU) — 소스가 있어 다시 빌드할 수 있을 때만", false);
            }
        }
        "__history" | "__recovery" => {
            return hit(Kind::Temp, "Delphi 편집 이력 · 복구 파일", false);
        }
        "obj" => {
            if has_ext(parent, "csproj", 0) || has_ext(parent, "fsproj", 0) || has_ext(parent, "vbproj", 0) {
                return hit(Kind::Build, ".NET 중간 산출물", true);
            }
            if unity(parent) {
                return hit(Kind::Build, "Unity 중간 산출물 — 다시 생김", true);
            }
        }
        ".gradle" => {
            if gradle() {
                return hit(Kind::Build, "Gradle 프로젝트 캐시", true);
            }
        }
        "build" => {
            // 패키지 저장소(pub 캐시)에 든 패키지의 build 는 그 패키지의 일부라 건드리지 않는다.
            let cached = full.components().any(|c| {
                let c = c.as_os_str().to_string_lossy();
                c.eq_ignore_ascii_case(".pub-cache") || c.eq_ignore_ascii_case("pub.dev") || c.eq_ignore_ascii_case("hosted")
            });
            if !cached && (gradle() || has(parent, "pubspec.yaml")) {
                return hit(Kind::Build, "Gradle/Flutter 빌드 결과", false);
            }
        }
        ".dart_tool" => {
            if has(parent, "pubspec.yaml") {
                return hit(Kind::Build, "Dart 도구 캐시", true);
            }
        }
        "buildtrees" | "packages" => {
            if has(parent, ".vcpkg-root") {
                return hit(Kind::Build, "vcpkg 중간 산출물 — installed 는 그대로 남음", true);
            }
        }
        "downloads" => {
            if has(parent, ".vcpkg-root") {
                return hit(Kind::Package, "vcpkg 가 내려받은 소스 압축 파일", false);
            }
        }
        ".pnpm-store" => {
            return hit(Kind::Package, "pnpm 저장소 — 지우면 프로젝트마다 다시 받음", false);
        }
        "deriveddata" => {
            if parent.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Xcode")) {
                return hit(Kind::Build, "Xcode 빌드 결과(DerivedData)", true);
            }
        }
        // 브라우저 엔진(Chromium · Electron — Chrome, Edge, VS Code, Claude 데스크톱 앱 등)의 캐시.
        "code cache" | "gpucache" | "dawncache" | "dawngraphitecache" | "dawnwebgpucache" | "grshadercache" | "shadercache"
        | "graphitedawncache" => {
            if chromium_profile(parent) {
                return hit(Kind::Build, "앱(브라우저 엔진) 캐시 — 그 앱을 닫고 지우세요. 다시 생김", false);
            }
        }
        "cache" => {
            if full.join("Cache_Data").is_dir() && chromium_profile(parent) {
                return hit(Kind::Build, "앱(브라우저 엔진) 캐시 — 그 앱을 닫고 지우세요. 다시 생김", false);
            }
        }
        // ── 루미 · Free Pascal · Lazarus · Delphi ──
        "out" => {
            if has_ext(parent, "lumiproj", 0) || has_any(parent, &["toolchain.lock", "platform.cfg"]) || has_ext(full, "ppu", 2) || has_ext(full, "o", 2) {
                return hit(Kind::Build, "루미 · Free Pascal 컴파일 결과 — 빌드가 돌고 있지 않을 때 지우세요", false);
            }
            if parent.join(".idea").is_dir() {
                return hit(Kind::Build, "IntelliJ 빌드 결과", false);
            }
        }
        ".qualification" => {
            if parent.join("qualification").is_dir() {
                return hit(Kind::Build, "루미 컴파일러 검증 작업 폴더 — 검증이 돌고 있지 않을 때 지우세요", false);
            }
        }
        "lib" => {
            if (has_ext(parent, "lpi", 0) || has_ext(parent, "lpk", 0)) && has_ext(full, "ppu", 2) {
                // 추천에서 뺀다 — 소스 없이 ppu 로만 받은 컴포넌트면 다시 만들 수 없다(DCU 와 같은 사정).
                return hit(Kind::Build, "Lazarus 컴파일 결과(ppu · o) — 소스가 있어 다시 빌드할 수 있을 때만", false);
            }
        }
        "backup" => {
            if has_ext(parent, "lpi", 0) || has_ext(parent, "lpk", 0) {
                return hit(Kind::Temp, "Lazarus 편집 백업", false);
            }
        }
        "win32" | "win64" | "win64x" | "osx64" | "osxarm64" | "linux64" | "android" | "android64" | "iosdevice64" => {
            if has_ext(parent, "dproj", 0) {
                return hit(Kind::Build, "Delphi 플랫폼별 빌드 결과 — 다시 빌드하면 생김", false);
            }
        }
        // ── Visual Studio · .NET ──
        "bin" => {
            if has_ext(parent, "csproj", 0) || has_ext(parent, "fsproj", 0) || has_ext(parent, "vbproj", 0) {
                return hit(Kind::Build, ".NET 빌드 결과", false);
            }
        }
        ".vs" => {
            return hit(Kind::Build, "Visual Studio 작업 캐시(IntelliSense DB 등) — 다시 생김", false);
        }
        "ipch" => {
            if !(has_ext(full, "ipch", 2) || has_ext(full, "pch", 2)) {
                return None;
            }
            return hit(Kind::Build, "Visual C++ 미리 컴파일된 헤더 캐시", true);
        }
        "debug" | "release" | "x64" | "x86" | "arm64" => {
            if has_ext(parent, "vcxproj", 0) {
                return hit(Kind::Build, "Visual C++ 빌드 결과", false);
            }
        }
        "componentmodelcache" => {
            return hit(Kind::Build, "Visual Studio 구성 요소 캐시 — 다시 생김", true);
        }
        // ── 편집기 · IDE ──
        "cacheddata" | "cachedextensionvsixs" | "cachedextensions" | "cachedprofilesdata" => {
            if chromium_profile(parent) {
                return hit(Kind::Build, "VS Code 계열 편집기 캐시 — 편집기를 닫고 지우세요", false);
            }
        }
        "caches" | "log" | "tmp" => {
            // …/JetBrains/<제품>/caches
            let jetbrains = parent.parent().and_then(|p| p.file_name()).is_some_and(|n| n.eq_ignore_ascii_case("JetBrains"));
            if jetbrains {
                return if lower == "caches" {
                    hit(Kind::Build, "JetBrains IDE 캐시 — 지우면 프로젝트를 다시 색인함", false)
                } else {
                    hit(Kind::Temp, "JetBrains IDE 로그 · 임시 파일", true)
                };
            }
            // …/Google/AndroidStudio<버전>/caches
            let studio = parent.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("androidstudio"))
                && parent.parent().and_then(|p| p.file_name()).is_some_and(|n| n.eq_ignore_ascii_case("Google"));
            if studio {
                return if lower == "caches" {
                    hit(Kind::Build, "Android Studio 캐시 — 지우면 프로젝트를 다시 색인함. Android Studio 를 닫고 지우세요", false)
                } else {
                    hit(Kind::Temp, "Android Studio 로그 · 임시 파일", true)
                };
            }
        }
        // ── Python ──
        ".tox" | ".nox" => {
            return hit(Kind::Build, "Python 시험 환경(tox · nox) — 다시 만들어짐", false);
        }
        ".ipynb_checkpoints" | ".hypothesis" => {
            return hit(Kind::Build, "Python 도구 캐시(Jupyter 체크포인트 · Hypothesis)", false);
        }
        // ── JavaScript ──
        ".cache" | ".nyc_output" => {
            if node() {
                return hit(Kind::Build, "웹 도구 캐시", true);
            }
        }
        "coverage" => {
            if node() && (has(full, "lcov.info") || full.join("lcov-report").is_dir()) {
                return hit(Kind::Build, "시험 커버리지 보고서 — 다시 돌리면 생김", false);
            }
        }
        "bower_components" => {
            if has(parent, "bower.json") {
                return hit(Kind::Package, "Bower 패키지 — 다시 받아야 함", false);
            }
        }
        // ── Zig · Swift · Haskell · Elixir ──
        "zig-cache" | ".zig-cache" => {
            return hit(Kind::Build, "Zig 빌드 캐시", true);
        }
        "zig-out" => {
            if has(parent, "build.zig") {
                return hit(Kind::Build, "Zig 빌드 결과", false);
            }
        }
        ".build" => {
            if has(parent, "Package.swift") {
                return hit(Kind::Build, "Swift 패키지 빌드 결과", false);
            }
        }
        "dist-newstyle" | ".stack-work" => {
            return hit(Kind::Build, "Haskell 빌드 결과(cabal · stack)", false);
        }
        "_build" => {
            if has(parent, "mix.exs") || has(parent, "dune-project") {
                return hit(Kind::Build, "Elixir · OCaml 빌드 결과", false);
            }
        }
        "deps" => {
            if has(parent, "mix.exs") {
                return hit(Kind::Package, "Elixir 의존성 — mix deps.get 으로 다시 받음", false);
            }
        }
        // ── 게임 엔진 ──
        "library" => {
            if unity(parent) {
                return hit(Kind::Build, "Unity 가져오기 캐시 — 지우면 다음에 열 때 에셋을 모두 다시 가져옴(오래 걸림)", false);
            }
        }
        "temp" | "logs" => {
            if unity(parent) {
                return hit(Kind::Temp, "Unity 임시 파일 · 로그", true);
            }
        }
        "intermediate" | "deriveddatacache" => {
            if has_ext(parent, "uproject", 0) {
                return hit(Kind::Build, "Unreal 중간 산출물 · 캐시 — 다시 생김", false);
            }
        }
        ".godot" => {
            if has(parent, "project.godot") {
                return hit(Kind::Build, "Godot 가져오기 캐시 — 다시 생김", false);
            }
        }
        // ── Android · 인프라 · 그 밖의 언어 ──
        ".cxx" | ".kotlin" => {
            if gradle() {
                return hit(Kind::Build, "Android 네이티브 · Kotlin 빌드 캐시", true);
            }
        }
        ".terraform" => {
            if has_ext(parent, "tf", 0) {
                return hit(Kind::Package, "Terraform 프로바이더 — terraform init 으로 다시 받음", false);
            }
        }
        "vendor" => {
            if has(parent, "composer.json") && has(full, "autoload.php") {
                return hit(Kind::Package, "PHP(Composer) 패키지 — composer install 로 다시 받음", false);
            }
        }
        "pods" => {
            if has(parent, "Podfile") {
                return hit(Kind::Package, "CocoaPods 패키지 — pod install 로 다시 받음", false);
            }
        }
        _ => {}
    }

    // 이름이 target 이 아닌 Rust 빌드 폴더(여러 프로젝트가 같이 쓰는 CARGO_TARGET_DIR 등).
    if has(full, ".rustc_info.json") {
        return hit(Kind::Build, "Rust 빌드 폴더(공유 target) — 이 폴더를 쓰는 빌드가 없을 때 지우세요", false);
    }

    // 소스 밖에 둔 CMake 빌드 폴더. 소스 폴더에서 바로 빌드한 것은 건드리지 않는다.
    if has(full, "CMakeCache.txt") && !has(full, "CMakeLists.txt") {
        return hit(Kind::Build, "CMake 빌드 폴더 — 확인하고 지우세요", false);
    }
    None
}

/// `dir` 이 Unity 프로젝트인가.
fn unity(dir: &Path) -> bool {
    dir.join("Assets").is_dir() && dir.join("ProjectSettings").is_dir()
}

/// `dir` 이 브라우저 엔진의 프로필(또는 그 앱의 데이터 폴더)인가.
fn chromium_profile(dir: &Path) -> bool {
    has_any(dir, &["Preferences", "Local State"]) || dir.parent().is_some_and(|up| has(up, "Local State"))
}

/// 자리가 정해진 정리 대상 — 이름이 아니라 경로로 판단한다(사용자 임시 폴더, 도구 캐시, 에이전트 작업 파일).
pub struct Known {
    pub path: PathBuf,
    pub hit: Hit,
}

fn home_dir() -> Option<&'static PathBuf> {
    static HOME: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    HOME.get_or_init(|| env_dir(if cfg!(windows) { "USERPROFILE" } else { "HOME" })).as_ref()
}

fn env_dir(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// 이 컴퓨터에서 자리가 정해진 정리 대상. 없는 경로가 섞여도 된다(검사 때 만나지 않을 뿐이다).
/// 환경 변수가 가리키는 임시 폴더가 정말 임시 폴더 같은가. TEMP 를 작업 폴더나 드라이브로 돌려 둔 컴퓨터에서
/// 그 폴더의 오래된 파일을 통째로 「추천」으로 잡지 않도록, 이름이 temp · tmp 이거나 시스템의 임시 자리일 때만 받는다.
fn temp_like(path: &Path) -> bool {
    if path.parent().is_none() {
        return false;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let text = path.to_string_lossy().to_ascii_lowercase().replace('\\', "/");
    matches!(name.as_str(), "temp" | "tmp") || text.starts_with("/var/folders/") || text.starts_with("/private/var/folders/") || text.starts_with("/tmp")
}

pub fn known_locations() -> Vec<Known> {
    let mut v: Vec<Known> = Vec::new();
    let mut add = |path: Option<PathBuf>, kind: Kind, note: &'static str, recommended: bool, older_days: u32, locked: bool| {
        if let Some(path) = path {
            v.push(Known { path, hit: Hit { kind, note, recommended, locked, older_days } });
        }
    };
    let home = env_dir(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let sub = |base: &Option<PathBuf>, rel: &str| base.as_ref().map(|b| rel.split('/').fold(b.clone(), |p, part| p.join(part)));

    // ── 임시 폴더 · 오류 기록 — Windows 「디스크 정리」와 같은 기준(7일 넘게 바뀌지 않은 것만) ──
    const TEMP: &str = "임시 폴더 — 7일 넘게 바뀌지 않은 파일만(에이전트 · 빌드 도구가 남긴 작업 파일 포함)";
    if cfg!(windows) {
        let local = env_dir("LOCALAPPDATA");
        let win = env_dir("SystemRoot");
        let data = env_dir("ProgramData");
        add(env_dir("TEMP").filter(|p| temp_like(p)).or_else(|| sub(&local, "Temp")), Kind::Temp, TEMP, true, 7, false);
        add(sub(&win, "Temp"), Kind::Temp, "Windows 임시 폴더 — 7일 넘은 파일만(관리자 권한이 있어야 지워짐)", true, 7, false);
        add(sub(&local, "CrashDumps"), Kind::Temp, "프로그램 오류 덤프 — 7일 넘은 것만", true, 7, false);
        add(sub(&local, "Microsoft/Windows/WER"), Kind::Temp, "Windows 오류 보고 파일 — 7일 넘은 것만", true, 7, false);
        add(sub(&data, "Microsoft/Windows/WER"), Kind::Temp, "Windows 오류 보고 파일 — 7일 넘은 것만", true, 7, false);
        add(sub(&win, "Minidump"), Kind::Temp, "시스템 오류 덤프 — 7일 넘은 것만(관리자 권한 필요)", true, 7, false);
        add(sub(&win, "LiveKernelReports"), Kind::Temp, "시스템 오류 덤프 — 7일 넘은 것만(관리자 권한 필요)", true, 7, false);
        // Windows 가 직접 관리하는 것 — 여기서는 크기만 보여 주고 지우지 않는다.
        const BY_WINDOWS: &str = "Windows가 관리 — 아래 「Windows 디스크 정리」에서 「시스템 파일 정리」로 지우세요";
        add(sub(&win, "SoftwareDistribution/Download"), Kind::Temp, BY_WINDOWS, false, 0, true);
        add(env_dir("SystemDrive").map(|d| PathBuf::from(format!("{}\\Windows.old", d.display()))), Kind::Temp, BY_WINDOWS, false, 0, true);

        // ── 패키지 관리자 캐시 ──
        add(sub(&local, "npm-cache"), Kind::Build, "npm 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&local, "pnpm-cache"), Kind::Build, "pnpm 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&local, "pnpm/store"), Kind::Package, "pnpm 저장소 — 지우면 프로젝트마다 다시 받음", false, 0, false);
        add(sub(&local, "Yarn/Cache"), Kind::Build, "Yarn 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&local, "pip/Cache"), Kind::Build, "pip 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&local, "uv/cache"), Kind::Build, "uv 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&local, "pypoetry/Cache"), Kind::Build, "Poetry 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&local, "go-build"), Kind::Build, "Go 빌드 캐시 — 다시 생김", true, 0, false);
        // 추천에서 뺀다 — 이 폴더에는 캐시와 함께 프로그램이 저장한 자료(location_data)도 들어 있다.
        add(sub(&local, "deno"), Kind::Build, "Deno 캐시 — 프로그램이 저장한 자료(location_data)도 들어 있음. 확인하고 지우세요", false, 0, false);
        add(sub(&local, "zig"), Kind::Build, "Zig 전역 캐시", true, 0, false);
        add(sub(&local, "NuGet/v3-cache"), Kind::Build, "NuGet 내려받기 캐시", true, 0, false);
        add(sub(&local, "NuGet/plugins-cache"), Kind::Build, "NuGet 플러그인 캐시", true, 0, false);
        add(sub(&local, "Composer"), Kind::Build, "Composer(PHP) 캐시", true, 0, false);
        add(sub(&local, "ccache"), Kind::Build, "ccache 컴파일 캐시", true, 0, false);
        add(sub(&local, "Mozilla/sccache"), Kind::Build, "sccache 컴파일 캐시", true, 0, false);
        add(sub(&local, "electron/Cache"), Kind::Build, "Electron 내려받기 캐시", true, 0, false);
        add(sub(&local, "electron-builder/Cache"), Kind::Build, "electron-builder 캐시", true, 0, false);
        add(sub(&local, "node-gyp/Cache"), Kind::Build, "node-gyp 헤더 캐시", true, 0, false);
        add(sub(&local, "Pub/Cache"), Kind::Package, "Dart · Flutter 패키지 저장소 — 지우면 다시 받음", false, 0, false);
        add(sub(&local, "vcpkg/archives"), Kind::Build, "vcpkg 빌드 결과 보관 — 지우면 다음 설치 때 다시 빌드함", false, 0, false);
        add(sub(&local, "ms-playwright"), Kind::Package, "Playwright 브라우저 — 지우면 다시 받음", false, 0, false);
        add(sub(&local, "Cypress/Cache"), Kind::Package, "Cypress 실행 파일 — 지우면 다시 받음", false, 0, false);
    } else {
        add(env_dir("TMPDIR").filter(|p| temp_like(p)), Kind::Temp, TEMP, true, 7, false);
        add(sub(&home, ".npm/_cacache"), Kind::Build, "npm 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&home, "Library/Caches/pip"), Kind::Build, "pip 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&home, "Library/Caches/Yarn"), Kind::Build, "Yarn 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&home, "Library/pnpm/store"), Kind::Package, "pnpm 저장소 — 지우면 프로젝트마다 다시 받음", false, 0, false);
        add(sub(&home, "Library/Caches/go-build"), Kind::Build, "Go 빌드 캐시 — 다시 생김", true, 0, false);
        add(sub(&home, "Library/Caches/CocoaPods"), Kind::Build, "CocoaPods 캐시", true, 0, false);
        add(sub(&home, "Library/Caches/Homebrew"), Kind::Build, "Homebrew 내려받기 캐시", true, 0, false);
        add(sub(&home, "Library/Caches/ms-playwright"), Kind::Package, "Playwright 브라우저 — 지우면 다시 받음", false, 0, false);
        add(sub(&home, "Library/Developer/CoreSimulator/Caches"), Kind::Build, "iOS 시뮬레이터 캐시", true, 0, false);
        // ── Xcode ──
        let xcode = sub(&home, "Library/Developer/Xcode");
        add(sub(&xcode, "DerivedData"), Kind::Build, "Xcode 빌드 결과(DerivedData)", true, 0, false);
        for os in ["iOS", "watchOS", "tvOS", "visionOS"] {
            add(sub(&xcode, &format!("{os} DeviceSupport")), Kind::Build, "Xcode 기기 지원 파일 — 기기를 다시 연결하면 생김", false, 0, false);
        }
        add(sub(&xcode, "Archives"), Kind::Build, "Xcode 아카이브 — 배포한 빌드의 기호 파일이 들어 있음. 확인하고 지우세요", false, 0, false);
        add(sub(&xcode, "UserData/Previews"), Kind::Build, "Xcode 미리 보기(SwiftUI Previews) 캐시 — 다시 생김", true, 0, false);
        add(sub(&xcode, "UserData/IB Support"), Kind::Build, "Xcode 인터페이스 빌더 캐시 — 다시 생김", true, 0, false);
        add(sub(&xcode, "DocumentationCache"), Kind::Build, "Xcode 문서 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&home, "Library/Caches/com.apple.dt.Xcode"), Kind::Build, "Xcode 캐시 — Xcode 를 닫고 지우세요", false, 0, false);
        add(sub(&home, "Library/Developer/CoreSimulator/Devices"), Kind::Package, "iOS 시뮬레이터 기기 — 지우면 시뮬레이터의 앱과 자료가 사라짐", false, 0, false);
        add(sub(&home, "Library/Developer/XCPGDevices"), Kind::Build, "Xcode 플레이그라운드용 시뮬레이터 — 다시 생김", true, 0, false);
        add(sub(&home, "Library/Developer/XCTestDevices"), Kind::Build, "Xcode 시험용 시뮬레이터 — 다시 생김", true, 0, false);
        add(sub(&home, "Library/Logs/CoreSimulator"), Kind::Temp, "iOS 시뮬레이터 로그 — 7일 넘은 것만", true, 7, false);
        add(sub(&home, "Library/Caches/org.swift.swiftpm"), Kind::Build, "SwiftPM 캐시 — 필요하면 다시 받음", true, 0, false);
        add(sub(&home, "Library/Caches/org.carthage.CarthageKit"), Kind::Build, "Carthage 캐시 — 필요하면 다시 받음", true, 0, false);
    }

    // ── Rust ──
    let cargo = env_dir("CARGO_HOME").or_else(|| sub(&home, ".cargo"));
    let rustup = env_dir("RUSTUP_HOME").or_else(|| sub(&home, ".rustup"));
    add(sub(&cargo, "registry/src"), Kind::Build, "cargo 가 풀어 놓은 크레이트 소스 — 빌드할 때 다시 풀림", true, 0, false);
    add(sub(&cargo, "registry/cache"), Kind::Package, "cargo 가 내려받은 크레이트 — 지우면 다시 내려받음", false, 0, false);
    add(sub(&cargo, "git/checkouts"), Kind::Build, "cargo 의 git 의존성 작업본 — 빌드할 때 다시 만들어짐", true, 0, false);
    add(sub(&rustup, "downloads"), Kind::Temp, "rustup 이 내려받다 남긴 파일", true, 0, false);
    add(sub(&rustup, "tmp"), Kind::Temp, "rustup 임시 폴더", true, 0, false);

    // ── 그 밖의 개발 도구(운영체제와 상관없이 사용자 폴더 아래) ──
    add(sub(&home, ".gradle/caches"), Kind::Package, "Gradle 의존성 · 빌드 캐시 — 지우면 다시 받고 다시 빌드함", false, 0, false);
    add(sub(&home, ".gradle/daemon"), Kind::Temp, "Gradle 데몬 로그 — 7일 넘은 것만", true, 7, false);
    add(sub(&home, ".gradle/wrapper/dists"), Kind::Package, "Gradle 배포판 — 지우면 다시 받음", false, 0, false);
    add(sub(&home, ".m2/repository"), Kind::Package, "Maven 저장소 — 지우면 의존성을 다시 받음", false, 0, false);
    add(sub(&home, ".nuget/packages"), Kind::Package, "NuGet 패키지 저장소 — 지우면 다시 받음", false, 0, false);
    add(sub(&home, "go/pkg/mod"), Kind::Package, "Go 모듈 저장소 — 지우면 다시 받음", false, 0, false);
    add(sub(&home, ".bun/install/cache"), Kind::Build, "Bun 설치 캐시", true, 0, false);
    add(sub(&home, ".android/cache"), Kind::Build, "Android SDK 도구 캐시", true, 0, false);
    add(sub(&home, ".android/build-cache"), Kind::Build, "Android 빌드 캐시", true, 0, false);
    add(sub(&home, ".android/avd"), Kind::Package, "Android 에뮬레이터 기기(AVD) — 지우면 에뮬레이터의 앱과 자료가 사라짐", false, 0, false);
    add(sub(&home, ".gradle/.tmp"), Kind::Temp, "Gradle 임시 파일 — 7일 넘은 것만", true, 7, false);
    // Android SDK — 환경 변수가 가리키는 곳, 없으면 Android Studio 가 까는 자리.
    let sdk = env_dir("ANDROID_HOME").or_else(|| env_dir("ANDROID_SDK_ROOT")).or_else(|| {
        if cfg!(windows) {
            sub(&env_dir("LOCALAPPDATA"), "Android/Sdk")
        } else if cfg!(target_os = "macos") {
            sub(&home, "Library/Android/sdk")
        } else {
            sub(&home, "Android/Sdk")
        }
    });
    add(sub(&sdk, ".temp"), Kind::Temp, "Android SDK 내려받기 임시 파일", true, 0, false);
    add(sub(&sdk, ".downloadIntermediates"), Kind::Temp, "Android SDK 내려받기 임시 파일", true, 0, false);
    add(sub(&sdk, "system-images"), Kind::Package, "Android 에뮬레이터 시스템 이미지 — 지우면 에뮬레이터를 쓸 때 다시 받음(큼)", false, 0, false);
    add(sub(&sdk, "ndk"), Kind::Package, "Android NDK — 프로젝트가 쓰는 버전은 다시 받아야 함", false, 0, false);
    if cfg!(target_os = "macos") {
        // Android Studio 는 버전마다 폴더를 따로 둔다.
        for (base, kind, note, recommended) in [
            ("Library/Caches/Google", Kind::Build, "Android Studio 캐시 — 지우면 프로젝트를 다시 색인함. Android Studio 를 닫고 지우세요", false),
            ("Library/Logs/Google", Kind::Temp, "Android Studio 로그 · 임시 파일", true),
        ] {
            let Some(dir) = sub(&home, base) else { continue };
            for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
                if e.file_name().to_string_lossy().starts_with("AndroidStudio") {
                    add(Some(e.path()), kind, note, recommended, 0, false);
                }
            }
        }
    }
    add(sub(&home, ".conan2/p"), Kind::Package, "Conan 패키지 저장소 — 지우면 다시 받거나 다시 빌드함", false, 0, false);
    add(sub(&home, ".ccache"), Kind::Build, "ccache 컴파일 캐시", true, 0, false);
    add(sub(&home, ".cache/huggingface"), Kind::Package, "Hugging Face 모델 · 데이터 — 지우면 다시 받음(큼)", false, 0, false);
    add(sub(&home, ".cache/torch"), Kind::Package, "PyTorch 모델 캐시 — 지우면 다시 받음", false, 0, false);
    add(sub(&home, ".cache/puppeteer"), Kind::Package, "Puppeteer 브라우저 — 지우면 다시 받음", false, 0, false);

    // ── 에이전트 — 대화 기록 · 메모리 · 설정 · 스킬은 대상이 아니다 ──
    add(sub(&home, ".claude/shell-snapshots"), Kind::Temp, "Claude Code 셸 상태 사본 — 30일 넘은 것만", false, 30, false);
    add(sub(&home, ".claude/paste-cache"), Kind::Temp, "Claude Code 붙여넣기 보관 — 30일 넘은 것만", false, 30, false);
    add(sub(&home, ".claude/telemetry"), Kind::Temp, "Claude Code 사용 통계 대기 파일 — 30일 넘은 것만", false, 30, false);
    add(sub(&home, ".claude/session-env"), Kind::Temp, "Claude Code 세션 환경 사본 — 30일 넘은 것만", false, 30, false);
    add(
        sub(&home, ".claude/file-history"),
        Kind::Temp,
        "Claude Code 편집 되돌리기용 사본 — 30일 넘은 것만. 지우면 그 세션의 편집을 되돌릴 수 없음",
        false,
        30,
        false,
    );
    add(sub(&home, ".codex/tmp"), Kind::Temp, "Codex 임시 폴더 — 7일 넘은 것만", false, 7, false);
    add(sub(&home, ".codex/cache"), Kind::Build, "Codex 캐시 — 확인하고 지우세요", false, 0, false);
    add(
        sub(&home, ".gemini/tmp"),
        Kind::Temp,
        "Gemini CLI 작업 폴더 — 30일 넘은 것만. 세션 기록 · 체크포인트가 들어 있음",
        false,
        30,
        false,
    );
    v
}

/// 내장 기준의 정리 사유가 드는 분류. 분류와 낱말은 설정 폴더의 `groups.toml` 에서 온다(`crate::groups`).
pub fn group_of(note: &str) -> String {
    crate::groups::of(note)
}

#[cfg(test)]
mod tests {
    /// 내장 기준의 정리 사유는 모두 어느 분류엔가 든다 — 새 기준을 더하고 분류를 빠뜨리면 여기서 걸린다.
    /// 위험으로 판정되는 정리 사유의 수(아래 시험이 지킨다).
    const RISKY_NOTES: usize = 18;

    #[test]
    fn home_and_drive_top_are_not_judged_by_name() {
        use super::{home_dir, match_dir};
        use std::fs;
        let root = std::env::temp_dir().join(format!("dc-top-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("proj").join(".cache")).unwrap();
        fs::write(root.join("proj").join("package.json"), b"{}").unwrap();
        assert!(match_dir(&root.join("proj"), ".cache", &root.join("proj").join(".cache")).is_some());
        if let Some(home) = home_dir() {
            // 사용자 폴더에 package.json 이 있어도 ~/.cache 는 후보가 아니다(파일을 만들지 않고 확인 — 이름만으로 걸리는 것으로).
            assert!(match_dir(home, "__pycache__", &home.join("__pycache__")).is_none());
        }
        let drive = root.ancestors().last().unwrap();
        assert!(match_dir(drive, "__pycache__", &drive.join("__pycache__")).is_none());
        // ipch 는 안에 미리 컴파일된 헤더가 있을 때만.
        fs::create_dir_all(root.join("proj").join("ipch")).unwrap();
        assert!(match_dir(&root.join("proj"), "ipch", &root.join("proj").join("ipch")).is_none());
        fs::write(root.join("proj").join("ipch").join("a.ipch"), b"x").unwrap();
        assert!(match_dir(&root.join("proj"), "ipch", &root.join("proj").join("ipch")).is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn every_builtin_note_has_a_group() {
        let src = include_str!("rules.rs");
        let body = &src[src.find("pub fn match_dir").unwrap()..src.find("pub fn group_of").unwrap()];
        let groups: Vec<&str> = super::CRITERIA.iter().map(|c| c.0).collect();
        let defaults = crate::groups::defaults();
        // 설명에 나오는 분류는 모두 기본 분류 목록에 있어야 한다.
        for g in &groups {
            assert!(defaults.iter().any(|d| d.name == *g), "기본 분류 목록에 없음: {g}");
        }
        let mut seen = 0;
        for line in body.lines().filter(|l| !l.trim_start().starts_with("//")) {
            for lit in line.split('"').skip(1).step_by(2) {
                let korean = lit.chars().any(|c| ('가'..='힣').contains(&c));
                if !korean || lit.contains('{') {
                    continue;
                }
                // 시험은 사용자의 파일이 아니라 기본 분류 목록으로 본다.
                let g = crate::groups::of_in(&defaults, lit);
                assert!(g != "공통" && groups.contains(&g.as_str()), "분류가 없는 정리 사유: {lit}");
                seen += 1;
            }
        }
        assert!(seen > 100, "{seen}");
        // ⚠ 위험 표시는 정리 사유의 낱말로 정한다. 사유를 다듬다가 그 낱말이 빠지면 표시가 조용히 사라지므로,
        // 위험으로 판정되는 사유의 수를 여기 못박아 둔다 — 수가 달라지면 일부러 바꾼 것인지 확인하고 고칠 것.
        let whole = &src[..src.find("#[cfg(test)]").unwrap()];
        let mut risky: Vec<&str> = Vec::new();
        for line in whole.lines().filter(|l| !l.trim_start().starts_with("//")) {
            for lit in line.split('"').skip(1).step_by(2) {
                if lit.chars().any(|c| ('가'..='힣').contains(&c)) && !lit.contains('{') && super::risky(super::Kind::Build, lit) && !risky.contains(&lit) {
                    risky.push(lit);
                }
            }
        }
        assert_eq!(risky.len(), RISKY_NOTES, "위험으로 판정되는 사유:\n{}", risky.join("\n"));
        for note in ["임시 파일 · 덤프", "큰 파일 — 필요한지 확인하고 지우세요", "가상 디스크 — 지우면"] {
            assert_eq!(crate::groups::of_in(&defaults, note), "파일");
        }
    }
}

/// 「최근에 바뀐 폴더」 줄의 제목 — 화면에서 이 줄에 기간 선택을 붙인다.
pub const FRESH_ROW: &str = "최근에 바뀐 폴더";

/// 화면의 「판정 기준」 표 — (분류, 대상, 조건, 추천 선택에 드는가). 위의 규칙을 바꾸면 여기도 맞춘다.
pub const CRITERIA: &[(&str, &str, &str, bool)] = &[
    ("공통", "추천의 원칙", "캐시 · 중간 산출물 · 오래된 임시 파일만 추천함. 빌드 결과, 다시 받아야 하는 것, 되돌릴 수 없는 것은 추천하지 않음", true),
    ("공통", "Windows · Program Files · ProgramData · 설치된 프로그램 폴더", "검사하지 않음 — 프로그램의 일부라 지우면 고장 남. 그 안의 Windows 임시 폴더와 오류 덤프만 확인함", false),
    ("공통", FRESH_ROW, "사용 중일 수 있어 추천하지 않음. 직접 선택하면 지울 수 있음", false),
    ("루미", "out 폴더", "옆에 *.lumiproj 가 있거나, 루미 저장소이거나, 안에 ppu · o 파일이 있을 때. 빌드 중이 아닐 때 지울 것", false),
    ("루미", ".qualification", "옆에 qualification 폴더가 있을 때. 검증 중이 아닐 때 지울 것", false),
    ("루미", "공유 Rust 빌드 폴더(lumi-target 등)", "안에 .rustc_info.json 이 있을 때. 진행 중인 빌드가 없는지 확인할 것", false),
    ("루미", "임시 폴더의 lumi-* 작업 폴더", "7일 넘게 바뀌지 않은 파일만", true),
    ("Rust", "target 폴더", "옆에 Cargo.toml 이 있거나 안에 .rustc_info.json · CACHEDIR.TAG 가 있을 때. 실행 파일이 들어 있고 다시 빌드해야 함", false),
    ("Rust", "~/.cargo/registry/src · git/checkouts · ~/.rustup/downloads · tmp", "빌드할 때 다시 만들어짐", true),
    ("Rust", "~/.cargo/registry/cache", "내려받은 크레이트 — 다시 내려받아야 함", false),
    ("Node", "node_modules", "옆에 package.json 이 있을 때. 다시 설치해야 함", false),
    ("Node", ".turbo · .vite · .angular · .parcel-cache · .cache · .nyc_output", "옆에 package.json 이 있을 때. 캐시라 다시 생김", true),
    ("Node", ".next · .nuxt · .svelte-kit · .expo · .docusaurus · coverage", "빌드 결과와 보고서 — 다시 만들어야 함", false),
    ("Node", "npm · pnpm · Yarn · Bun · node-gyp · Electron 캐시", "사용자 폴더의 캐시 — 필요할 때 다시 받음", true),
    ("Node", "Deno 캐시", "프로그램이 저장한 자료도 들어 있음. 확인하고 지울 것", false),
    ("Node", "pnpm 저장소 · Playwright · Cypress · Puppeteer 브라우저", "다시 받아야 함", false),
    ("에이전트", "임시 폴더의 작업 파일(Claude · Codex 등)", "7일 넘게 바뀌지 않은 파일만", true),
    ("에이전트", "~/.claude 의 shell-snapshots · paste-cache · telemetry · session-env", "30일 넘은 파일만. 확인하고 지울 것", false),
    ("에이전트", "~/.claude/file-history", "30일 넘은 파일만. 지우면 그 편집을 되돌릴 수 없음", false),
    ("에이전트", "~/.codex/tmp", "7일 넘은 파일만. 확인하고 지울 것", false),
    ("에이전트", "~/.codex/cache · ~/.gemini/tmp", "확인하고 지울 것. Gemini 는 세션 기록이 들어 있음", false),
    ("에이전트", "대화 기록 · 메모리 · 설정 · 스킬 · 플러그인", "정리 대상이 아님 — 건드리지 않음", false),
    ("Windows", "임시 폴더(%TEMP% · Windows\\Temp)", "7일 넘게 바뀌지 않은 파일만 — Windows 「디스크 정리」와 같은 기준", true),
    ("Windows", "오류 보고(WER) · 오류 덤프(CrashDumps · Minidump)", "7일 넘은 파일만", true),
    ("Windows", "nul · con · prn · aux · com1‥9 · lpt1‥9 라는 이름의 파일", "탐색기에서 지워지지 않는 이름. 빈 파일일 때만 추천함", true),
    ("Windows", "휴지통", "드라이브 맨 위의 $RECYCLE.BIN. 비우면 되돌릴 수 없어 추천하지 않음", false),
    ("Windows", "업데이트 파일 · 이전 Windows(Windows.old)", "크기만 보여 줌 — 「Windows 디스크 정리」에서 지울 것", false),
    ("Visual Studio · .NET", "obj · ipch · ComponentModelCache", "중간 산출물과 캐시. obj 는 프로젝트 파일 옆에, ipch 는 안에 헤더 캐시가 있을 때만", true),
    ("Visual Studio · .NET", "bin · Debug/Release/x64(vcxproj 옆) · .vs", "빌드 결과와 사용자 설정이 들어 있음", false),
    ("Visual Studio · .NET", "NuGet 캐시(v3-cache) / 패키지 저장소(~/.nuget/packages)", "캐시는 추천함. 저장소는 다시 받아야 함", false),
    ("Delphi · Lazarus", "Win32 · Win64 등(dproj 옆) · dcu · __history · __recovery · backup", "확인하고 지울 것", false),
    ("Delphi · Lazarus", "lib(lpi · lpk 옆, 안에 ppu)", "Lazarus 컴파일 결과. 소스가 있어 다시 빌드할 수 있을 때만 지울 것", false),
    ("Java · Android", ".gradle · .cxx · .kotlin", "옆에 Gradle 프로젝트 파일이 있을 때. 캐시라 다시 생김", true),
    ("Java · Android", "target(pom.xml · build.sbt 옆) · build · out(.idea 옆)", "빌드 결과 — 다시 빌드해야 함", false),
    ("Java · Android", "~/.gradle/caches · wrapper/dists · ~/.m2/repository", "다시 받아야 함", false),
    ("Java · Android", "~/.gradle/daemon(7일 넘은 로그) · ~/.gradle/.tmp · ~/.android/cache · build-cache", "다시 생김", true),
    ("Java · Android", "Android SDK 내려받기 임시 파일(.temp · .downloadIntermediates) · Android Studio 로그", "다시 생김", true),
    ("Java · Android", "Android Studio 캐시(Google/AndroidStudio*/caches)", "Android Studio 를 닫고 지울 것. 프로젝트를 다시 색인함", false),
    ("Java · Android", "Android SDK 의 system-images · ndk", "에뮬레이터 이미지와 NDK — 다시 받아야 함(큼)", false),
    ("Java · Android", "에뮬레이터 기기(~/.android/avd)", "지우면 에뮬레이터에 설치한 앱과 자료가 사라짐", false),
    ("Python", "__pycache__ · .pytest_cache · .mypy_cache · .ruff_cache", "이름만으로 판정함 — 캐시라 다시 생김", true),
    ("Python", ".ipynb_checkpoints · .hypothesis", "노트북의 이전 저장본과 시험 사례가 들어 있음", false),
    ("Python", "pip · uv · Poetry 캐시", "필요할 때 다시 받음", true),
    ("Python", "venv · .venv · .tox · .nox · Hugging Face · PyTorch 모델 캐시", "다시 만들거나 다시 받아야 함", false),
    ("Go · Zig · Swift 등", "Go 빌드 캐시 · zig-cache", "캐시라 다시 생김", true),
    ("Go · Zig · Swift 등", "zig-out · .build(Package.swift 옆) · dist-newstyle · .stack-work · _build", "빌드 결과 — 다시 빌드해야 함", false),
    ("Go · Zig · Swift 등", "Go 모듈 저장소(~/go/pkg/mod) · Elixir deps · PHP vendor · .terraform · Pods", "다시 받아야 함", false),
    ("C · C++", "CMake 빌드 폴더(CMakeCache.txt 가 있고 소스 폴더가 아닐 때) · vcpkg archives · downloads · Conan 저장소", "확인하고 지울 것", false),
    ("C · C++", "vcpkg buildtrees · packages · ccache · sccache", "다시 생김", true),
    ("Flutter · iOS", ".dart_tool · CocoaPods 캐시", "다시 생김", true),
    ("Flutter · iOS", "build(pubspec.yaml · Gradle 옆)", "빌드 결과(apk 등) — 다시 빌드해야 함", false),
    ("Flutter · iOS", "Pub 패키지 저장소", "다시 받아야 함", false),
    ("Xcode", "DerivedData · 미리 보기(Previews) · IB Support · 문서 캐시", "빌드 결과와 캐시 — 다시 생김", true),
    ("Xcode", "시뮬레이터 캐시 · 플레이그라운드 · 시험용 시뮬레이터 · SwiftPM · Carthage 캐시", "다시 생기거나 필요할 때 다시 받음", true),
    ("Xcode", "시뮬레이터 로그", "7일 넘은 파일만", true),
    ("Xcode", "기기 지원 파일(iOS · watchOS · tvOS · visionOS DeviceSupport)", "기기를 다시 연결하면 생김(시간이 걸림)", false),
    ("Xcode", "아카이브(Archives)", "배포한 빌드의 기호 파일이 들어 있음. 확인하고 지울 것", false),
    ("Xcode", "시뮬레이터 기기(CoreSimulator/Devices)", "지우면 시뮬레이터에 설치한 앱과 자료가 사라짐", false),
    ("Xcode", "Xcode 캐시(com.apple.dt.Xcode)", "Xcode 를 닫고 지울 것", false),
    ("게임 엔진", "Unity Temp · Obj · Logs", "프로젝트 폴더 안에 있을 때", true),
    ("게임 엔진", "Unreal Intermediate · DerivedDataCache / Godot .godot", "다시 만드는 데 오래 걸리거나 편집기 상태가 들어 있음", false),
    ("게임 엔진", "Unity Library", "지우면 에셋을 모두 다시 가져와야 함(오래 걸림)", false),
    ("편집기 · 앱", "JetBrains log · tmp", "로그와 임시 파일", true),
    ("편집기 · 앱", "VS Code 계열 CachedData · JetBrains caches · 브라우저 엔진 캐시(Code Cache · GPUCache · Cache)", "앱을 닫고 지울 것. 다시 색인하거나 다시 받아야 함", false),
    ("파일", "*.tmp · *.temp · *.dmp · *.mdmp · 이름이 ~ 로 끝나는 파일", "1 MB 이상일 때", false),
    ("파일", "큰 파일", "「큰 파일」 기준 이상 — 참고용", false),
    ("파일", "가상 디스크(vhdx · vmdk 등)", "잠김 — 이 앱에서는 지울 수 없음", false),
];

const TEMP_MIN: u64 = 1024 * 1024;
const TEMP_EXTS: [&str; 4] = ["tmp", "temp", "dmp", "mdmp"];
const DISK_EXTS: [&str; 7] = ["vhdx", "avhdx", "vhd", "vmdk", "vdi", "qcow2", "hdd"];

/// 파일이 정리 후보인가. `large` 는 「큰 파일」 기준(바이트).
/// 지우면 위험할 수 있는 후보인가 — 목록에 「위험」으로 표시한다.
///
/// 되돌릴 수 없는 것(휴지통 비우기), 사용자 자료일 수 있는 것(큰 파일 · 가상 디스크),
/// 지금 쓰는 중이면 망가지는 것(돌고 있는 빌드 · 열려 있는 앱), 기록이 사라지는 것(에이전트 세션 · 편집 이력)이 그렇다.
/// 다시 받거나 다시 빌드하면 되는 것은 번거로울 뿐이라 위험으로 치지 않는다.
pub fn risky(kind: Kind, note: &str) -> bool {
    const WORDS: [&str; 10] = ["되돌릴 수 없", "사라짐", "세션 기록", "편집 이력", "않을 때 지우세요", "없을 때 지우세요", "닫고 지우세요", "확인하고 지우세요", "사용 중일 수", "있을 때만"];
    matches!(kind, Kind::Trash | Kind::Large) || WORDS.iter().any(|w| note.contains(w))
}

pub fn match_file(name: &str, size: u64, large: u64) -> Option<Hit> {
    let lower = name.to_ascii_lowercase();
    if matches!(lower.as_str(), "pagefile.sys" | "hiberfil.sys" | "swapfile.sys") {
        return None;
    }
    // 장치 이름과 같은 파일(nul · con …) — 탐색기로는 못 지운다. 빈 파일일 때만 추천한다.
    if cfg!(windows) && !lower.contains('.') && crate::clean::reserved_name(&lower) {
        return Some(Hit {
            kind: Kind::Temp,
            note: "탐색기에서 지워지지 않는 이름(nul · con 등) — 잘못된 출력 리다이렉트로 생긴 파일. 여기서는 지울 수 있음",
            recommended: size == 0,
            locked: false,
            older_days: 0,
        });
    }
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");

    if DISK_EXTS.contains(&ext) {
        if size >= large {
            return Some(Hit {
                kind: Kind::Large,
                note: "가상 디스크 — 지우면 안의 시스템이 통째로 사라짐. 줄이려면 압축(compact)",
                recommended: false,
                locked: true,
                older_days: 0,
            });
        }
        return None;
    }
    if size >= TEMP_MIN && (TEMP_EXTS.contains(&ext) || lower.ends_with('~')) {
        return hit(Kind::Temp, "임시 파일 · 덤프", false);
    }
    if size >= large {
        return hit(Kind::Large, "큰 파일 — 필요한지 확인하고 지우세요", false);
    }
    None
}
