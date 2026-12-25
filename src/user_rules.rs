//! 사용자가 더한 판정 기준 — 설정 폴더의 `rules.toml` 에 둔다. 화면에서 더한 것도, 손으로 고친 것도 같은 파일이다.
//!
//! ```toml
//! [[rule]]
//! group = '루미'            # 분류 — 언어 · 에이전트 · 도구 이름(안 적으면 「내 규칙」)
//! kind = 'clean'            # clean = 정리 대상, exclude = 검사에서 제외
//! name = 'out'              # 폴더 이름. 고정 경로면 name 대신 path = 'D:\lumi-target'
//! marker = '*.lumiproj'     # 옆에 있어야 하는 파일(쉼표로 여럿 — 하나만 있어도 됨). 비우면 이름만으로 판단
//! days = 0                  # 0 = 통째로, 아니면 그 날수보다 오래 그대로인 파일만
//! recommended = false       # 「추천 선택」에 넣는가
//! note = '루미 컴파일 결과'
//! ```

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::rules::{self, Hit, Kind};
use crate::scan::path_key;

#[derive(Clone, Default, PartialEq)]
pub struct UserRule {
    /// 분류 — 언어 · 에이전트 · 도구 이름(「Rust」「에이전트」「루미」…). 비우면 「내 규칙」.
    pub group: String,
    /// true 면 정리 대상이 아니라 「검사에서 제외」다.
    pub exclude: bool,
    /// 폴더 이름(어디에 있든). 비어 있으면 `path` 를 쓴다.
    pub name: String,
    /// 고정 경로.
    pub path: String,
    /// 옆에 있어야 하는 파일 · 폴더. `*.ext` 꼴도 된다. 쉼표로 여럿.
    pub marker: String,
    pub days: u32,
    pub recommended: bool,
    pub note: String,
    /// 사용 안 함 — 목록에는 남고 검사에서는 빠진다.
    pub disabled: bool,
    /// Git 저장소 안에 있는 폴더에만 적용한다(이름 규칙). 버전 관리로 되살릴 수 있을 때만 지우려는 것에 쓴다.
    pub in_git: bool,
}

/// 표지 없이 이름만으로는 「추천」에 넣을 수 없는 흔한 폴더 이름.
const COMMON_NAMES: &[&str] = &[
    "src", "source", "bin", "lib", "libs", "build", "out", "output", "dist", "data", "doc", "docs", "test", "tests", "include",
    "obj", "target", "vendor", "packages", "temp", "tmp", "cache", "log", "logs", "release", "debug", "backup", "res", "assets",
];

/// 분류를 적지 않은 규칙이 드는 곳.
pub const DEFAULT_GROUP: &str = "내 규칙";

impl UserRule {
    pub fn group_or_default(&self) -> &str {
        if self.group.is_empty() {
            DEFAULT_GROUP
        } else {
            &self.group
        }
    }

    /// 화면에 보일 「대상」 한 줄.
    pub fn target_text(&self) -> String {
        if !self.path.is_empty() {
            return self.path.clone();
        }
        if self.marker.is_empty() {
            crate::tf!("이름이 {}인 폴더", "Folders named {}", self.name)
        } else {
            crate::tf!("이름이 {}인 폴더 — 옆에 {} 파일이 있을 때", "Folders named {} — when {} is next to them", self.name, self.marker)
        }
    }

    /// 화면에 보일 「조건」 한 줄.
    pub fn condition_text(&self) -> String {
        if self.exclude {
            return "이 폴더와 그 안은 검사하지 않음".into();
        }
        let scope = if self.days > 0 { crate::tf!("{}일 넘게 바뀌지 않은 파일만", "Only files untouched for more than {} days", self.days) } else { "통째로".into() };
        let scope = if self.in_git && self.path.is_empty() { format!("{scope} · {}", crate::i18n::t("Git 저장소 안에서만")) } else { scope };
        if self.note.is_empty() {
            scope
        } else {
            format!("{scope} · {}", self.note)
        }
    }

