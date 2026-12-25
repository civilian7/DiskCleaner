//! 분류(그룹) 목록 — 설정 폴더의 `groups.toml` 에서 읽는다. 코드에 박아 두지 않는다.
//!
//! 처음 실행하면 기본 목록(`assets/groups.toml`)을 그 파일로 적어 둔다. 사용자가 분류를 더하거나 차례를 바꾸거나
//! 낱말을 고칠 수 있다. 기본 분류가 파일에서 빠져 있으면 읽을 때 뒤에 도로 붙인다 — 내장 기준이 갈 곳을 잃지 않게.

use std::path::PathBuf;
use std::sync::RwLock;

/// 어느 분류에도 들지 않는 내장 기준이 가는 곳.
pub const COMMON: &str = "공통";

const DEFAULT_TEXT: &str = include_str!("../assets/groups.toml");

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    /// 내장 기준의 정리 사유에 이 낱말이 들어 있으면 이 분류다.
    pub keywords: Vec<String>,
}

static GROUPS: RwLock<Vec<Group>> = RwLock::new(Vec::new());

pub fn file_path() -> Option<PathBuf> {
    crate::app::settings_path().map(|p| p.with_file_name("groups.toml"))
}

pub fn defaults() -> Vec<Group> {
    parse(DEFAULT_TEXT)
}

/// 기본 분류인가(지울 수 없다 — 내장 기준이 여기에 든다).
pub fn is_default(name: &str) -> bool {
    defaults().iter().any(|g| g.name == name)
}

/// `[[group]]` 블록들을 읽는다. 모르는 줄은 넘어간다.
pub fn parse(text: &str) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[group]]" {
            out.push(Group { name: String::new(), keywords: Vec::new() });
            continue;
        }
        let (Some(cur), Some((key, value))) = (out.last_mut(), line.split_once('=')) else { continue };
        let texts = quoted(value);
        match key.trim() {
            "name" => cur.name = texts.into_iter().next().unwrap_or_default().trim().to_string(),
            "keywords" => cur.keywords = texts.into_iter().filter(|w| !w.trim().is_empty()).collect(),
            _ => {}
        }
    }
    // 이름이 없거나 겹치는 것은 버린다.
    let mut seen: Vec<String> = Vec::new();
    out.retain(|g| !g.name.is_empty() && !seen.contains(&g.name) && { seen.push(g.name.clone()); true });
    out
}

/// 따옴표(' 또는 ") 안의 글들.
fn quoted(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '#' {
            break;
        }
        if c == '\'' || c == '"' {
            let mut text = String::new();
            for d in chars.by_ref() {
                if d == c {
                    break;
                }
                text.push(d);
            }
            out.push(text);
        }
    }
    out
}

fn to_text(groups: &[Group]) -> String {
    // 머리말(설명)은 기본 파일의 것을 그대로 쓴다.
    let mut text: String = DEFAULT_TEXT.lines().take_while(|l| l.starts_with('#')).map(|l| format!("{l}\n")).collect();
    let q = |s: &str| if s.contains('\'') { format!("\"{s}\"") } else { format!("'{s}'") };
    for g in groups {
        text.push_str(&format!("\n[[group]]\nname = {}\n", q(&g.name)));
        if !g.keywords.is_empty() {
            text.push_str(&format!("keywords = [{}]\n", g.keywords.iter().map(|w| q(w)).collect::<Vec<_>>().join(", ")));
        }
    }
    text
}

/// 파일의 목록에, 거기 없는 기본 분류를 뒤에 붙인다.
fn with_defaults(mut groups: Vec<Group>) -> Vec<Group> {
    for d in defaults() {
        if !groups.iter().any(|g| g.name == d.name) {
            groups.push(d);
        }
    }
    groups
}

/// 파일에서 읽어 들인다. 파일이 없으면 기본 목록으로 만든다.
pub fn reload() {
    let groups = match file_path().and_then(|p| std::fs::read_to_string(p).ok()) {
        Some(text) => with_defaults(parse(&text)),
        None => {
            let d = defaults();
            let _ = write(&d);
            d
        }
    };
    *GROUPS.write().unwrap() = groups;
}

fn write(groups: &[Group]) -> Result<(), String> {
    let path = file_path().ok_or("설정 폴더를 찾지 못했습니다")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    crate::user_rules::write_atomic(&path, &to_text(groups)).map_err(|e| format!("{} — {e}", path.display()))
}

/// 지금 분류 목록(차례대로). 아직 읽지 않았으면 읽는다.
pub fn all() -> Vec<Group> {
    if GROUPS.read().unwrap().is_empty() {
        reload();
    }
    GROUPS.read().unwrap().clone()
}

/// 분류를 더한다(이미 있으면 그대로). 파일에 적는다.
pub fn add(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(crate::i18n::t("분류 이름을 적어 주세요.").into());
    }
    let mut groups = all();
    if groups.iter().any(|g| g.name == name) {
        return Ok(());
    }
    groups.push(Group { name: name.to_string(), keywords: Vec::new() });
    write(&groups)?;
    *GROUPS.write().unwrap() = groups;
    Ok(())
}

/// 사용자가 만든 분류를 지운다. 기본 분류는 지우지 않는다.
pub fn remove(name: &str) -> Result<(), String> {
    if is_default(name) {
        return Err(crate::i18n::t("기본 분류는 지울 수 없습니다.").into());
    }
    let mut groups = all();
    groups.retain(|g| g.name != name);
    write(&groups)?;
    *GROUPS.write().unwrap() = groups;
    Ok(())
}

/// 내장 기준의 정리 사유가 드는 분류 — 목록의 위에서부터 낱말이 먼저 맞는 것. 없으면 「공통」.
pub fn of_in(groups: &[Group], note: &str) -> String {
    groups.iter().find(|g| g.keywords.iter().any(|w| note.contains(w.as_str()))).map(|g| g.name.clone()).unwrap_or_else(|| COMMON.to_string())
}

pub fn of(note: &str) -> String {
    if GROUPS.read().unwrap().is_empty() {
        reload();
    }
    of_in(&GROUPS.read().unwrap(), note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_writes_and_classifies() {
        let d = defaults();
        assert!(d.len() >= 17 && d[0].name == COMMON);
        // 낱말 끝의 빈칸도 살아 있어야 한다(「Go 」 「웹 」).
        assert!(d.iter().any(|g| g.keywords.iter().any(|w| w == "Go ")));
        assert_eq!(of_in(&d, "Rust 빌드 결과 — cargo build 로 다시 생김"), "Rust");
        assert_eq!(of_in(&d, "웹 빌드 캐시 — 다시 생김"), "Node");
        assert_eq!(of_in(&d, "아무 낱말도 없는 사유"), COMMON);
        // 적었다 읽으면 그대로다.
        let mut mine = d.clone();
        mine.push(Group { name: "내 도구's".into(), keywords: vec!["내도구".into()] });
        assert_eq!(parse(&to_text(&mine)), mine);
        // 기본 분류가 빠진 파일을 읽어도 도로 붙는다. 사용자가 더한 것과 차례는 남는다.
        let partial = parse("[[group]]\nname = '내 분류'\n\n[[group]]\nname = 'Rust'\nkeywords = ['Rust']\n");
        let merged = with_defaults(partial);
        assert_eq!(merged[0].name, "내 분류");
        assert_eq!(merged[1].name, "Rust");
        assert_eq!(merged.len(), d.len() + 1);
    }
}