    /// 저장해도 되는 규칙인가. 안 되면 이유.
    pub fn check(&self) -> Result<(), String> {
        match (self.name.is_empty(), self.path.is_empty()) {
            (true, true) => return Err("폴더 이름이나 경로를 적어 주세요.".into()),
            (false, false) => return Err("폴더 이름과 경로 가운데 하나만 적어 주세요.".into()),
            _ => {}
        }
        if !self.name.is_empty() {
            if self.name.contains(['\\', '/', ':', '*', '?']) {
                return Err("폴더 이름에는 경로 기호(\\ / : * ?)를 쓸 수 없습니다. 경로는 「고정 경로」로 넣어 주세요.".into());
            }
            if !self.exclude && self.recommended && self.marker.is_empty() && COMMON_NAMES.contains(&self.name.to_lowercase().as_str()) {
                return Err(crate::tf!("「{}」은 흔한 이름이라, 옆에 있어야 할 파일을 정하지 않으면 「추천」에 넣을 수 없습니다.", "\"{}\" is a common name: it cannot be \"Recommended\" without a required neighbour file.",
                    self.name
                ));
            }
            return Ok(());
        }
        let path = PathBuf::from(&self.path);
        if !path.is_absolute() {
            return Err("경로는 드라이브부터 적은 전체 경로여야 합니다.".into());
        }
        if self.exclude {
            return Ok(());
        }
        // 정리 대상으로는 받지 않는 곳.
        if path.parent().is_none() {
            return Err("드라이브 전체는 정리 대상으로 넣을 수 없습니다.".into());
        }
        let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let key = path_key(&path);
        let inside = |base: &Path| {
            let b = path_key(base);
            key == b || key.starts_with(&format!("{b}{}", std::path::MAIN_SEPARATOR))
        };
        let contains = |base: &Path| {
            let b = path_key(base);
            key == b || b.starts_with(&format!("{key}{}", std::path::MAIN_SEPARATOR))
        };
        if let Some(home) = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
            if contains(&home) {
                return Err("사용자 폴더 자체나 그 위쪽은 정리 대상으로 넣을 수 없습니다.".into());
            }
        }
        let system: Vec<PathBuf> = if cfg!(windows) {
            ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].iter().filter_map(|k| env(k)).collect()
        } else {
            ["/System", "/usr", "/bin", "/sbin", "/Library", "/Applications", "/etc", "/var"].iter().map(PathBuf::from).collect()
        };
        if system.iter().any(|s| inside(s) || contains(s)) {
            return Err("시스템 · 프로그램 폴더는 정리 대상으로 넣을 수 없습니다.".into());
        }
        // 내 자료가 든 폴더 자체(문서 · 바탕 화면 · 사진 등)와 앱 자료 폴더의 맨 위.
        if let Some(home) = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
            let names: &[&str] = if cfg!(windows) {
                &["Documents", "Desktop", "Pictures", "Videos", "Music", "Downloads", "Favorites", "Contacts", "Saved Games", "AppData", "AppData\\Roaming", "AppData\\Local", "AppData\\LocalLow"]
            } else {
                &["Documents", "Desktop", "Pictures", "Movies", "Music", "Downloads", "Library", "Library/Application Support"]
            };
            let cloud = path.parent().is_some_and(|p| path_key(p) == path_key(&home))
                && path.file_name().is_some_and(|n| {
                    let n = n.to_string_lossy().to_lowercase();
                    n.starts_with("onedrive") || n.starts_with("dropbox") || n.starts_with("google drive") || n.starts_with("icloud")
                });
            if cloud || names.iter().any(|n| key == path_key(&home.join(n))) {
                return Err("내 자료가 든 폴더(문서 · 바탕 화면 · 사진 · 클라우드 폴더 등) 자체는 정리 대상으로 넣을 수 없습니다. 그 안의 폴더를 지정해 주세요.".into());
            }
        }
        // 드라이브 바로 아래 폴더는 통째로 「추천」에 넣지 않는다 — 「추천 선택」 한 번에 작업 폴더가 통째로 선택된다.
        if self.recommended && path.parent().is_some_and(|p| p.parent().is_none()) {
            return Err("드라이브 바로 아래 폴더는 「추천」으로 넣을 수 없습니다. 「추천」을 끄거나 더 안쪽 폴더를 지정해 주세요.".into());
        }
        Ok(())
    }
}

pub fn file_path() -> Option<PathBuf> {
    crate::app::settings_path().map(|p| p.with_file_name("rules.toml"))
}

/// 파일을 통째로 바꿔 쓴다 — 옆에 새로 쓰고 이름을 바꾼다. 쓰다가 꺼져도 옛 파일이 반쯤 잘린 채 남지 않는다.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)
}

/// 규칙 파일들을 믿고 검사해도 되는가. 파일이 있는데 읽지 못하거나 읽지 못한 줄 · 규칙이 있으면 그 까닭.
/// 그대로 검사하면 「검사에서 제외」나 「사용 안 함」이 조용히 빠진 채 후보가 나온다.
pub fn health() -> Option<String> {
    for path in [file_path(), off_path()].into_iter().flatten() {
        if path.exists() {
            if let Err(e) = fs::read_to_string(&path) {
                return Some(format!("{} — {e}", path.display()));
            }
        }
    }
    load().1
}

/// 파일을 읽는다. 둘째 값은 읽다가 만난 문제(있으면) — 문제 있는 규칙은 빼고 나머지는 쓴다.
pub fn load() -> (Vec<UserRule>, Option<String>) {
    let Some(path) = file_path() else { return (Vec::new(), None) };
    let Ok(text) = fs::read_to_string(&path) else { return (Vec::new(), None) };
    parse(&text)
}

/// 규칙 파일의 글을 읽는다. 둘째 값은 읽다가 만난 문제(있으면).
pub fn parse(text: &str) -> (Vec<UserRule>, Option<String>) {
    let mut rules: Vec<UserRule> = Vec::new();
    let mut problem: Option<String> = None;
    let mut current: Option<UserRule> = None;
    let finish = |cur: Option<UserRule>, rules: &mut Vec<UserRule>, problem: &mut Option<String>| {
        if let Some(rule) = cur {
            match rule.check() {
                Ok(()) => rules.push(rule),
                Err(e) => {
                    problem.get_or_insert(crate::tf!("규칙 「{}{}」을 건너뛰었습니다 — {e}", "Rule \"{}{}\" skipped — {e}", rule.name, rule.path));
                }
            }
        }
    };
    for (no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[rule]]" {
            finish(current.take(), &mut rules, &mut problem);
            current = Some(UserRule::default());
            continue;
        }
        let parsed = line.split_once('=').and_then(|(k, v)| Some((k.trim(), value(v.trim())?)));
        let (Some((key, val)), Some(rule)) = (parsed, current.as_mut()) else {
            problem.get_or_insert(crate::tf!("{}번째 줄을 읽지 못했습니다: {line}", "Could not read line {}: {line}", no + 1));
            continue;
        };
        match key {
            "group" => rule.group = val,
            "kind" => rule.exclude = val == "exclude",
            "name" => rule.name = val,
            "path" => rule.path = val,
            "marker" => rule.marker = val,
            "note" => rule.note = val,
            "days" => rule.days = val.parse().unwrap_or(0),
            "recommended" => rule.recommended = val == "true",
            "enabled" => rule.disabled = val == "false",
            "git" => rule.in_git = val == "true",
            _ => {
                problem.get_or_insert(crate::tf!("{}번째 줄 — 알 수 없는 항목 「{key}」", "Line {} — unknown key \"{key}\"", no + 1));
            }
        }
    }
    finish(current.take(), &mut rules, &mut problem);
    (rules, problem)
}

/// TOML 값 하나 — '글자 그대로', "따옴표(\\ 와 \" 만 풂)", 숫자, true/false. 뒤의 `# 주석` 은 버린다.
fn value(v: &str) -> Option<String> {
    if let Some(rest) = v.strip_prefix('\'') {
        return rest.split_once('\'').map(|(s, _)| s.to_string());
    }
    if let Some(rest) = v.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(out),
                '\\' => out.push(chars.next()?),
                _ => out.push(c),
            }
        }
        return None;
    }
    let bare = v.split('#').next().unwrap_or("").trim();
    (!bare.is_empty()).then(|| bare.to_string())
}

fn quote(s: &str) -> String {
    if s.contains('\'') {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        format!("'{s}'")
    }
}

pub fn save(rules: &[UserRule]) -> Result<(), String> {
    let path = file_path().ok_or("설정 폴더를 찾지 못했습니다")?;
    let mut text = String::from(
        "# DiskCleaner — 내 판정 기준. 앱의 「판정 기준」 화면에서 더한 것이 여기 적히고, 직접 고쳐도 됩니다.\n\
         # group: 분류(언어 · 에이전트 · 도구 이름 — 「판정 기준」 화면에서 그 분류 아래에 보입니다)\n\
         # kind: clean = 정리 대상, exclude = 검사에서 제외 / name = 폴더 이름 또는 path = 고정 경로\n\
         # marker: 옆에 있어야 하는 파일(쉼표로 여럿) / days: 0 = 통째로, 아니면 그 날수 넘게 바뀌지 않은 파일만\n\
         # enabled = false: 사용 안 함(규칙은 남기고 검사에서만 뺌)\n",
    );
    for r in rules {
        text.push_str("\n[[rule]]\n");
        if !r.group.is_empty() {
            text.push_str(&format!("group = {}\n", quote(&r.group)));
        }
        text.push_str(&format!("kind = '{}'\n", if r.exclude { "exclude" } else { "clean" }));
        if r.path.is_empty() {
            text.push_str(&format!("name = {}\n", quote(&r.name)));
        } else {
            text.push_str(&format!("path = {}\n", quote(&r.path)));
        }
        if !r.exclude {
            if !r.marker.is_empty() {
                text.push_str(&format!("marker = {}\n", quote(&r.marker)));
            }
            text.push_str(&format!("days = {}\nrecommended = {}\n", r.days, r.recommended));
        }
        if !r.note.is_empty() {
            text.push_str(&format!("note = {}\n", quote(&r.note)));
        }
        if r.in_git && r.path.is_empty() {
            text.push_str("git = true\n");
        }
        if r.disabled {
            text.push_str("enabled = false\n");
        }
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    write_atomic(&path, &text).map_err(|e| format!("{} — {e}", path.display()))
}

/// 「사용 안 함」으로 둔 분류의 목록 파일 — 규칙 파일 옆.
fn off_path() -> Option<PathBuf> {
    file_path().map(|p| p.with_file_name("rules_off.txt"))
}

/// 내장 기준을 쓰지 않기로 한 분류들.
pub fn load_off() -> Vec<String> {
    let text = off_path().and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default();
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect()
}

pub fn save_off(groups: &[String]) -> Result<(), String> {
    let path = off_path().ok_or("설정 폴더를 찾지 못했습니다")?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut text = String::from("# DiskCleaner — 내장 기준을 쓰지 않는 분류. 한 줄에 하나.\n");
    for g in groups {
        text.push_str(g);
        text.push('\n');
    }
    write_atomic(&path, &text).map_err(|e| format!("{} — {e}", path.display()))
}

pub enum Verdict {
    /// 검사하지 않는다(그 안도).
    Exclude,
    Clean(Hit),
}

/// 검사 때 쓰는 꼴. `None` 은 제외 규칙.
#[derive(Default)]
pub struct Matcher {
    by_name: Vec<(String, Vec<String>, Option<Hit>, bool)>,
    by_path: HashMap<String, Option<Hit>>,
    /// 내장 기준을 쓰지 않는 분류
    off: Vec<String>,
}

impl Matcher {
    pub fn load() -> Self {
        let mut m = Matcher { off: load_off(), ..Default::default() };
        for r in load().0.into_iter().filter(|r| !r.disabled) {
            let hit = (!r.exclude).then(|| {
                // 설명은 검사 내내 살아 있어야 해서 놓아준다(규칙 몇 줄뿐이다).
                let tag = if r.group.is_empty() { "내 규칙".to_string() } else { crate::tf!("내 규칙({})", "My rule ({})", r.group) };
                let text = if r.note.is_empty() { tag } else { format!("{tag} — {}", r.note) };
                let note: &'static str = Box::leak(text.into_boxed_str());
                Hit {
                    kind: if r.days > 0 { Kind::Temp } else { Kind::Build },
                    note,
                    recommended: r.recommended,
                    locked: false,
                    older_days: r.days,
                }
            });
            if r.path.is_empty() {
                let markers = r.marker.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                m.by_name.push((r.name.to_lowercase(), markers, hit, r.in_git));
            } else {
                m.by_path.insert(path_key(Path::new(&r.path)), hit);
            }
        }
        m
    }

    /// 이 내장 기준을 쓰는가 — 그 분류를 「사용 안 함」으로 두지 않았는가.
    pub fn builtin_on(&self, hit: &Hit) -> bool {
        self.off.is_empty() || {
            let group = rules::group_of(hit.note);
            !self.off.iter().any(|g| *g == group)
        }
    }

    pub fn find(&self, parent: &Path, name: &str, full: &Path) -> Option<Verdict> {
        if self.by_name.is_empty() && self.by_path.is_empty() {
            return None;
        }
        let verdict = |hit: &Option<Hit>| match hit {
            Some(h) => Verdict::Clean(*h),
            None => Verdict::Exclude,
        };
        if let Some(hit) = self.by_path.get(&path_key(full)) {
            return Some(verdict(hit));
        }
        let lower = name.to_lowercase();
        // 제외가 먼저다.
        let mut found = None;
        for (n, markers, hit, in_git) in &self.by_name {
            if *n != lower || !(markers.is_empty() || markers.iter().any(|m| marker_present(parent, m))) {
                continue;
            }
            // Git 저장소 밖이면 이 규칙은 없는 것으로 친다(내장 기준이 대신 판정한다).
            if *in_git && !inside_git(parent) {
                continue;
            }
            if hit.is_none() {
                return Some(Verdict::Exclude);
            }
            found.get_or_insert(verdict(hit));
        }
        found
    }
}

/// `dir` 이 Git 저장소 안인가 — 자신이나 위쪽 폴더에 `.git` 이 있다.
pub fn inside_git(dir: &Path) -> bool {
    dir.ancestors().any(|d| d.join(".git").exists())
}

/// `dir` 에 표지가 있는가 — `*.ext` 면 그 확장자의 파일, 아니면 그 이름의 파일 · 폴더.
fn marker_present(dir: &Path, marker: &str) -> bool {
    match marker.strip_prefix("*.") {
        Some(ext) => rules::has_ext(dir, ext, 0),
        None => dir.join(marker).exists(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 화면의 「규칙 추가」가 하는 일 그대로 — 점검 → 파일에 저장 → 다시 읽기 → 검사에 반영.
    #[test]
    fn added_rule_is_saved_reloaded_and_used_by_the_scan() {
        // 임시 폴더 밖에 만든다 — 임시 폴더 안은 내장 규칙(오래된 임시 파일)이 따로 본다.
        let base = std::env::current_exe().unwrap().parent().unwrap().join(format!("diskcleaner-rules-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let tree = base.join("tree");
        fs::create_dir_all(tree.join("proj").join("mycache")).unwrap();
        fs::create_dir_all(tree.join("proj").join("keepme")).unwrap();
        fs::create_dir_all(tree.join("other").join("mycache")).unwrap();
        fs::write(tree.join("proj").join("my.marker"), b"x").unwrap();
        fs::write(tree.join("proj").join("keepme").join("data.bin"), vec![0u8; 100]).unwrap();
        fs::write(tree.join("proj").join("mycache").join("big.bin"), vec![0u8; 4096]).unwrap();
        fs::write(tree.join("other").join("mycache").join("big.bin"), vec![0u8; 4096]).unwrap();
        // 진짜 설정 폴더를 건드리지 않게 시험용 폴더로 돌린다.
        // (설정 폴더는 시험에서 늘 따로 둔 폴더다 — `app::settings_path`.)
        assert!(file_path().unwrap().starts_with(std::env::temp_dir()));
        let _ = fs::remove_file(file_path().unwrap());
        let _ = fs::remove_file(off_path().unwrap());

        let scan = |root: &Path| {
            let sh = crate::scan::start(root.to_path_buf(), u64::MAX, 24);
            loop {
                if let Some(items) = sh.result.lock().unwrap().take() {
                    return items;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let before = scan(&tree);
        assert!(before.is_empty(), "규칙이 없으면 후보가 없다: {:?}", before.iter().map(|i| (i.path.clone(), i.note.clone())).collect::<Vec<_>>());

        // 1) 폴더 이름 + 옆에 있어야 할 파일 + 분류 + 설명
        let rule = UserRule { group: "시험 도구".into(), name: "mycache".into(), marker: "my.marker".into(), recommended: true, note: "설명 \"따옴표\"".into(), ..Default::default() };
        rule.check().unwrap();
        let mut rules = vec![rule.clone()];
        save(&rules).unwrap();
        let (loaded, problem) = load();
        assert!(problem.is_none(), "{problem:?}");
        assert!(loaded == rules, "저장한 그대로 읽혀야 한다");
        let items = scan(&tree);
        assert_eq!(items.len(), 1, "표지가 있는 쪽만");
        assert!(items[0].path.ends_with("proj/mycache") || items[0].path.ends_with("proj\\mycache"));
        assert!(items[0].note.contains("시험 도구") && items[0].note.contains("따옴표"), "{}", items[0].note);
        // 방금 만든 폴더라 「추천」 규칙이어도 추천하지 않는다(최근 24시간 안에 바뀜).
        assert!(!items[0].recommended && items[0].note.ends_with(crate::i18n::FRESH), "{}", items[0].note);
        assert_eq!(items[0].size, 4096);

        // 2) 고정 경로 규칙을 더한다
        let by_path = UserRule { path: tree.join("proj").join("keepme").display().to_string(), ..Default::default() };
        by_path.check().unwrap();
        rules.push(by_path);
        save(&rules).unwrap();
        assert!(load().0 == rules);
        assert_eq!(scan(&tree).len(), 2);

        // 3) 제외 규칙이 정리 규칙보다 먼저다
        rules.push(UserRule { exclude: true, name: "mycache".into(), ..Default::default() });
        save(&rules).unwrap();
        let items = scan(&tree);
        assert_eq!(items.len(), 1);
        assert!(items[0].path.ends_with("keepme"));

        // 3-1) 「사용 안 함」으로 둔 규칙은 파일에 남고 검사에서만 빠진다
        rules[2].disabled = true;
        save(&rules).unwrap();
        assert!(load().0 == rules && load().0[2].disabled);
        assert_eq!(scan(&tree).len(), 2);
        rules[0].disabled = true;
        save(&rules).unwrap();
        assert_eq!(scan(&tree).len(), 1);

        // 3-2) 내장 기준은 분류 단위로 끈다
        fs::create_dir_all(tree.join("py").join("__pycache__")).unwrap();
        fs::write(tree.join("py").join("__pycache__").join("a.pyc"), vec![0u8; 10]).unwrap();
        assert_eq!(scan(&tree).len(), 2);
        save_off(&["Python".to_string()]).unwrap();
        assert_eq!(load_off(), vec!["Python".to_string()]);
        assert_eq!(scan(&tree).len(), 1);
        save_off(&[]).unwrap();
        assert_eq!(scan(&tree).len(), 2);
        fs::remove_dir_all(tree.join("py")).unwrap();

        // 4) 규칙을 지우면 파일에서도 빠진다
        rules.clear();
        save(&rules).unwrap();
        assert!(load().0.is_empty());
        assert!(scan(&tree).is_empty());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn git_only_rule_applies_inside_a_repository() {
        let base = std::env::temp_dir().join(format!("dc-gitrule-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("repo").join(".git")).unwrap();
        fs::create_dir_all(base.join("repo").join("src").join("__history")).unwrap();
        fs::create_dir_all(base.join("plain").join("src").join("__history")).unwrap();
        let (rules, problem) = parse("[[rule]]\nkind = 'clean'\nname = '__history'\ndays = 0\nrecommended = true\ngit = true\n");
        assert!(problem.is_none() && rules.len() == 1 && rules[0].in_git);
        let mut m = Matcher::default();
        m.by_name.push(("__history".into(), Vec::new(), Some(Hit { kind: Kind::Build, note: "t", recommended: true, locked: false, older_days: 0 }), true));
        let inside = base.join("repo").join("src");
        let outside = base.join("plain").join("src");
        assert!(m.find(&inside, "__history", &inside.join("__history")).is_some());
        assert!(m.find(&outside, "__history", &outside.join("__history")).is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn refuses_dangerous_and_vague_rules() {
        let rule = |name: &str, path: &str, marker: &str, recommended: bool| UserRule {
            name: name.into(),
            path: path.into(),
            marker: marker.into(),
            recommended,
            ..Default::default()
        };
        assert!(rule("", "", "", false).check().is_err(), "대상이 없음");
        assert!(rule("a\\b", "", "", false).check().is_err(), "이름에 경로 기호");
        assert!(rule("build", "", "", true).check().is_err(), "흔한 이름 + 표지 없음 + 추천");
        assert!(rule("build", "", "", false).check().is_ok(), "추천이 아니면 받는다");
        assert!(rule("build", "", "*.lumiproj", true).check().is_ok(), "표지가 있으면 받는다");
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        assert!(rule("", root, "", false).check().is_err(), "드라이브 전체");
        if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
            let home = PathBuf::from(home);
            assert!(rule("", &home.display().to_string(), "", false).check().is_err(), "사용자 폴더 자체");
            assert!(rule("", &home.join("x-cache").display().to_string(), "", false).check().is_ok(), "그 안의 폴더는 받는다");
            // 내 자료가 든 폴더 자체는 받지 않고, 그 안의 폴더는 받는다.
            for name in ["Documents", "Desktop", "Downloads", "OneDrive", "OneDrive - Work"] {
                assert!(rule("", &home.join(name).display().to_string(), "", false).check().is_err(), "{name}");
            }
            assert!(rule("", &home.join("Documents").join("proj").join("out").display().to_string(), "", false).check().is_ok());
        }
        // 드라이브 바로 아래 폴더는 「추천」으로 받지 않는다.
        let top = if cfg!(windows) { "D:\\Works" } else { "/data" };
        assert!(rule("", top, "", true).check().is_err());
        assert!(rule("", top, "", false).check().is_ok());
        let deeper = if cfg!(windows) { "D:\\Works\\cache" } else { "/data/cache" };
        assert!(rule("", deeper, "", true).check().is_ok());
        if let Some(win) = std::env::var_os("SystemRoot") {
            let inner = PathBuf::from(win).join("System32");
            assert!(rule("", &inner.display().to_string(), "", false).check().is_err(), "시스템 폴더 안");
        }
        // 제외 규칙은 어디든 받는다.
        assert!(UserRule { exclude: true, path: root.into(), ..Default::default() }.check().is_ok());
    }

    #[test]
    fn reads_both_quote_styles() {
        assert_eq!(value("'D:\\lumi-target'  # 주석").as_deref(), Some("D:\\lumi-target"));
        assert_eq!(value("\"it's \\\\ here\"").as_deref(), Some("it's \\ here"));
        assert_eq!(value("7 # 날수").as_deref(), Some("7"));
        assert_eq!(value("'안 닫힘"), None);
    }
}
