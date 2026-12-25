//! 화면.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;
use egui_extras::{Column, TableBuilder};

use crate::clean::{self, CleanShared, Job};
use crate::dupes;
use crate::gitgc;
use crate::health;
use crate::rules::{CRITERIA, KIND_COUNT, KIND_TITLES};
use crate::scan::{self, Item, ScanShared};
use crate::sizes::{self, Entry, SizeShared};
use crate::user_rules::{self, UserRule};

const LARGE_CHOICES: [(&str, u64); 4] = [
    ("100 MB 이상", 100 << 20),
    ("500 MB 이상", 500 << 20),
    ("1 GB 이상", 1 << 30),
    ("5 GB 이상", 5 << 30),
];

enum Busy {
    Idle,
    Scanning(Arc<ScanShared>),
    Cleaning(Arc<CleanShared>),
}

enum Row {
    Head(usize),
    Item(usize),
}

/// 드라이브(볼륨) 하나 — 왼쪽 사이드바에 보인다.
struct Drive {
    root: String,
    name: String,
    free: u64,
    total: u64,
    /// 이 컴퓨터에 달린 디스크인가 — 네트워크 드라이브 등은 용량만 보고 정리는 하지 않는다.
    local: bool,
}

/// 가운데에 무엇을 보이는가.
#[derive(PartialEq)]
enum View {
    /// 폴더별 용량 그래프
    Sizes,
    /// 정리 후보 목록
    Clean,
    /// 내용이 같은 파일 그룹
    Dupes,
    /// Git 저장소 압축
    Git,
    /// 무엇을 지워도 된다고 보는지 — 판정 기준 표
    Rules,
}

enum Action {
    Reveal(PathBuf),
    /// 폴더를 파일 관리자에서 연다
    Open(PathBuf),
    CheckKind(usize, bool),
    CheckAll(bool),
    Sort(SortKey),
}

/// 정리 후보를 줄 세우는 기준(종류별 그룹 안에서).
#[derive(Clone, Copy, PartialEq)]
enum SortKey {
    Size,
    Date,
    Path,
}

pub struct App {
    root: String,
    /// 지금 목록이 나온 검사의 시작 폴더 — 삭제는 이 안쪽만 한다.
    scanned_root: PathBuf,
    /// 검사를 시작한 시각 — 그 뒤에 바뀐 항목은 지우지 않는다.
    scanned_at: Option<std::time::SystemTime>,
    /// 위험한 삭제(위험 항목의 영구 삭제, 중복 파일 삭제)를 확인했다는 체크.
    confirm_ack: bool,
    /// 「확인」 항목이 많을 때 받는 확인.
    confirm_ack_many: bool,
    /// 「휴지통 비우기」 확인 창 — 열 때 읽은 (크기, 개수).
    trash_confirm: Option<Option<(u64, u64)>>,
    trash_job: Option<Arc<std::sync::Mutex<Option<Result<u64, String>>>>>,
    /// 목록에 보일 항목 — 0 모두, 1 「확인」만, 2 「추천」만. 「확인 선택」「추천 선택」이 켜고 「모두 해제」가 끈다.
    clean_filter: u8,
    /// 「영구 삭제」를 한 번 눌러 둔 상태가 끝나는 시각(화면 시계). 그 안에 한 번 더 눌러야 지운다.
    armed_until: Option<f64>,
    /// 중복 파일을 지우지 않고 하드 링크로 합친다(기본).
    dup_link: bool,
    /// 지금 도는 중복 정리가 하드 링크로 합치는 것인가.
    dup_linking: bool,
    large_idx: usize,
    to_trash: bool,
    items: Vec<Item>,
    collapsed: [bool; KIND_COUNT],
    busy: Busy,
    status: String,
    confirm: bool,
    drives: Vec<Drive>,
    view: View,
    /// 용량 그래프가 보이는 폴더.
    size_dir: PathBuf,
    /// 그 폴더의 항목(큰 순).
    size_entries: Vec<Entry>,
    /// 폴더 용량 목록의 정렬 — (0 이름 · 1 날짜 · 2 크기, 내림차순인가).
    size_sort: (u8, bool),
    size_order: Vec<usize>,
    size_job: Option<Arc<SizeShared>>,
    /// 이미 잰 폴더 — 위로 돌아갈 때 다시 재지 않는다.
    size_cache: HashMap<PathBuf, Vec<Entry>>,
    /// 드라이브의 부가 정보(모델 · 상태 등) — 읽는 데 몇 초 걸려 나중에 채워진다.
    drive_info: health::Shared,
    /// 드라이브 감시 — 뒤에서 2초마다 읽는 드라이브 목록(이동식 디스크를 꽂거나 뽑으면 달라진다)과, 화면에 마지막으로 반영한 목록.
    drive_watch: Option<Arc<Mutex<Vec<String>>>>,
    drive_seen: Vec<String>,
    /// 사용자가 더한 판정 기준(rules.toml).
    user_rules: Vec<UserRule>,
    /// 「규칙 추가」에 적는 중인 것.
    rule_draft: UserRule,
    /// 적는 중인 규칙의 대상이 고정 경로인가(아니면 폴더 이름).
    rule_by_path: bool,
    /// 규칙 화면에 보일 알림(거부한 이유 등).
    rule_msg: String,
    /// 새 분류 이름을 적는 칸.
    new_group: String,
    /// 방금 누른 「규칙 추가」가 되지 않았다 — 까닭을 빨갛게 보이고 입력란으로 간다.
    rule_err: bool,
    /// 다음 그림에서 규칙 추가 칸으로 화면을 올린다.
    rule_focus: bool,
    /// 단추 · 간격 모양을 한 번 입혔는가.
    styled: bool,
    /// 새 버전이 있으면 그 버전 — 제품 이름 표시가 깜빡인다.
    update: Option<String>,
    /// 새 버전 확인(시작할 때 한 번, 뒤에서).
    update_check: Option<std::sync::mpsc::Receiver<Option<crate::update::Release>>>,
    /// 새 버전의 릴리스(알림 카드의 재료).
    update_release: Option<crate::update::Release>,
    /// 알림 카드가 열려 있는가.
    update_card: bool,
    /// 건너뛰기로 한 버전 — 이 버전은 알리지 않는다.
    update_skip: String,
    /// 창의 마지막 위치 · 크기(x, y, 너비, 높이 — 최대화하지 않았을 때의 값)와 최대화 여부. 다음에 켤 때 되살린다.
    win: Option<[f32; 4]>,
    win_max: bool,
    /// 지금 걸어 둔 창의 최소 너비.
    min_w: f32,
    /// 새 버전 설치 중.
    update_job: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    /// 폴더 용량을 히트맵(넓이가 크기인 네모들)으로 볼 것인가. 아니면 원 그래프.
    size_heat: bool,
    /// 정리 후보의 정렬 — (기준, 내림차순인가)
    sort: (SortKey, bool),
    /// 0 시스템, 1 밝게, 2 어둡게
    theme: u8,
    /// 중복 파일 — 이 크기 이상만 본다(DUP_MIN 의 자리)
    dup_min_idx: usize,
    /// 「최근에 바뀐 폴더」로 보는 기간(FRESH_CHOICES 의 차례).
    fresh_idx: usize,
    dup_job: Option<Arc<dupes::Shared>>,
    dup_del: Option<Arc<dupes::DelShared>>,
    dup_groups: Vec<dupes::Group>,
    /// 중복을 찾은 폴더. 비어 있으면 아직 찾지 않았다.
    dup_root: PathBuf,
    dup_confirm: bool,
    /// 찾는 방식 — false 내용이 같은 파일, true 이름이 비슷한 파일
    dup_similar: bool,
    /// 중복 예외 규칙(글 그대로)과, 고치는 중인 글(창이 열려 있을 때)
    dup_exclude: String,
    dup_exclude_edit: Option<String>,
    /// 규칙 파일 편집 창에 띄운 글(열려 있을 때만)과, 저장하려다 만난 문제.
    rules_edit: Option<String>,
    rules_edit_err: String,
    /// 내장 기준을 쓰지 않는 분류
    rules_off: Vec<String>,
    /// Git 저장소 압축
    git_job: Option<Arc<gitgc::Shared>>,
    git_run: Option<Arc<gitgc::RunShared>>,
    git_repos: Vec<gitgc::Repo>,
    /// 찾아 본 적이 있는가
    git_searched: bool,
    git_aggressive: bool,
    /// git 을 쓸 수 있는가(처음 찾을 때 확인)
    git_ok: Option<bool>,
    /// 드라이브마다 마지막으로 정리한 날(드라이브 루트 → 날짜)
    last_clean: HashMap<String, String>,
    /// 그날 무엇을 했는지(설정 파일에 남기는 기록).
    last_clean_what: HashMap<String, String>,
}

impl App {
    /// `start` 를 주면(실행 파일에 폴더를 끌어다 놓았을 때 등) 그 폴더를 바로 검사한다. `sizes` 면 검사 대신 용량 그래프를 연다.
    pub fn new(start: Option<String>, sizes: bool) -> Self {
        // `DiskCleaner --rules` — 「판정 기준」 화면으로 연다.
        let show_rules = start.as_deref() == Some("--rules");
        // `DiskCleaner --dupes <폴더>` 는 main 이 폴더를 `start` 로, 표시를 환경 변수로 넘긴다.
        let show_dupes = std::env::var_os("DISKCLEANER_DUPES").is_some();
        // `DiskCleaner --git` — 「Git 압축」 화면으로 열고 바로 찾는다.
        let show_git = start.as_deref() == Some("--git");
        let start = if show_rules || show_git { None } else { start };
        let mut app = Self {
            root: default_root(),
            scanned_root: PathBuf::new(),
            scanned_at: None,
            confirm_ack: false,
            confirm_ack_many: false,
            trash_confirm: None,
            trash_job: None,
            clean_filter: 0,
            armed_until: None,
            dup_link: true,
            dup_linking: false,
            large_idx: 1,
            // 처음에는 되돌릴 수 있는 쪽. 영구 삭제는 사용자가 직접 고른다.
            to_trash: true,
            items: Vec::new(),
            collapsed: [false; KIND_COUNT],
            busy: Busy::Idle,
            status: String::new(),
            confirm: false,
            drives: list_drives(),
            view: View::Sizes,
            size_dir: PathBuf::new(),
            size_entries: Vec::new(),
            size_sort: (2, true),
            size_order: Vec::new(),
            size_job: None,
            size_cache: HashMap::new(),
            drive_info: health::start(),
            drive_watch: None,
            drive_seen: Vec::new(),
            user_rules: Vec::new(),
            rule_draft: UserRule::default(),
            rule_by_path: false,
            rule_msg: String::new(),
            new_group: String::new(),
            rule_err: false,
            rule_focus: false,
            styled: false,
            // 업데이트 확인은 아직 서버에 연결하지 않았다. 깜빡임을 미리 보려면 환경 변수로 버전을 준다.
            update: None,
            update_release: None,
            update_card: false,
            update_skip: String::new(),
            min_w: 0.0,
            win: None,
            win_max: false,
            update_check: {
                ghupdate::sweep();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(crate::update::check());
                });
                Some(rx)
            },
            update_job: None,
            size_heat: false,
            sort: (SortKey::Size, true),
            theme: 0,
            dup_min_idx: 3,
            fresh_idx: 2,
            dup_job: None,
            dup_del: None,
            dup_groups: Vec::new(),
            dup_root: PathBuf::new(),
            dup_confirm: false,
            dup_similar: false,
            dup_exclude: dup_exclude_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_else(|| dupes::DEFAULT_EXCLUDE.to_string()),
            dup_exclude_edit: None,
            rules_edit: None,
            rules_edit_err: String::new(),
            rules_off: user_rules::load_off(),
            git_job: None,
            git_run: None,
            git_repos: Vec::new(),
            git_searched: false,
            git_aggressive: false,
            git_ok: None,
            last_clean: HashMap::new(),
            last_clean_what: HashMap::new(),
        };
        let (mine, problem) = user_rules::load();
        app.user_rules = mine;
        app.rule_msg = problem.unwrap_or_default();
        app.load_settings();
        if let Some(dir) = start {
            if show_dupes {
                app.open_sizes(normalize_root(&dir));
                app.view = View::Dupes;
                app.start_dupes();
            } else if sizes {
                app.open_sizes(normalize_root(&dir));
            } else {
                app.root = dir;
                app.view = View::Clean;
                app.start_scan();
            }
        } else if let Some(first) = app.drives.first().map(|d| d.root.clone()) {
            // 처음 켜면 첫 번째 드라이브를 골라 폴더별 용량을 바로 보여 준다.
            app.open_sizes(PathBuf::from(first));
        }
        if show_rules {
            app.view = View::Rules;
        }
        if show_git {
            app.view = View::Git;
            app.start_git_search();
        }
        app
    }

    // ── 설정 ────────────────────────────────────────────────

    /// 이 경로가 든 드라이브를 오늘 정리했다고 적는다.
    /// `what` 은 무엇을 했는지(설정 파일에 같이 적어 두어, 날짜가 왜 적혔는지 나중에 알 수 있다).
    fn mark_cleaned(&mut self, path: &Path, what: &str) {
        let here = path.display().to_string().to_lowercase();
        let Some(drive) = self.drives.iter().map(|d| d.root.clone()).filter(|r| here.starts_with(&r.to_lowercase())).max_by_key(|r| r.len()) else { return };
        self.last_clean.insert(drive.clone(), chrono::Local::now().format("%Y-%m-%d").to_string());
        self.last_clean_what.insert(drive, format!("{} {what}", chrono::Local::now().format("%H:%M")));
        self.save_settings();
    }

    fn load_settings(&mut self) {
        let Some(text) = settings_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "root" if !v.is_empty() => self.root = v.to_string(),
                k if k.starts_with("cleaned|") && !v.is_empty() => {
                    // 값은 「날짜」 또는 「날짜|한 일」
                    let (day, what) = v.split_once('|').unwrap_or((v, ""));
                    self.last_clean.insert(k["cleaned|".len()..].to_string(), day.to_string());
                    if !what.is_empty() {
                        self.last_clean_what.insert(k["cleaned|".len()..].to_string(), what.to_string());
                    }
                }
                "large" => self.large_idx = v.parse().unwrap_or(1).min(LARGE_CHOICES.len() - 1),
                "to_trash" => self.to_trash = v == "1",
                "heat" => self.size_heat = v == "1",
                "theme" => self.theme = v.parse().unwrap_or(0).min(2),
                "fresh" => self.fresh_idx = v.parse().unwrap_or(2).min(FRESH_CHOICES.len() - 1),
                "dupsize" => self.dup_min_idx = v.parse().unwrap_or(3).min(DUP_MIN.len() - 1),
                "lang" => crate::i18n::set_en(v == "en"),
                "skip" => self.update_skip = v.to_string(),
                "win" => {
                    if let Some((rect, max)) = parse_window(v) {
                        self.win = Some(rect);
                        self.win_max = max;
                    }
                }
                _ => {}
            }
        }
    }

    fn save_settings(&self) {
        let Some(path) = settings_path() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = format!(
            "fresh={}\nroot={}\nlarge={}\nto_trash={}\nheat={}\ntheme={}\ndupsize={}\nlang={}\nskip={}\n",
            self.fresh_idx,
            self.root,
            self.large_idx,
            self.to_trash as u8,
            self.size_heat as u8,
            self.theme,
            self.dup_min_idx,
            if crate::i18n::en() { "en" } else { "ko" },
            self.update_skip
        );
        let mut text = text;
        let mut cleaned: Vec<(&String, &String)> = self.last_clean.iter().collect();
        cleaned.sort();
        for (drive, day) in cleaned {
            match self.last_clean_what.get(drive) {
                Some(what) => text.push_str(&format!("cleaned|{drive}={day}|{what}\n")),
                None => text.push_str(&format!("cleaned|{drive}={day}\n")),
            }
        }
        if let Some([x, y, w, h]) = self.win {
            text.push_str(&format!("win={x:.0},{y:.0},{w:.0},{h:.0},{}\n", self.win_max as u8));
        }
        let _ = user_rules::write_atomic(&path, &text);
    }

    /// 창의 위치 · 크기를 기억해 둔다(최소화 · 최대화한 동안의 값은 쓰지 않는다 — 되돌렸을 때의 자리를 지킨다).
    fn track_window(&mut self, ctx: &egui::Context) {
        let (outer, inner, max, min) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect, v.maximized.unwrap_or(false), v.minimized.unwrap_or(false))
        });
        if min {
            return;
        }
        self.win_max = max;
        if let (false, Some(outer), Some(inner)) = (max, outer, inner) {
            if inner.width() >= 200.0 && inner.height() >= 200.0 && outer.min.x > -30000.0 {
                self.win = Some([outer.min.x, outer.min.y, inner.width(), inner.height()]);
            }
        }
    }

    // ── 검사 · 삭제 ─────────────────────────────────────────

    fn start_scan(&mut self) {
        let root = normalize_root(&self.root);
        if !root.is_dir() {
            self.status = crate::tf!("폴더를 찾을 수 없습니다: {}", "Folder not found: {}", root.display());
            return;
        }
        if !is_local(&root) {
            self.status = format!("{} — {}", root.display(), crate::i18n::t(NOT_LOCAL));
            return;
        }
        if scan::is_protected_path(&root) {
            self.status = crate::tf!(
                "{} — 시스템 · 프로그램 폴더는 검사하지 않습니다.",
                "{} — system and program folders are not scanned.",
                root.display()
            );
            return;
        }
        if let Some(why) = user_rules::health() {
            self.status = crate::tf!("규칙 파일에 문제가 있어 검사하지 않습니다. 「설정」에서 고쳐 주세요 — {why}", "Not scanning: the rules file has a problem. Fix it in Settings — {why}");
            return;
        }
        self.root = root.display().to_string();
        self.save_settings();
        self.clean_filter = 0;
        // 돌고 있던 검사는 그만두게 한다(그 스레드는 스스로 끝난다).
        if let Busy::Scanning(old) = &self.busy {
            old.cancel.store(true, Ordering::Relaxed);
        }
        self.items.clear();
        self.scanned_root = root.clone();
        self.scanned_at = Some(std::time::SystemTime::now());
        self.busy = Busy::Scanning(scan::start(root, LARGE_CHOICES[self.large_idx].1, FRESH_CHOICES[self.fresh_idx].1));
    }

    fn start_clean(&mut self) {
        if !is_local(&self.scanned_root) {
            self.status = format!("{} — {}", self.scanned_root.display(), crate::i18n::t(NOT_LOCAL));
            return;
        }
        let jobs: Vec<Job> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| it.checked && !it.locked)
            .map(|(index, it)| Job { index, path: it.path.clone(), is_dir: it.is_dir, kind: it.kind, older_days: it.older_days, scanned_at: self.scanned_at, size: it.size })
            .collect();
        if jobs.is_empty() {
            return;
        }
        self.save_settings();
        self.busy = Busy::Cleaning(clean::start(self.scanned_root.clone(), jobs, self.to_trash));
    }

    /// 돌고 있는 작업의 진행을 읽고, 끝났으면 결과를 받는다.
    fn poll(&mut self, ctx: &egui::Context) {
        self.poll_sizes(ctx);
        match &self.busy {
            Busy::Idle => return,
            Busy::Scanning(sh) => {
                let done = sh.result.lock().unwrap().take();
                if let Some(items) = done {
                    let stopped = sh.cancel.load(Ordering::Relaxed);
                    // 미리 골라 두지 않는다 — 지울 것은 사용자가 직접(또는 「추천 선택」으로) 고른다.
                    let total: u64 = items.iter().map(|i| i.size).sum();
                    self.status = crate::tf!("{} — 후보 {}개, {}", "{} — {} candidates, {}",
                        if stopped { crate::i18n::t("검사를 중지했습니다(일부만 찾음)") } else { crate::i18n::t("검사를 마쳤습니다") },
                        items.len(),
                        format_size(total)
                    );
                    self.items = items;
                    self.busy = Busy::Idle;
                    self.sort_items();
                } else {
                    self.status = crate::tf!("검사 중… 파일 {}개 — {}", "Scanning… {} files — {}",
                        group_digits(sh.files.load(Ordering::Relaxed)),
                        sh.current.lock().unwrap()
                    );
                }
            }
            Busy::Cleaning(sh) => {
                let done = sh.result.lock().unwrap().take();
                if let Some(outcomes) = done {
                    let freed = sh.freed.load(Ordering::Relaxed);
                    let mut gone = vec![false; self.items.len()];
                    let mut failed = 0;
                    for o in outcomes {
                        // 목록이 그 사이에 달라졌더라도 죽지 않게 자리를 확인한다.
                        let Some(it) = self.items.get_mut(o.index) else { continue };
                        match o.error {
                            None => gone[o.index] = true,
                            Some(e) => {
                                failed += 1;
                                it.checked = false;
                                it.note = crate::tf!("지우지 않았습니다: {e}", "Not deleted: {e}");
                            }
                        }
                    }
                    let mut i = 0;
                    self.items.retain(|_| {
                        i += 1;
                        !gone[i - 1]
                    });
                    self.status = if self.to_trash {
                        crate::tf!("휴지통으로 보냈습니다. 비워야 공간이 생깁니다. (확보 {})", "Moved to the Recycle Bin; empty it to free space. (Freed {})", format_size(freed))
                    } else {
                        crate::tf!("{} 확보했습니다.", "Freed {}.", format_size(freed))
                    };
                    self.drives = list_drives();
                    self.size_cache.clear(); // 지웠으니 잰 값이 달라졌다
                    // 실제로 공간이 생겼을 때만 정리한 것으로 적는다.
                    if freed > 0 && gone.iter().any(|g| *g) {
                        let root = self.scanned_root.clone();
                        self.mark_cleaned(&root, &format!("clean {} items {}", gone.iter().filter(|g| **g).count(), format_size(freed)));
                    }
                    if failed > 0 {
                        self.status += &crate::tf!(" 지우지 못한 항목 {failed}개.", " {failed} items not deleted.");
                    }
                    self.busy = Busy::Idle;
                } else {
                    self.status = crate::tf!("삭제 중… {} 확보 — {}", "Deleting… {} freed — {}",
                        format_size(sh.freed.load(Ordering::Relaxed)),
                        sh.current.lock().unwrap()
                    );
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    // ── 폴더 용량 ───────────────────────────────────────────

    /// `dir` 의 용량 그래프를 연다. 검사 위치도 그 폴더로 맞춘다.
    fn open_sizes(&mut self, dir: PathBuf) {
        if let Some(job) = self.size_job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if !dir.is_dir() {
            self.status = crate::tf!("폴더를 찾을 수 없습니다: {}", "Folder not found: {}", dir.display());
            return;
        }
        self.root = dir.display().to_string();
        self.view = View::Sizes;
        match self.size_cache.get(&dir) {
            Some(cached) => {
                self.size_entries = cached.clone();
                self.sort_sizes();
            }
            None => {
                self.size_entries.clear();
                self.size_order.clear();
                self.size_job = Some(sizes::start(dir.clone()));
            }
        }
        self.size_dir = dir;
    }

    /// 지우거나 합치거나 압축하는 중인가 — 이 동안은 닫지도, 업데이트하지도 않는다.
    /// 드라이브가 생기거나 없어졌으면(USB 를 꽂거나 뽑았으면) 드라이브 목록을 다시 읽는다.
    /// 목록은 뒤에서 읽는다 — 응답 없는 네트워크 드라이브가 화면을 멈추게 하지 않도록.
    /// 작업 중에는 건드리지 않고, 끝난 뒤에 반영한다.
    fn poll_drives(&mut self, ctx: &egui::Context) {
        let watch = self.drive_watch.get_or_insert_with(|| {
            self.drive_seen = self.drives.iter().map(|d| d.root.clone()).collect();
            let shared = Arc::new(Mutex::new(self.drive_seen.clone()));
            let (out, ctx) = (shared.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let now: Vec<String> = list_drives().into_iter().map(|d| d.root).collect();
                let mut last = out.lock().unwrap();
                if *last != now {
                    *last = now;
                    drop(last);
                    ctx.request_repaint();
                }
            });
            shared
        });
        let now = watch.lock().unwrap().clone();
        if now == self.drive_seen || self.working() {
            return;
        }
        self.drive_seen = now;
        self.drives = list_drives();
        self.size_cache.clear();
        self.drive_info = health::start();
        // 보고 있던 드라이브가 없어졌으면 첫 드라이브로 옮긴다.
        let here = normalize_root(&self.root);
        if !self.drives.iter().any(|d| here.starts_with(&d.root)) {
            if let Some(first) = self.drives.first().map(|d| d.root.clone()) {
                self.status = crate::i18n::t("드라이브가 제거되어 첫 드라이브로 옮겼습니다.").to_string();
                self.open_sizes(PathBuf::from(first));
            }
        }
    }

    fn working(&self) -> bool {
        matches!(self.busy, Busy::Cleaning(_)) || self.dup_del.is_some() || self.git_run.is_some() || self.trash_job.is_some()
    }

    fn start_update(&mut self) {
        let Some(release) = self.update_release.clone() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        let version = &release.version;
        self.status = crate::tf!("새 버전(v{version})을 내려받는 중입니다…", "Downloading version v{version}…");
        std::thread::spawn(move || {
            let _ = tx.send(crate::update::install(&release));
        });
        self.update_job = Some(rx);
    }

    /// 새 버전을 알린다 — 건너뛴 버전이면 조용히 둔다.
    fn offer_update(&mut self, release: crate::update::Release) {
        if release.version == self.update_skip {
            return;
        }
        self.update = Some(release.version.clone());
        self.update_release = Some(release);
        self.update_card = true;
    }

    fn poll_update(&mut self, ctx: &egui::Context) {
        if let Some(found) = self.update_check.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update_check = None;
            let fake = std::env::var("DISKCLEANER_FAKE_UPDATE").ok().filter(|v| !v.is_empty()).map(|v| crate::update::fake(&v));
            if let Some(release) = fake.or(found) {
                self.offer_update(release);
            }
        }
        if let Some(done) = self.update_job.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update_job = None;
            match done {
                // 새 버전을 이미 띄웠다 — 이쪽은 닫는다.
                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(why) => self.status = crate::tf!("업데이트하지 못했습니다 — {why}", "Update failed — {why}"),
            }
        }
        if self.update_check.is_some() || self.update_job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
    }

    /// 새 버전 알림 카드(창 오른쪽 위).
    fn update_card(&mut self, ctx: &egui::Context) {
        if !self.update_card {
            return;
        }
        let Some(release) = self.update_release.clone() else { return };
        // 이 운영체제용 실행 파일(크기를 안다)과 해시가 릴리스에 있어야 설치한다.
        let can_install = release.has_sum && ghupdate::can_install();
        let busy = (can_install && (self.working() || self.update_job.is_some())).then(|| crate::i18n::t("작업이 끝난 뒤에 할 수 있습니다").to_string());
        let icon = app_icon_texture(ctx);
        let current = crate::update::current();
        let card = ghupdate::card::Card {
            current: &current,
            release: &release,
            icon: Some(&icon),
            primary: egui::Color32::from_rgb(0x2f, 0x6f, 0xe0),
            english: crate::i18n::en(),
            can_install,
            blocked: busy.as_deref(),
            top: CAPTION_H,
        };
        match ghupdate::card::show(ctx, &card) {
            Some(ghupdate::card::Choice::Update) => {
                self.update_card = false;
                if can_install {
                    self.start_update();
                } else {
                    open_folder(Path::new(&release.page));
                }
            }
            Some(ghupdate::card::Choice::Later) => self.update_card = false,
            Some(ghupdate::card::Choice::Skip) => {
                self.update_card = false;
                self.update = None;
                self.update_release = None;
                self.update_skip = release.version.clone();
                self.save_settings();
            }
            Some(ghupdate::card::Choice::Notes) => open_folder(Path::new(&release.page)),
            None => {}
        }
    }

    /// 폴더 용량을 줄 세운다. 그래프는 늘 큰 순서(조각과 색이 정렬에 따라 바뀌지 않게)이고,
    /// 목록만 고른 기준을 따른다 — `size_order` 가 목록에 보일 순서다. 「이 폴더에 바로 든 파일」 줄은 늘 맨 위.
    fn sort_sizes(&mut self) {
        self.size_entries.sort_by(|a, b| a.is_dir.cmp(&b.is_dir).then(b.size.cmp(&a.size)).then_with(|| a.name.cmp(&b.name)));
        let (key, desc) = self.size_sort;
        let entries = &self.size_entries;
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by(|&x, &y| {
            let (a, b) = (&entries[x], &entries[y]);
            let by = match key {
                0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                1 => a.newest.cmp(&b.newest),
                _ => a.size.cmp(&b.size),
            };
            let by = if desc { by.reverse() } else { by };
            a.is_dir.cmp(&b.is_dir).then(by).then(x.cmp(&y))
        });
        self.size_order = order;
    }

    fn poll_sizes(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.size_job else { return };
        let done = job.done.load(Ordering::Relaxed);
        let entries = job.entries.lock().unwrap().clone();
        self.size_entries = entries;
        self.sort_sizes();
        if done {
            self.size_cache.insert(self.size_dir.clone(), self.size_entries.clone());
            self.size_job = None;
        } else {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }

    // ── 내 규칙 ─────────────────────────────────────────────

    /// 규칙을 더하고 파일에 적는다. 받을 수 없는 규칙이면 이유를 알리고 그만둔다.
    fn add_rule(&mut self, rule: UserRule) -> bool {
        if let Err(why) = rule.check() {
            self.rule_msg = why;
            return false;
        }
        if self.user_rules.contains(&rule) {
            self.rule_msg = crate::i18n::t("이미 있는 규칙입니다.").into();
            return false;
        }
        if !rule.group.is_empty() {
            let _ = crate::groups::add(&rule.group);
        }
        self.user_rules.push(rule);
        self.rules_changed(crate::i18n::t("규칙을 추가했습니다."));
        true
    }

    /// 규칙이 바뀌었다 — 파일에 적고, 지금 목록은 옛 기준으로 찾은 것이라 비운다.
    fn rules_changed(&mut self, done: &str) {
        self.rule_msg = match user_rules::save(&self.user_rules) {
            Ok(()) => crate::tf!("{done} 다시 검사하면 반영됩니다.", "{done} Scan again to apply."),
            Err(e) => crate::tf!("규칙 파일에 저장하지 못했습니다: {e}", "Could not write the rules file: {e}"),
        };
        if let Busy::Scanning(sh) = &self.busy {
            sh.cancel.store(true, Ordering::Relaxed);
        }
        if !matches!(self.busy, Busy::Cleaning(_)) {
            self.items.clear();
            self.scanned_root = PathBuf::new();
        }
    }

    /// 「판정 기준」 — 위에 규칙 추가 칸, 아래에 분류별 기준. 분류마다 내 규칙과 내장 기준을 같이 보여 준다.
    fn rules_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let mut remove = None;
            let mut add = false;
            let mut open = false;
            // 분류의 「내 규칙 추가」를 누르면 그 분류를 채워 추가 칸으로 올라간다.
            let mut add_to: Option<String> = None;
            // 규칙 · 분류의 사용/사용 안 함을 바꿨다.
            let mut toggle: Option<usize> = None;
            let mut toggle_group: Option<String> = None;
            let mut fresh_idx = self.fresh_idx;

            // ── 일반 설정 ──
            let mut general_changed = false;
            let mut open_dir = false;
            egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(14.0)).rounding(8.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.strong(crate::i18n::t("일반"));
                ui.add_space(6.0);
                egui::Grid::new("general").num_columns(2).spacing([20.0, 12.0]).show(ui, |ui| {
                    ui.label(crate::i18n::t("언어"));
                    ui.horizontal(|ui| {
                        if let Some(i) = segmented(ui, "seg-lang", crate::i18n::en() as usize, &["한국어", "English"]) {
                            crate::i18n::set_en(i == 1);
                            general_changed = true;
                        }
                    });
                    ui.end_row();
                    ui.label(crate::i18n::t("테마"));
                    ui.horizontal(|ui| {
                        let names = [crate::i18n::t("시스템 설정"), crate::i18n::t("밝게"), crate::i18n::t("어둡게")];
                        if let Some(i) = segmented(ui, "seg-theme", self.theme as usize, &names) {
                            self.theme = i as _;
                            apply_theme(ui.ctx(), self.theme);
                            general_changed = true;
                        }
                    });
                    ui.end_row();
                    ui.label(crate::i18n::t("삭제 방식"));
                    ui.horizontal(|ui| {
                        let names = [crate::i18n::t("휴지통으로 보내기"), crate::i18n::t("영구 삭제")];
                        if let Some(i) = segmented(ui, "seg-trash", !self.to_trash as usize, &names) {
                            self.to_trash = i == 0;
                            general_changed = true;
                        }
                        ui.weak(crate::i18n::t("정리할 때 다시 선택할 수 있습니다"));
                    });
                    ui.end_row();
                    ui.label(crate::i18n::t("큰 파일 기준"));
                    egui::ComboBox::from_id_salt("set-large").width(150.0).selected_text(crate::i18n::t(LARGE_CHOICES[self.large_idx].0)).show_ui(ui, |ui| {
                        for (i, (name, _)) in LARGE_CHOICES.iter().enumerate() {
                            general_changed |= ui.selectable_value(&mut self.large_idx, i, crate::i18n::t(name)).changed();
                        }
                    });
                    ui.end_row();
                    ui.label(crate::i18n::t("중복 파일 최소 크기"));
                    egui::ComboBox::from_id_salt("set-dupmin").width(150.0).selected_text(crate::i18n::t(DUP_MIN[self.dup_min_idx].0)).show_ui(ui, |ui| {
                        for (i, (name, _)) in DUP_MIN.iter().enumerate() {
                            general_changed |= ui.selectable_value(&mut self.dup_min_idx, i, crate::i18n::t(name)).changed();
                        }
                    });
                    ui.end_row();
                    ui.label(crate::i18n::t("설정 파일"));
                    if ui.button(crate::i18n::t("설정 폴더 열기")).on_hover_text(crate::i18n::t("설정과 내 규칙 파일이 든 폴더를 엽니다")).clicked() {
                        open_dir = true;
                    }
                    ui.end_row();
                });
            });
            if general_changed {
                self.save_settings();
            }
            if open_dir {
                if let Some(dir) = settings_path().and_then(|p| p.parent().map(Path::to_path_buf)) {
                    let _ = std::fs::create_dir_all(&dir);
                    open_folder(&dir);
                }
            }
            ui.add_space(12.0);
            ui.strong(crate::i18n::t("판정 기준"));
            ui.add(egui::Label::new(crate::i18n::t("정리 후보는 아래 기준으로만 선택합니다. 이름뿐 아니라 프로젝트 파일, 위치, 바뀌지 않은 기간을 함께 봅니다.")).wrap());
            // 판정 표시 설명 — 한 줄에 하나씩, 목록에 나오는 색 그대로.
            ui.add_space(4.0);
            for (kind, text) in [
                (0, crate::i18n::t("안전하게 지울 수 있는 항목")),
                (1, crate::i18n::t("직접 확인하고 선택해야 하는 항목")),
                (2, crate::i18n::t("되돌리기 어렵거나, 사용 중이거나, 내 자료일 수 있는 항목")),
                (3, crate::i18n::t("검사하지 않는 곳")),
            ] {
                ui.horizontal(|ui| {
                    // 표시 칸의 너비를 맞춰 설명이 한 줄로 선다.
                    ui.allocate_ui_with_layout(egui::vec2(60.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| match kind {
                        0 => badge(ui, true),
                        1 => badge(ui, false),
                        2 => {
                            risk_badge(ui);
                        }
                        _ => badge_word(ui, egui::Color32::TRANSPARENT, crate::i18n::t("제외"), true),
                    });
                    ui.label(text);
                });
            }
            ui.add_space(8.0);

            // 분류 목록 — 내장 분류 차례대로, 그 뒤에 사용자가 새로 만든 분류.
            let mut groups: Vec<String> = Vec::new();
            // 분류 목록은 설정 폴더의 groups.toml 에서 온다. 거기 없는 분류를 쓴 규칙이 있으면 뒤에 붙인다.
            for g in crate::groups::all().into_iter().map(|g| g.name).chain(self.user_rules.iter().map(|r| r.group_or_default().to_string())) {
                if !groups.contains(&g) {
                    groups.push(g);
                }
            }

            // ── 규칙 추가 ── 이름표를 한 줄에 맞춰 세우고, 줄 사이를 넉넉히 둔다.
            let form = egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(14.0)).rounding(8.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.strong(crate::i18n::t("내 규칙 추가"));
                ui.add_space(8.0);
                let d = &mut self.rule_draft;
                egui::Grid::new("rule-form").num_columns(2).spacing([16.0, 12.0]).show(ui, |ui| {
                    ui.label(crate::i18n::t("분류"));
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("rule-group")
                            .selected_text(if d.group.is_empty() { crate::i18n::t("선택") } else { d.group.as_str() })
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for g in &groups {
                                    ui.selectable_value(&mut d.group, g.clone(), crate::i18n::t(g));
                                }
                            });
                        ui.add(edit_line(&mut d.group).hint_text(crate::i18n::t("또는 새 분류 이름(언어 · 에이전트 · 도구)")).desired_width((FORM_W - ui.min_rect().width() - ui.spacing().item_spacing.x - 12.0).max(120.0)));
                    });
                    ui.end_row();

                    ui.label(crate::i18n::t("종류"));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        ui.radio_value(&mut d.exclude, false, crate::i18n::t("정리 대상"));
                        ui.radio_value(&mut d.exclude, true, crate::i18n::t("검사에서 제외"));
                    });
                    ui.end_row();

                    ui.label(crate::i18n::t("대상"));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        ui.radio_value(&mut self.rule_by_path, false, crate::i18n::t("폴더 이름"));
                        ui.radio_value(&mut self.rule_by_path, true, crate::i18n::t("고정 경로"));
                    });
                    ui.end_row();

                    if self.rule_by_path {
                        ui.label(crate::i18n::t("경로"));
                        ui.horizontal(|ui| {
                            ui.add(edit_line(&mut d.path).id(egui::Id::new("rule-path")).hint_text(crate::i18n::t("예: D:\\lumi-target")).desired_width(FORM_W - 12.0));
                            if ui.button(crate::i18n::t("찾아보기…")).clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    d.path = dir.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                    } else {
                        ui.label(crate::i18n::t("폴더 이름"));
                        ui.add(edit_line(&mut d.name).id(egui::Id::new("rule-name")).hint_text(crate::i18n::t("예: out")).desired_width(FORM_W - 12.0));
                        ui.end_row();
                        if !d.exclude {
                            ui.label(crate::i18n::t("옆에 있어야 할 파일"));
                            ui.horizontal(|ui| {
                                ui.add(edit_line(&mut d.marker).hint_text(crate::i18n::t("예: *.lumiproj, Cargo.toml — 비워 두면 폴더 이름만으로 판단")).desired_width(FORM_W - 12.0));
                            });
                            ui.end_row();
                            ui.label(crate::i18n::t("위치 조건"));
                            ui.checkbox(&mut d.in_git, crate::i18n::t("Git 저장소 안에서만")).on_hover_text(crate::i18n::t("위쪽 폴더에 .git 이 있을 때만 적용합니다. 버전 관리로 되살릴 수 있는 것만 지우려 할 때 씁니다"));
                            ui.end_row();
                        }
                    }

                    if !d.exclude {
                        ui.label(crate::i18n::t("범위"));
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut d.days).range(0..=3650).suffix(crate::i18n::t("일")));
                            ui.weak(if d.days == 0 { crate::i18n::t("0일 = 폴더를 통째로") } else { crate::i18n::t("넘게 바뀌지 않은 파일만(폴더는 남김)") });
                        });
                        ui.end_row();

                        ui.label(crate::i18n::t("추천"));
                        ui.checkbox(&mut d.recommended, crate::i18n::t("안전하게 지울 수 있을 때만 체크"));
                        ui.end_row();
                    }

                    ui.label(crate::i18n::t("설명"));
                    ui.add(edit_line(&mut d.note).hint_text(crate::i18n::t("목록에 표시할 한 줄 설명(생략 가능)")).desired_width(FORM_W - 12.0));
                    ui.end_row();
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if primary_button(ui, crate::i18n::t("규칙 추가"), true).clicked() {
                        add = true;
                    }
                    ui.add_space(12.0);
                    if ui.button(crate::i18n::t("규칙 파일 편집")).on_hover_text(crate::i18n::t("내 규칙 전체를 글로 편집합니다")).clicked() {
                        open = true;
                    }
                });
                if !self.rule_msg.is_empty() {
                    ui.add_space(6.0);
                    if self.rule_err {
                        let ink = if ui.visuals().dark_mode { egui::Color32::from_rgb(0xff, 0x8a, 0x80) } else { egui::Color32::from_rgb(0xb3, 0x1b, 0x1b) };
                        ui.add(egui::Label::new(egui::RichText::new(format!("⚠ {}", self.rule_msg)).strong().color(ink)).wrap());
                    } else {
                        ui.add(egui::Label::new(&self.rule_msg).wrap());
                    }
                }
            });
            if self.rule_focus {
                self.rule_focus = false;
                form.response.scroll_to_me(Some(egui::Align::TOP));
            }
            ui.add_space(12.0);

            // ── 분류 추가 ── 분류 목록은 설정 폴더의 groups.toml 에 적힌다.
            let mut add_group = false;
            let mut remove_group: Option<String> = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.strong(crate::i18n::t("분류"));
                let edit = ui.add(edit_line(&mut self.new_group).hint_text(crate::i18n::t("새 분류 이름(예: 내 도구)")).desired_width(220.0));
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button(crate::i18n::t("분류 추가")).on_hover_text(crate::i18n::t("빈 분류를 만듭니다. 그 아래에 내 규칙을 추가할 수 있습니다")).clicked() || enter {
                    add_group = true;
                }
            });
            ui.add_space(8.0);

            // ── 분류별 기준 ──
            for group in &groups {
                let mine: Vec<usize> = (0..self.user_rules.len()).filter(|&i| self.user_rules[i].group_or_default() == group).collect();
                let builtin: Vec<&(&str, &str, &str, bool)> = CRITERIA.iter().filter(|c| c.0 == group).collect();
                let mine_empty = mine.is_empty();
                let builtin_empty = builtin.is_empty();
                let gname = crate::i18n::t(group); // 보이는 이름(분류를 가리는 데는 한국어 이름을 쓴다)
                let group_off = self.rules_off.contains(group);
                let mut title = if mine.is_empty() {
                    crate::tf!("{gname}  ({}가지)", "{gname}  ({})", builtin.len())
                } else {
                    crate::tf!("{gname}  ({}가지 · 내 규칙 {})", "{gname}  ({} · my rules {})", builtin.len() + mine.len(), mine.len())
                };
                if group_off {
                    title += &crate::tf!(" — 사용 안 함", " — off");
                }
                egui::CollapsingHeader::new(egui::RichText::new(title).strong()).id_salt(group).default_open(true).show(ui, |ui| {
                    ui.add_space(4.0);
                    // 내 규칙이 먼저 — 검사 때도 내장 기준보다 먼저 본다.
                    // 내장 기준은 분류 단위로 켜고 끈다(「공통」은 늘 쓴다).
                    if !builtin.is_empty() && group != crate::groups::COMMON {
                        let mut on = !group_off;
                        if ui.checkbox(&mut on, crate::i18n::t("이 분류의 내장 기준 사용")).on_hover_text(crate::i18n::t("끄면 이 분류의 내장 기준은 검사에서 빠집니다. 내 규칙은 따로 켜고 끕니다")).changed() {
                            toggle_group = Some(group.clone());
                        }
                        ui.add_space(6.0);
                    }
                    for i in mine {
                        let r = &self.user_rules[i];
                        ui.horizontal_top(|ui| {
                            let mut on = !r.disabled;
                            if ui.add(egui::Checkbox::without_text(&mut on)).on_hover_text(crate::i18n::t("이 규칙을 사용합니다")).changed() {
                                toggle = Some(i);
                            }
                            if r.disabled {
                                ui.disable();
                            }
                            if r.exclude {
                                badge_word(ui, egui::Color32::TRANSPARENT, crate::i18n::t("제외"), true);
                            } else {
                                badge(ui, r.recommended);
                            }
                            ui.add_space(4.0);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                                if ui.button(crate::i18n::t("지우기")).on_hover_text(crate::i18n::t("규칙만 삭제합니다")).clicked() {
                                    remove = Some(i);
                                }
                                ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.horizontal_wrapped(|ui| {
                                        ui.add(egui::Label::new(r.target_text()).wrap());
                                        ui.label(egui::RichText::new(crate::i18n::t("내 규칙")).small().color(palette(ui)[0]));
                                    });
                                    ui.add(egui::Label::new(egui::RichText::new(r.condition_text()).weak().size(12.5)).wrap());
                                });
                            });
                        });
                        ui.add_space(9.0);
                    }
                    for (_, what, when, recommended) in builtin {
                        ui.horizontal_top(|ui| {
                            if group_off {
                                ui.disable();
                            }
                            badge(ui, *recommended);
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                if *what == crate::rules::FRESH_ROW {
                                    // 기간을 여기서 정한다.
                                    ui.horizontal(|ui| {
                                        ui.label(crate::i18n::t(what));
                                        ui.add_space(6.0);
                                        ui.weak(crate::i18n::t("기준 기간"));
                                        egui::ComboBox::from_id_salt("fresh")
                                            .width(84.0)
                                            .selected_text(crate::i18n::t(FRESH_CHOICES[fresh_idx].0))
                                            .show_ui(ui, |ui| {
                                                for (i, (name, _)) in FRESH_CHOICES.iter().enumerate() {
                                                    ui.selectable_value(&mut fresh_idx, i, crate::i18n::t(name));
                                                }
                                            })
                                            .response
                                            .on_hover_text(crate::i18n::t("이 기간 안에 바뀐 폴더는 추천하지 않습니다. 다시 검사하면 반영됩니다"));
                                    });
                                } else {
                                    ui.add(egui::Label::new(crate::i18n::t(what)).wrap());
                                }
                                ui.add(egui::Label::new(egui::RichText::new(crate::i18n::t(when)).weak().size(12.5)).wrap());
                            });
                        });
                        ui.add_space(9.0);
                    }
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if ui.button(crate::tf!("＋ {gname}에 내 규칙 추가", "＋ Add my rule to {gname}")).clicked() {
                            add_to = Some(group.clone());
                        }
                        // 직접 만든 분류는 비어 있을 때 지울 수 있다.
                        if !crate::groups::is_default(group) && builtin_empty && mine_empty {
                            if ui.button(crate::i18n::t("분류 삭제")).clicked() {
                                remove_group = Some(group.clone());
                            }
                        }
                    });
                });
                ui.add_space(8.0);
            }

            if let Some(group) = add_to {
                self.rule_draft.group = group;
                self.rule_focus = true;
                self.rule_msg = crate::tf!("「{}」에 추가할 규칙을 입력하세요.", "Enter a rule for \"{}\".", self.rule_draft.group);
            }
            if add {
                let mut rule = self.rule_draft.clone();
                for text in [&mut rule.group, &mut rule.name, &mut rule.path, &mut rule.marker, &mut rule.note] {
                    *text = text.trim().to_string();
                }
                if self.rule_by_path {
                    rule.name.clear();
                    rule.marker.clear();
                } else {
                    rule.path.clear();
                }
                if rule.exclude {
                    rule.marker.clear();
                    rule.days = 0;
                    rule.recommended = false;
                }
                let group = rule.group.clone();
                if self.add_rule(rule) {
                    // 같은 분류에 이어서 더하기 쉽게 분류는 남긴다.
                    self.rule_draft = UserRule { group, ..Default::default() };
                    self.rule_err = false;
                } else {
                    self.rule_err = true;
                    ui.memory_mut(|m| m.request_focus(egui::Id::new(if self.rule_by_path { "rule-path" } else { "rule-name" })));
                }
            }
            if add_group {
                let name = self.new_group.trim().to_string();
                match crate::groups::add(&name) {
                    Ok(()) => {
                        self.new_group.clear();
                        self.rule_err = false;
                        self.rule_msg = crate::tf!("분류 「{name}」을(를) 추가했습니다.", "Group \"{name}\" added.");
                    }
                    Err(e) => {
                        self.rule_err = true;
                        self.rule_msg = e;
                    }
                }
            }
            if let Some(name) = remove_group {
                match crate::groups::remove(&name) {
                    Ok(()) => {
                        self.rule_err = false;
                        self.rule_msg = crate::tf!("분류 「{name}」을(를) 삭제했습니다.", "Group \"{name}\" deleted.");
                    }
                    Err(e) => {
                        self.rule_err = true;
                        self.rule_msg = e;
                    }
                }
            }
            if fresh_idx != self.fresh_idx {
                self.fresh_idx = fresh_idx;
                self.save_settings();
                // 지금 목록은 옛 기간으로 판정한 것이라 비운다.
                if !matches!(self.busy, Busy::Cleaning(_) | Busy::Scanning(_)) {
                    self.items.clear();
                    self.scanned_root = PathBuf::new();
                }
                self.rule_err = false;
                self.rule_msg = crate::tf!("기준 기간을 바꿨습니다. 다시 검사하면 반영됩니다.", "Period changed. Scan again to apply.");
            }
            if let Some(i) = toggle {
                self.user_rules[i].disabled = !self.user_rules[i].disabled;
                let done = if self.user_rules[i].disabled { crate::i18n::t("규칙을 껐습니다.") } else { crate::i18n::t("규칙을 켰습니다.") };
                self.rules_changed(done);
            }
            if let Some(group) = toggle_group {
                let done = match self.rules_off.iter().position(|g| *g == group) {
                    Some(at) => {
                        self.rules_off.remove(at);
                        crate::i18n::t("분류를 켰습니다.")
                    }
                    None => {
                        self.rules_off.push(group);
                        crate::i18n::t("분류를 껐습니다.")
                    }
                };
                let saved = user_rules::save_off(&self.rules_off);
                self.rules_changed(done);
                if let Err(e) = saved {
                    self.rule_msg = crate::tf!("규칙 파일에 저장하지 못했습니다: {e}", "Could not write the rules file: {e}");
                }
            }
            if let Some(i) = remove {
                self.user_rules.remove(i);
                self.rules_changed(crate::i18n::t("규칙을 지웠습니다."));
            }
            if open {
                self.rule_err = false;
                // 파일이 없으면 설명이 든 빈 파일을 먼저 만든다.
                match user_rules::file_path() {
                    Some(path) => {
                        if !path.exists() {
                            let _ = user_rules::save(&self.user_rules);
                        }
                        self.rules_edit = Some(std::fs::read_to_string(&path).unwrap_or_default());
                        self.rules_edit_err.clear();
                    }
                    None => self.rule_msg = crate::i18n::t("설정 폴더를 찾지 못했습니다.").into(),
                }
            }
        });
    }

    /// 검사 대상이 이 컴퓨터의 디스크인가(드라이브 목록으로 판단 — 목록에 없는 곳은 아니라고 본다).
    fn target_local(&self) -> bool {
        let here = normalize_root(&self.root);
        self.drives
            .iter()
            .filter(|d| here.starts_with(&d.root))
            .max_by_key(|d| d.root.len())
            .is_some_and(|d| d.local)
    }

    fn stop(&mut self) {
        match &self.busy {
            Busy::Scanning(sh) => sh.cancel.store(true, Ordering::Relaxed),
            Busy::Cleaning(sh) => sh.cancel.store(true, Ordering::Relaxed),
            Busy::Idle => {}
        }
    }

    fn selected(&self) -> (usize, u64) {
        let mut n = 0;
        let mut size = 0;
        for it in self.items.iter().filter(|i| i.checked && !i.locked) {
            n += 1;
            size += it.size;
        }
        (n, size)
    }

    // ── 화면 ────────────────────────────────────────────────

    /// 캡션바 — 왼쪽에 앱 아이콘과 제품 이름, 오른쪽에 언어 · 테마 단추와 창 단추.
    fn caption_bar(&mut self, ctx: &egui::Context) {
        let own_frame = cfg!(windows); // 창틀을 직접 그리는가
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let frame = egui::Frame::none()
            .fill(egui::Color32::TRANSPARENT) // 바탕은 update 에서 둥글게 그린다
            .inner_margin(egui::Margin { left: 10.0, right: if own_frame { 0.0 } else { 8.0 }, top: 0.0, bottom: 0.0 });
        egui::TopBottomPanel::top("caption").exact_height(CAPTION_H).frame(frame).show(ctx, |ui| {
            if own_frame {
                // 빈 곳을 끌면 창이 움직이고, 두 번 누르면 최대화한다.
                let drag = ui.interact(ui.max_rect(), egui::Id::new("caption-drag"), egui::Sense::click_and_drag());
                if drag.double_clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                } else if drag.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
            // 포커스가 없으면 캡션바의 글과 아이콘이 흐려진다.
            if !ctx.input(|i| i.focused) {
                ui.multiply_opacity(0.45);
            }
            ui.horizontal_centered(|ui| {
                app_icon(ui);
                ui.add_space(4.0);
                let badge = product_badge(ui, self.update.as_deref());
                // 새 버전이 있을 때만 눌린다 — 알림 카드를 여닫는다.
                if self.update.is_some() && badge.clicked() {
                    self.update_card = !self.update_card;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if own_frame {
                        if caption_button(ui, CapIcon::Close).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if caption_button(ui, if maximized { CapIcon::Restore } else { CapIcon::Max }).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                        }
                        if caption_button(ui, CapIcon::Min).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                        ui.add_space(8.0);
                    }
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let mut cleanup = false;
                    // 누르면 밝게 ↔ 어둡게. 한 번도 안 눌렀으면 시스템 설정을 따른다.
                    let dark = ui.visuals().dark_mode;
                    let hint = if dark { crate::i18n::t("테마: 어둡게") } else { crate::i18n::t("테마: 밝게") };
                    if theme_button(ui).on_hover_text(hint).clicked() {
                        self.theme = if dark { 1 } else { 2 };
                        apply_theme(ctx, self.theme);
                        self.save_settings();
                    }
                    let en = crate::i18n::en();
                    if lang_button(ui).on_hover_text(if en { "Language: English → 한국어" } else { "언어: 한국어 → English" }).clicked() {
                        crate::i18n::set_en(!en);
                        self.save_settings();
                    }
                    if cfg!(windows) && self.target_local() {
                        ui.add_space(6.0);
                        cleanup = text_button(ui, crate::i18n::t("Windows 디스크 정리")).on_hover_text(crate::i18n::t("Windows가 관리하는 파일을 정리합니다")).clicked();
                    }
                    if cleanup {
                        self.open_windows_cleanup();
                    }
                    ui.add_space(6.0);
                    let free = self.trash_job.is_none() && self.trash_confirm.is_none();
                    if ui.add_enabled_ui(free, |ui| text_button(ui, crate::i18n::t("휴지통 비우기")).on_hover_text(crate::i18n::t("모든 드라이브의 휴지통을 비웁니다. 먼저 확인 창이 뜹니다"))).inner.clicked() {
                        self.trash_confirm = Some(clean::trash_usage());
                        self.armed_until = None;
                    }
                });
            });
        });
    }

    /// 검사 단추와 「큰 파일」 기준 — 폴더 용량 탭의 경로 줄(오른쪽에서 왼쪽으로 놓는 자리)에 둔다.
    /// 검사 대상은 따로 적지 않는다: 지금 보고 있는 폴더가 그대로 대상이다.
    fn scan_controls(&mut self, ui: &mut egui::Ui) {
        let idle = matches!(self.busy, Busy::Idle);
        let local = self.target_local();
        ui.add_enabled_ui(idle && !self.confirm, |ui| {
            if local {
                if primary_button(ui, crate::i18n::t("검사"), idle).on_hover_text(crate::tf!("{}에서 정리 후보를 찾습니다", "Finds candidates in {}", self.root)).clicked() {
                    self.view = View::Clean;
                    self.start_scan();
                }
            } else {
                primary_button(ui, crate::i18n::t("검사"), false).on_disabled_hover_text(crate::i18n::t(NOT_LOCAL));
            }
            egui::ComboBox::from_id_salt("large")
                .selected_text(crate::tf!("큰 파일 {}", "Large files {}", crate::i18n::t(LARGE_CHOICES[self.large_idx].0)))
                .show_ui(ui, |ui| {
                    for (i, (label, _)) in LARGE_CHOICES.iter().enumerate() {
                        ui.selectable_value(&mut self.large_idx, i, crate::i18n::t(label));
                    }
                })
                .response
                .on_hover_text(crate::i18n::t("이 크기 이상을 큰 파일로 봅니다"));
        });
    }

    /// Windows 의 「디스크 정리」를 지금 드라이브로 연다 — 업데이트 파일 · 이전 Windows 처럼 Windows 가 관리하는 것은 거기서 지운다.
    fn open_windows_cleanup(&mut self) {
        let drive: String = self.root.chars().take(2).collect();
        if let Err(e) = std::process::Command::new("cleanmgr.exe").arg("/d").arg(&drive).spawn() {
            self.status = crate::tf!("Windows 디스크 정리를 열지 못했습니다: {e}", "Could not open Windows Disk Cleanup: {e}");
        }
    }

    /// 정리 후보 탭의 맨 윗줄 — 고르는 단추(왼쪽)와 지우는 단추(오른쪽). 검사한 뒤에만 뜻이 있어 이 탭 안에 둔다.
    fn clean_actions(&mut self, ui: &mut egui::Ui, idle: bool) {
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_enabled_ui(idle && !self.confirm, |ui| {
            let filter = self.clean_filter;
            if ui.add(filter_button(ui, crate::i18n::t("확인 선택"), filter == 1)).on_hover_text(crate::i18n::t("「확인」 항목을 추가로 선택합니다. ⚠ 위험 · 잠김 항목은 빼고, 이미 선택한 항목은 유지합니다")).clicked() {
                self.clean_filter = 1;
                let (mut n, mut size) = (0usize, 0u64);
                for it in self.items.iter_mut().filter(|it| !it.recommended && !it.risky && !it.locked) {
                    it.checked = true;
                    n += 1;
                    size += it.size;
                }
                if n == 0 {
                    self.clean_filter = 0;
                }
                self.status = if n == 0 {
                    crate::tf!("「확인」 항목이 없습니다.", "No \"Check\" items.")
                } else {
                    crate::tf!("「확인」 항목 {n}개({})를 선택했습니다. 지우기 전에 정리 사유를 확인하세요.", "Selected {n} \"Check\" items ({}). Read the reasons before deleting.", format_size(size))
                };
            }
            if ui.add(filter_button(ui, crate::i18n::t("추천 선택"), filter == 2)).on_hover_text(crate::i18n::t("안전한 항목만 선택합니다(캐시 · 중간 산출물 · 오래된 임시 파일)")).clicked() {
                self.clean_filter = 2;
                let (mut n, mut size) = (0usize, 0u64);
                for it in &mut self.items {
                    it.checked = it.recommended && !it.locked;
                    if it.checked {
                        n += 1;
                        size += it.size;
                    }
                }
                if n == 0 {
                    self.clean_filter = 0;
                }
                // 무슨 일이 있었는지 알린다 — 추천이 하나도 없으면 눌러도 달라지는 것이 없어 보인다.
                self.status = if self.items.is_empty() {
                    crate::tf!("먼저 「검사」를 눌러 정리 후보를 찾으세요.", "Press \"Scan\" first to find candidates.")
                } else if n == 0 {
                    crate::tf!(
                        "추천 항목이 없습니다. 후보 {}개는 직접 확인해야 합니다.",
                        "Nothing recommended. All {} candidates need your own check.",
                        self.items.len()
                    )
                } else {
                    crate::tf!("추천 항목 {n}개({})를 선택했습니다.", "Selected {n} recommended items ({}).", format_size(size))
                };
            }
            if ui.button(crate::i18n::t("모두 해제")).clicked() {
                self.clean_filter = 0;
                for it in &mut self.items {
                    it.checked = false;
                }
            }
            // 필터에 가려 안 보이는데 선택되어 있는 항목은 숨기지 않고 알린다.
            let hidden = self.items.iter().filter(|it| it.checked && !filter_shows(self.clean_filter, it.recommended)).count();
            if hidden > 0 {
                ui.label(egui::RichText::new(crate::tf!("목록에 안 보이는 선택 항목 {hidden}개", "{hidden} selected items not shown")).color(WARN_COLOR));
            }
            if idle && !self.confirm {
                ui.separator();
                if ui.button(crate::i18n::t("다시 검사")).on_hover_text(crate::tf!("{}을(를) 다시 검사합니다", "Scans {} again", self.scanned_root.display())).clicked() {
                    self.root = self.scanned_root.display().to_string();
                    self.start_scan();
                }
            }
            });
            if !idle && ui.button(crate::i18n::t("  중지  ")).clicked() {
                self.stop();
            }
            let left_end = ui.cursor().left();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (n, size) = self.selected();
                if primary_button(ui, crate::i18n::t("선택 항목 정리"), idle && !self.confirm && n > 0).clicked() {
                    self.confirm = true;
                    self.confirm_ack = false;
                    self.confirm_ack_many = false;
                    self.armed_until = None;
                    // 위험 항목이 섞여 있으면 되돌릴 수 있는 휴지통을 먼저 권한다.
                    if self.items.iter().any(|it| it.checked && it.risky) {
                        self.to_trash = true;
                    }
                }
                if n > 0 {
                    ui.label(crate::tf!("선택 {n}개 · {}", "{n} selected · {}", format_size(size)));
                    ui.separator();
                }
                if !self.items.is_empty() {
                    let total: u64 = self.items.iter().map(|it| it.size).sum();
                    ui.weak(crate::tf!("전체 {}개 · {}", "{} in all · {}", self.items.len(), format_size(total)));
                }
                row_need(ui, left_end);
            });
        });
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(2.0);
    }

    /// 왼쪽 사이드바 — 드라이브마다 카드 한 장(사용 비율 원 그래프와 용량). 누르면 그 드라이브의 폴더 용량을 연다.
    fn sidebar(&mut self, ui: &mut egui::Ui, _idle: bool) {
        // 지금 위치가 든 드라이브 — 여러 개가 맞으면(macOS 의 `/` 와 `/Volumes/…`) 가장 긴 것.
        let here = normalize_root(&self.root);
        let current = self
            .drives
            .iter()
            .enumerate()
            .filter(|(_, d)| here.starts_with(&d.root))
            .max_by_key(|(_, d)| d.root.len())
            .map(|(i, _)| i);

        let mut pick = None;
        let mut refresh = false;
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.strong(crate::i18n::t("드라이브"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if refresh_button(ui).on_hover_text(crate::i18n::t("새로 고침")).clicked() {
                    refresh = true;
                }
            });
        });
        ui.add_space(6.0);
        ui.add_enabled_ui(!matches!(self.busy, Busy::Cleaning(_)) && !self.confirm, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                let body = egui::TextStyle::Body.resolve(ui.style());
                let small = egui::TextStyle::Small.resolve(ui.style());
                let text = ui.visuals().text_color();
                let weak = ui.visuals().weak_text_color();
                let series = palette(ui)[0];
                let track = ui.visuals().widgets.inactive.bg_fill;
                let border = ui.visuals().widgets.noninteractive.bg_stroke;
                let card_fill = ui.visuals().extreme_bg_color;
                let title = egui::FontId::proportional(body.size + 2.0);
                let infos = self.drive_info.lock().unwrap().clone();
                if infos.is_none() {
                    ui.ctx().request_repaint_after(Duration::from_millis(300));
                }

                for (i, d) in self.drives.iter().enumerate() {
                    let used = d.total.saturating_sub(d.free);
                    let frac = (used as f32 / d.total.max(1) as f32).clamp(0.0, 1.0);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 132.0), egui::Sense::click());
                    let p = ui.painter_at(rect.expand(1.0));
                    let card = rect.shrink(1.0);
                    let chosen = current == Some(i);
                    // 고른 카드는 엷은 강조색 바탕과 강조색 테두리, 나머지는 흰 바탕에 엷은 테두리
                    let fill = if chosen {
                        tint(card_fill, series, 0.08)
                    } else if resp.hovered() {
                        ui.visuals().faint_bg_color
                    } else {
                        card_fill
                    };
                    let stroke = if chosen { egui::Stroke::new(1.5_f32, series) } else { border };
                    p.rect(card, 10.0, fill, stroke);

                    let info = infos.as_ref().and_then(|m| m.get(&d.root));
                    let line = |s: String, font: &egui::FontId, color: egui::Color32, width: f32| {
                        let mut job = egui::text::LayoutJob::simple_singleline(s, font.clone(), color);
                        job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
                        ui.fonts(|f| f.layout_job(job))
                    };
                    let (l, r, t) = (card.left() + 14.0, card.right() - 14.0, card.top());

                    // ── 머리 줄: 드라이브 이름 · 볼륨 이름 │ 상태 ──
                    // 상태 — 색만으로 알리지 않고 글자를 같이 쓴다
                    let state = match info.map(|i| i.health.as_str()) {
                        Some("Healthy") => Some((egui::Color32::from_rgb(0x0a, 0xac, 0x23), crate::i18n::t("정상"))),
                        Some("Warning") => Some((egui::Color32::from_rgb(0xfb, 0xb3, 0x15), crate::i18n::t("주의"))),
                        Some("Unhealthy") => Some((egui::Color32::from_rgb(0xd9, 0x3a, 0x3a), crate::i18n::t("이상"))),
                        _ => None,
                    };
                    let mut title_right = r;
                    if let Some((dot, word)) = state {
                        let rc = p.text(egui::pos2(r, t + 21.0), egui::Align2::RIGHT_CENTER, word, small.clone(), text);
                        p.circle_filled(egui::pos2(rc.left() - 8.0, t + 21.0), 4.0, dot);
                        title_right = rc.left() - 18.0;
                    }
                    let name = p.text(egui::pos2(l, t + 21.0), egui::Align2::LEFT_CENTER, &d.name, title.clone(), text);
                    if let Some(label) = info.map(|i| i.label.clone()).filter(|s| !s.is_empty()) {
                        let g = line(label, &body, weak, title_right - name.right() - 8.0);
                        p.galley(egui::pos2(name.right() + 8.0, t + 21.0 - g.size().y / 2.0), g, weak);
                    }

                    // ── 가운데: 사용 비율 원 그래프 │ 남은 공간(크게) · 사용 / 전체 ──
                    let c = egui::pos2(l + 25.0, t + 68.0);
                    // 고리를 세 구간으로 본다 — 보통 · 주의(75%부터) · 위험(90%부터). 쓴 만큼을 구간마다 그 색으로 칠한다.
                    arc(&p, c, 21.0, 0.0, 1.0, 7.0, track);
                    let zones = [(0.0, USE_WARN, series), (USE_WARN, USE_DANGER, WARN_COLOR), (USE_DANGER, 1.0, DANGER_COLOR)];
                    for (from, to, color) in zones {
                        let end = frac.min(to);
                        if end - from > 0.004 {
                            arc(&p, c, 21.0, from, end, 7.0, color);
                        }
                    }
                    p.text(c, egui::Align2::CENTER_CENTER, format!("{:.0}%", frac * 100.0), small.clone(), text);
                    let x = l + 62.0;
                    let free = p.text(egui::pos2(x, t + 59.0), egui::Align2::LEFT_CENTER, format_size(d.free), title.clone(), text);
                    p.text(egui::pos2(free.right() + 5.0, t + 60.0), egui::Align2::LEFT_CENTER, crate::i18n::t("남음"), small.clone(), weak);
                    p.text(
                        egui::pos2(x, t + 79.0),
                        egui::Align2::LEFT_CENTER,
                        // 색만으로 알리지 않게 글자로도 적는다
                        crate::tf!("{} / {} 사용{}", "{} / {} used{}",
                            format_size(used),
                            format_size(d.total),
                            if frac >= USE_DANGER {
                                crate::i18n::t(" · 위험")
                            } else if frac >= USE_WARN {
                                crate::i18n::t(" · 주의")
                            } else {
                                ""
                            }
                        ),
                        small.clone(),
                        weak,
                    );

                    // ── 아래: 디스크 모델 · 종류 ──
                    let foot = match info {
                        Some(info) => {
                            let mut parts: Vec<&str> = [crate::i18n::t(info.kind.as_str()), info.fs.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
                            if !d.local {
                                parts.push(crate::i18n::t("정리 불가"));
                            }
                            (info.model.clone(), parts.join(" · "))
                        }
                        None if infos.is_none() => (crate::i18n::t("디스크 정보를 읽는 중…").to_string(), String::new()),
                        None => (String::new(), if d.local { String::new() } else { crate::i18n::t("정리 불가").to_string() }),
                    };
                    // 디스크 온도 — 모델 줄의 오른쪽 끝. 온도가 오를수록 파랑 → 초록 → 주황 → 빨강.
                    let temp_w = match info.and_then(|i| i.temp) {
                        Some((deg, warn)) => {
                            let color = temp_color(deg, warn);
                            let g = p.layout_no_wrap(format!("{deg}°C"), small.clone(), color);
                            let w = g.size().x;
                            p.galley(egui::pos2(r - w, t + 98.0), g, color);
                            w + 8.0
                        }
                        None => 0.0,
                    };
                    p.galley(egui::pos2(l, t + 98.0), line(foot.0, &small, text, r - l - temp_w), text);
                    // 마지막으로 정리한 날 — 종류 줄의 오른쪽 끝.
                    let cleaned = self.last_clean.get(&d.root).map(|day| crate::tf!("정리 {day}", "Cleaned {day}"));
                    let cleaned_w = match cleaned {
                        Some(textual) => {
                            let g = p.layout_no_wrap(textual, small.clone(), weak);
                            let w = g.size().x;
                            p.galley(egui::pos2(r - w, t + 113.0), g, weak);
                            w + 8.0
                        }
                        None => 0.0,
                    };
                    p.galley(egui::pos2(l, t + 113.0), line(foot.1, &small, weak, r - l - cleaned_w), weak);

                    if resp.clicked() {
                        pick = Some(d.root.clone());
                    }
                    resp.on_hover_text(if d.local {
                        crate::i18n::t("폴더 용량 보기")
                    } else {
                        crate::i18n::t("로컬 디스크가 아니어서 용량만 볼 수 있습니다")
                    });
                    ui.add_space(6.0);
                }
            });
        });
        if let Some(root) = pick {
            // 드라이브를 고르면 폴더 용량만 보여 준다 — 검사는 「검사」를 눌러야 시작한다.
            self.open_sizes(PathBuf::from(root));
        }
        if refresh {
            self.drives = list_drives();
            self.size_cache.clear();
            self.drive_info = health::start();
        }
    }

    /// 폴더별 용량 — 원 그래프(큰 것 일곱 개와 「그 밖」)와 전체 목록. 폴더를 누르면 그 안으로 들어간다.
    fn size_chart(&mut self, ui: &mut egui::Ui, idle: bool) {
        if self.size_dir.as_os_str().is_empty() {
            ui.centered_and_justified(|ui| {
                ui.weak(crate::i18n::t("드라이브를 선택하세요."));
            });
            return;
        }
        let whole = ui.max_rect(); // 이 탭의 내용 영역 — 떠 있는 표시의 자리를 잡는 데 쓴다
        let mut go: Option<PathBuf> = None;
        let mut sort_click: Option<u8> = None;
        // (폴더, 제외인가) — 목록의 오른쪽 단추 메뉴에서 고른 것
        let mut add_rule: Option<(PathBuf, bool)> = None;
        let total: u64 = self.size_entries.iter().map(|e| e.size).sum();

        // 경로 줄 — 위로 가는 화살표, 눌러서 바로 갈 수 있는 경로 조각, 오른쪽 끝에 합계.
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let parent = self.size_dir.parent().map(Path::to_path_buf);
            if up_button(ui, parent.is_some() && idle).on_hover_text(crate::i18n::t("위 폴더로")).clicked() {
                go = parent;
            }
            ui.add_space(6.0);
            // 조각마다 그 폴더까지의 경로
            let mut upto = PathBuf::new();
            let parts: Vec<(String, PathBuf)> = self
                .size_dir
                .components()
                .filter_map(|c| {
                    upto.push(c.as_os_str());
                    match c {
                        // `E:` 와 `\` 는 한 조각(`E:`)으로 보인다.
                        std::path::Component::Prefix(_) => None,
                        std::path::Component::RootDir => {
                            let name = upto.display().to_string();
                            let name = name.trim_end_matches(['\\', '/']).to_string();
                            Some((if name.is_empty() { "/".to_string() } else { name }, upto.clone()))
                        }
                        _ => Some((c.as_os_str().to_string_lossy().into_owned(), upto.clone())),
                    }
                })
                .collect();
            let last = parts.len().saturating_sub(1);
            for (i, (name, path)) in parts.iter().enumerate() {
                if i > 0 {
                    ui.weak("›");
                }
                if i == last {
                    ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate());
                } else if ui.add_enabled(idle, egui::Button::new(name).frame(false)).on_hover_text(path.display().to_string()).clicked() {
                    go = Some(path.clone());
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_space(4.0);
                // 보기 전환 — 원 그래프 / 히트맵
                let before = self.size_heat;
                ui.spacing_mut().item_spacing.x = 2.0;
                if chart_button(ui, true, self.size_heat).on_hover_text(format!("{} — {}", crate::i18n::t("히트맵"), crate::i18n::t("크기를 네모의 넓이로 보여 줍니다"))).clicked() {
                    self.size_heat = true;
                }
                if chart_button(ui, false, !self.size_heat).on_hover_text(crate::i18n::t("원 그래프")).clicked() {
                    self.size_heat = false;
                }
                ui.spacing_mut().item_spacing.x = 6.0;
                if before != self.size_heat {
                    self.save_settings();
                }
                ui.separator();
                self.scan_controls(ui);
                ui.separator();
                ui.label(crate::tf!("합계 {} · {}개", "Total {} · {} items", format_size(total), self.size_entries.len()));
            });
        });
        ui.add_space(2.0);
        ui.separator();
        ui.add_space(4.0);

        if self.size_entries.is_empty() || total == 0 {
            match &self.size_job {
                None => {
                    ui.weak(crate::i18n::t("이 폴더는 비어 있거나 읽을 수 없습니다."));
                }
                Some(job) => {
                    let left = job.pending.load(Ordering::Relaxed);
                    busy_screen(ui, crate::i18n::t("용량을 계산하는 중입니다…"), &crate::tf!("남은 폴더 {left}개", "{left} folders left"), false);
                }
            }
        } else {
            let colors = palette(ui);
            let other = ui.visuals().widgets.inactive.bg_fill; // 「그 밖」 — 색이 아니라 회색
            let body = egui::TextStyle::Body.resolve(ui.style());
            let small = egui::TextStyle::Small.resolve(ui.style());
            let text = ui.visuals().text_color();
            let weak = ui.visuals().weak_text_color();
            let size_sort = self.size_sort;
            let size_order = &self.size_order;
            let entries = &self.size_entries;
            let named = entries.len().min(PIE_SLICES);
            let rest: u64 = entries[named..].iter().map(|e| e.size).sum();
            let rest_files: u64 = entries[named..].iter().map(|e| e.files).sum();
            let pct = |size: u64| size as f64 / total as f64 * 100.0;

            let full = ui.available_size();
            let pie_w = 190.0_f32.min(full.y);
            let heat = self.size_heat;
            ui.horizontal_top(|ui| {
                // 히트맵에서 마우스가 놓인 항목(목록의 그 줄을 같이 밝힌다)
                let mut hover_exact: Option<usize> = None;
                let hovered: Option<usize> = if heat {
                    // ── 히트맵 — 네모의 넓이가 크기. 색은 목록의 색과 같다 ──
                    let w = (full.x * 0.56).min(full.x - 250.0).max(200.0);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, full.y.max(120.0)), egui::Sense::click());
                    let p = ui.painter_at(rect);
                    let shown = entries.iter().take(400).take_while(|e| e.size > 0).count();
                    let sizes: Vec<f32> = entries[..shown].iter().map(|e| e.size as f32).collect();
                    let cells = treemap(&sizes, rect);
                    let at = resp.hover_pos().and_then(|pos| cells.iter().position(|r| r.contains(pos)));
                    for (i, cell) in cells.iter().enumerate() {
                        let r = cell.shrink(1.0); // 네모 사이 2px
                        if r.width() < 1.0 || r.height() < 1.0 {
                            continue;
                        }
                        let color = if i < named { colors[i] } else { other };
                        p.rect_filled(r, 3.0, color);
                        if at == Some(i) {
                            p.rect_stroke(r, 3.0, egui::Stroke::new(2.0_f32, text));
                        }
                        if r.width() > 64.0 && r.height() > 30.0 {
                            let ink = ink_on(color);
                            let mut job = egui::text::LayoutJob::simple_singleline(crate::i18n::t(&entries[i].name).to_string(), body.clone(), ink);
                            job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 12.0);
                            let galley = ui.fonts(|f| f.layout_job(job));
                            p.galley(r.left_top() + egui::vec2(6.0, 5.0), galley, ink);
                            if r.height() > 48.0 && r.width() > 96.0 {
                                let line = format!("{} · {:.1}%", format_size(entries[i].size), pct(entries[i].size));
                                p.text(r.left_top() + egui::vec2(6.0, 25.0), egui::Align2::LEFT_TOP, line, small.clone(), ink);
                            }
                        }
                    }
                    if let Some(i) = at {
                        let e = &entries[i];
                        egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), egui::Id::new("heat-tip"), |ui| {
                            ui.strong(crate::i18n::t(&e.name));
                            ui.label(crate::tf!("{} · {:.1}% · 파일 {}개", "{} · {:.1}% · {} files", format_size(e.size), pct(e.size), group_digits(e.files)));
                        });
                        if e.is_dir && idle && resp.clicked() {
                            go = Some(e.path.clone());
                        }
                    }
                    hover_exact = at;
                    None
                } else {
                // ── 원 그래프 ──
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(pie_w, pie_w.min(full.y)), egui::Sense::click());
                let p = ui.painter_at(rect);
                let c = rect.center();
                let outer = rect.width().min(rect.height()) / 2.0 - 10.0;
                let thick = outer * 0.24;
                let mid = outer - thick / 2.0;
                let gap = 2.0 / mid / std::f32::consts::TAU; // 조각 사이 2px

                // 마우스가 놓인 조각(0..named = 폴더, named = 그 밖)
                let hovered = resp.hover_pos().and_then(|pos| {
                    let v = pos - c;
                    let r = v.length();
                    if r < outer - thick || r > outer {
                        return None;
                    }
                    let at = (v.x.atan2(-v.y) / std::f32::consts::TAU).rem_euclid(1.0);
                    let mut from = 0.0;
                    for i in 0..=named {
                        let size = if i < named { entries[i].size } else { rest };
                        let to = from + size as f32 / total as f32;
                        if at >= from && at < to {
                            return Some(i);
                        }
                        from = to;
                    }
                    None
                });

                let mut from = 0.0;
                for i in 0..=named {
                    let size = if i < named { entries[i].size } else { rest };
                    let to = from + size as f32 / total as f32;
                    if to - from > gap * 1.5 {
                        let color = if i < named { colors[i] } else { other };
                        let w = if hovered == Some(i) { thick + 6.0 } else { thick };
                        arc(&p, c, mid, from + gap / 2.0, to - gap / 2.0, w, color);
                    }
                    from = to;
                }
                // 가운데 — 합계
                p.text(c - egui::vec2(0.0, 9.0), egui::Align2::CENTER_CENTER, format_size(total), body.clone(), text);
                p.text(c + egui::vec2(0.0, 11.0), egui::Align2::CENTER_CENTER, crate::i18n::t("합계"), small.clone(), weak);

                if let Some(i) = hovered {
                    let (name, size, files) = if i < named {
                        (crate::i18n::t(&entries[i].name).to_string(), entries[i].size, entries[i].files)
                    } else {
                        (crate::tf!("그 밖 {}개", "{} others", entries.len() - named), rest, rest_files)
                    };
                    egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), egui::Id::new("pie-tip"), |ui| {
                        ui.strong(name);
                        ui.label(crate::tf!("{} · {:.1}% · 파일 {}개", "{} · {:.1}% · {} files", format_size(size), pct(size), group_digits(files)));
                    });
                    if i < named && entries[i].is_dir && idle && resp.clicked() {
                        go = Some(entries[i].path.clone());
                    }
                }

                hovered
                };

                ui.add_space(8.0);

                // ── 목록(범례를 겸한다) — 전체 항목, 큰 순 ──
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let row_h = 26.0;
                    // 머리글 — 누르면 그 기준으로 정렬하고, 다시 누르면 순서를 뒤집는다.
                    {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
                        let right = rect.right() - 8.0;
                        let date_w = if rect.width() > 420.0 { 92.0 } else { 0.0 };
                        let date_right = right - 58.0 - 84.0;
                        let cols = [
                            (0u8, crate::i18n::t("이름"), egui::Rect::from_min_max(egui::pos2(rect.left() + 20.0, rect.top()), egui::pos2(date_right - date_w, rect.bottom())), egui::Align2::LEFT_CENTER),
                            (1u8, crate::i18n::t("날짜"), egui::Rect::from_min_max(egui::pos2(date_right - date_w, rect.top()), egui::pos2(date_right + 6.0, rect.bottom())), egui::Align2::RIGHT_CENTER),
                            (2u8, crate::i18n::t("크기"), egui::Rect::from_min_max(egui::pos2(date_right + 6.0, rect.top()), egui::pos2(rect.right(), rect.bottom())), egui::Align2::RIGHT_CENTER),
                        ];
                        for (key, title, area, align) in cols {
                            if key == 1 && date_w == 0.0 {
                                continue;
                            }
                            let resp = ui.interact(area, ui.id().with(("size-sort", key)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(crate::i18n::t("누르면 이 기준으로 정렬합니다"));
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("sort {key}")));
                            let mark = if size_sort.0 != key { "" } else if size_sort.1 { " ▼" } else { " ▲" };
                            let color = if resp.hovered() || size_sort.0 == key { text } else { weak };
                            let at = match (key, align) {
                                (0, _) => egui::pos2(area.left() + 6.0, area.center().y),
                                (1, _) => egui::pos2(area.right() - 6.0, area.center().y),
                                _ => egui::pos2(right - 58.0, area.center().y),
                            };
                            ui.painter().text(at, align, format!("{title}{mark}"), body.clone(), color);
                            if resp.clicked() {
                                sort_click = Some(key);
                            }
                        }
                        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, ui.visuals().widgets.noninteractive.bg_stroke);
                    }
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, entries.len(), |ui, range| {
                        for row in range {
                            let Some(&i) = size_order.get(row) else { continue };
                            let e = &entries[i];
                            let sense = if e.is_dir && idle { egui::Sense::click() } else { egui::Sense::hover() };
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), sense);
                            let p = ui.painter_at(rect);
                            if resp.hovered() || hovered == Some(i.min(named)) || hover_exact == Some(i) {
                                p.rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
                            }
                            // 색 표시 — 원 그래프의 조각과 같은 색, 「그 밖」에 든 것은 회색
                            let sw = egui::Rect::from_center_size(egui::pos2(rect.left() + 12.0, rect.center().y), egui::vec2(12.0, 12.0));
                            p.rect_filled(sw, 3.0, if i < named { colors[i] } else { other });
                            // 크기 · 비율(오른쪽 맞춤), 이름(넘치면 줄임)
                            let right = rect.right() - 8.0;
                            p.text(egui::pos2(right, rect.center().y), egui::Align2::RIGHT_CENTER, format!("{:.1}%", pct(e.size)), body.clone(), weak);
                            p.text(egui::pos2(right - 58.0, rect.center().y), egui::Align2::RIGHT_CENTER, format_size(e.size), body.clone(), text);
                            // 마지막 변경일 — 안에 든 파일 가운데 가장 나중에 바뀐 날. 1년 넘게 그대로면 눈에 띄게.
                            let date_w = if rect.width() > 420.0 { 92.0 } else { 0.0 };
                            if date_w > 0.0 {
                                if let Some(t) = e.newest {
                                    let old = t.elapsed().is_ok_and(|d| d.as_secs() > 365 * 86_400);
                                    let day = chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d").to_string();
                                    p.text(egui::pos2(right - 58.0 - 84.0, rect.center().y), egui::Align2::RIGHT_CENTER, day, body.clone(), if old { text } else { weak });
                                }
                            }
                            let name_w = (right - 58.0 - 84.0 - date_w - (rect.left() + 26.0)).max(40.0);
                            let mut job = egui::text::LayoutJob::simple_singleline(crate::i18n::t(&e.name).to_string(), body.clone(), if e.is_dir { text } else { weak });
                            job.wrap = egui::text::TextWrapping::truncate_at_width(name_w);
                            let galley = ui.fonts(|f| f.layout_job(job));
                            p.galley(egui::pos2(rect.left() + 26.0, rect.center().y - galley.size().y / 2.0), galley, text);

                            if resp.clicked() {
                                go = Some(e.path.clone());
                            }
                            let resp = resp.on_hover_ui(|ui| {
                                ui.strong(e.path.display().to_string());
                                ui.label(crate::tf!("{} · {:.1}% · 파일 {}개", "{} · {:.1}% · {} files", format_size(e.size), pct(e.size), group_digits(e.files)));
                                if let Some(t) = e.newest {
                                    ui.label(crate::tf!("마지막 변경 {}", "Last changed {}", chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d")));
                                }
                                if e.is_dir {
                                    ui.weak(crate::i18n::t("누르면 들어갑니다"));
                                }
                            });
                            resp.context_menu(|ui| {
                                path_menu(ui, &e.path);
                                if e.is_dir {
                                    ui.separator();
                                    if ui.button(crate::i18n::t("정리 대상으로 추가…")).clicked() {
                                        add_rule = Some((e.path.clone(), false));
                                        ui.close_menu();
                                    }
                                    if ui.button(crate::i18n::t("검사에서 제외")).clicked() {
                                        add_rule = Some((e.path.clone(), true));
                                        ui.close_menu();
                                    }
                                }
                            });
                        }
                    });
                });
            });
        }

        // 계산 중 표시 — 그래프 아래쪽 가운데에 떠 있는 알약. 줄을 밀어내지 않는다.
        if let Some(job) = self.size_job.as_ref().filter(|_| !self.size_entries.is_empty()) {
            let left = job.pending.load(Ordering::Relaxed);
            egui::Area::new(egui::Id::new("measuring"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::CENTER_BOTTOM)
                .fixed_pos(egui::pos2(whole.center().x, whole.bottom() - 14.0))
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).rounding(16.0).inner_margin(egui::Margin::symmetric(14.0, 7.0)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(crate::tf!("계산 중… 남은 폴더 {left}개", "Measuring… {left} folders left"));
                        });
                    });
                });
        }

        if let Some(key) = sort_click {
            // 같은 기준을 다시 누르면 뒤집는다. 처음에는 이름은 가나다순, 날짜 · 크기는 최근 · 큰 것부터.
            self.size_sort = if self.size_sort.0 == key { (key, !self.size_sort.1) } else { (key, key != 0) };
            self.sort_sizes();
        }
        if let Some((path, exclude)) = add_rule {
            let text = path.display().to_string();
            if exclude {
                self.add_rule(UserRule { exclude: true, path: text, ..Default::default() });
            } else {
                // 조건(기간 · 추천)을 정해야 하므로 「판정 기준」의 추가 칸에 채워 준다.
                self.rule_draft = UserRule { path: text, ..Default::default() };
                self.rule_by_path = true;
                self.rule_msg = crate::i18n::t("조건을 확인하고 「규칙 추가」를 누르세요.").into();
            }
            self.view = View::Rules;
        }
        if let Some(dir) = go {
            self.open_sizes(dir);
        }
    }

    /// 아래 상태 줄 한 줄 — 왼쪽에 안내 · 진행, 오른쪽에 고른 것과 남은 공간.
    fn bottom_bar(&mut self, ui: &mut egui::Ui, _idle: bool) {
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // 남은 공간은 드라이브 카드에 이미 있다 — 여기에는 홈페이지 링크를 둔다.
                ui.add_space(8.0);
                if home_link(ui).clicked() {
                    open_folder(Path::new(HOME_URL));
                }
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);
                if sponsor_link(ui).clicked() {
                    open_folder(Path::new(SPONSOR_URL));
                }
                ui.add_space(8.0);
                ui.separator();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    // 아직 알릴 것이 없으면 쓰는 법을 한 줄로 보인다.
                    let hint = crate::i18n::t("드라이브를 선택하면 폴더 용량이 나옵니다. 「검사」는 찾기만 하고 지우지 않습니다.");
                    ui.add(egui::Label::new(if self.status.is_empty() { hint } else { self.status.as_str() }).truncate());
                });
            });
        });
        ui.add_space(3.0);
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        if self.items.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.weak(crate::i18n::t("정리 후보가 여기에 나옵니다."));
            });
            return;
        }

        // 종류별 그룹. 항목은 (종류, 크기 큰 순)으로 이미 줄 서 있다.
        let mut rows = Vec::with_capacity(self.items.len() + KIND_COUNT);
        let mut stats = [(0usize, 0u64); KIND_COUNT];
        let filter = self.clean_filter;
        for (i, it) in self.items.iter().enumerate().filter(|(_, it)| filter_shows(filter, it.recommended)) {
            let k = it.kind as usize;
            if stats[k].0 == 0 {
                rows.push(Row::Head(k));
            }
            stats[k].0 += 1;
            stats[k].1 += it.size;
            if !self.collapsed[k] {
                rows.push(Row::Item(i));
            }
        }

        // 경로 칸은 창 너비에 맞춘다 — 길어서 넘치는 경로는 가운데를 「…」로 줄여 보여 준다(전체는 풍선말에).
        let main_w = 260.0_f32;
        let table_w = 26.0 + 74.0 + 84.0 + main_w + 50.0;

        let mut action = None;
        let can = self.items.iter().filter(|it| !it.locked && filter_shows(filter, it.recommended)).count();
        let picked = self.items.iter().filter(|it| it.checked && !it.locked && filter_shows(filter, it.recommended)).count();
        let (all_on, some_on) = (can > 0 && picked == can, picked > 0);
        let sort = self.sort;
        // 머리글 — 누르면 그 기준으로 줄 세우고, 다시 누르면 순서를 뒤집는다.
        let head = |ui: &mut egui::Ui, title: &str, key: SortKey| -> bool {
            let mark = if sort.0 != key { "" } else if sort.1 { " ▼" } else { " ▲" };
            ui.add(egui::Label::new(egui::RichText::new(format!("{title}{mark}")).strong()).sense(egui::Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(crate::i18n::t("누르면 이 기준으로 정렬합니다"))
                .clicked()
        };
        let items = &mut self.items;
        let collapsed = &mut self.collapsed;

        // 경로가 길어 창보다 넓어질 수 있다 — 가로로 밀어 볼 수 있게 한다.
        egui::ScrollArea::horizontal()
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| {
        // 표는 주어진 너비 안에서만 그리므로, 내용에 필요한 너비를 먼저 잡아 준다.
        ui.set_min_width(table_w.max(ui.available_width()));
        TableBuilder::new(ui)
            .striped(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(26.0))
            .column(Column::exact(74.0))
            .column(Column::exact(84.0))
            .column(Column::remainder().at_least(main_w).clip(true))
            .header(26.0, |mut h| {
                h.col(|ui| {
                    // 모두 선택 — 다 골랐으면 체크, 일부만 골랐으면 가운데 줄.
                    let mut on = all_on;
                    let hint = if all_on { crate::i18n::t("모두 해제") } else { crate::i18n::t("모두 선택") };
                    if ui.add(egui::Checkbox::without_text(&mut on).indeterminate(some_on && !all_on)).on_hover_text(hint).clicked() {
                        action = Some(Action::CheckAll(!all_on));
                    }
                });
                h.col(|ui| {
                    if head(ui, crate::i18n::t("크기"), SortKey::Size) {
                        action = Some(Action::Sort(SortKey::Size));
                    }
                });
                h.col(|ui| {
                    if head(ui, crate::i18n::t("수정한 날"), SortKey::Date) {
                        action = Some(Action::Sort(SortKey::Date));
                    }
                });
                h.col(|ui| {
                    if head(ui, crate::i18n::t("경로 · 정리 사유"), SortKey::Path) {
                        action = Some(Action::Sort(SortKey::Path));
                    }
                });
            })
            .body(|body| {
                // 그룹 제목은 한 줄, 항목은 두 줄(경로 + 정리 사유).
                let heights = rows.iter().map(|r| if matches!(r, Row::Head(_)) { 32.0 } else { 48.0 });
                body.heterogeneous_rows(heights, |mut row| match rows[row.index()] {
                    Row::Head(k) => {
                        row.col(|ui| {
                            let mark = if collapsed[k] { "▶" } else { "▼" };
                            if ui.add(egui::Button::new(mark).frame(false)).clicked() {
                                collapsed[k] = !collapsed[k];
                            }
                        });
                        row.col(|ui| {
                            ui.strong(format_size(stats[k].1));
                        });
                        row.col(|_| {});
                        row.col(|ui| {
                            ui.strong(crate::tf!("{} — {}개", "{} — {}", crate::i18n::t(KIND_TITLES[k]), stats[k].0));
                            ui.add_space(8.0);
                            if ui.button(crate::i18n::t("모두 선택")).clicked() {
                                action = Some(Action::CheckKind(k, true));
                            }
                            if ui.button(crate::i18n::t("해제")).clicked() {
                                action = Some(Action::CheckKind(k, false));
                            }
                        });
                    }
                    Row::Item(i) => {
                        let it = &mut items[i];
                        row.col(|ui| {
                            if it.locked {
                                let mut off = false;
                                ui.add_enabled(false, egui::Checkbox::without_text(&mut off))
                                    .on_disabled_hover_text(crate::i18n::t("이 앱에서는 지울 수 없는 항목입니다"));
                            } else {
                                ui.add(egui::Checkbox::without_text(&mut it.checked));
                            }
                        });
                        row.col(|ui| {
                            // 크기 아래에 판정 — 항목이 어차피 두 줄이다.
                            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.add_space(4.0);
                                ui.label(format_size(it.size));
                                verdict_badge(ui, it);
                            });
                        });
                        row.col(|ui| {
                            ui.label(format_date(it));
                        });
                        row.col(|ui| {
                            let text = it.path.display().to_string();
                            let note = crate::i18n::note(&it.note);
                            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.add_space(4.0);
                                let resp = ui
                                    .add(egui::Label::new(mid_elide(ui, &text, ui.available_width() - 4.0)).truncate().sense(egui::Sense::click()))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(&text);
                                // 누르면 탐색기에서 연다 — 폴더는 그 안을, 파일은 든 곳에서 그 파일을 고른 채로.
                                if resp.clicked() {
                                    action = Some(if it.is_dir { Action::Open(it.path.clone()) } else { Action::Reveal(it.path.clone()) });
                                }
                                resp.context_menu(|ui| {
                                    path_menu(ui, &it.path);
                                });
                                // 둘째 줄 — 왜 후보인지, 지우면 어떻게 되는지
                                ui.add(egui::Label::new(egui::RichText::new(&note).size(12.5).weak()).truncate()).on_hover_text(&note);
                            });
                        });
                    }
                });
            });
        });

        match action {
            Some(Action::Reveal(path)) => reveal(&path),
            Some(Action::Open(path)) => open_folder(&path),
            Some(Action::CheckKind(k, on)) => {
                // 한꺼번에 선택할 때 ⚠ 위험 항목은 넣지 않는다 — 하나씩 직접 선택해야 한다. 해제는 모두.
                let filter = self.clean_filter;
                let shown = |it: &scan::Item| it.kind as usize == k && !it.locked && filter_shows(filter, it.recommended);
                // 처음 누르면 ⚠ 위험 항목은 빼고 선택한다. 위험하지 않은 것이 이미 다 선택되어 있을 때(또는 위험 항목뿐일 때) 한 번 더 누르면 위험 항목도 선택한다.
                let safe_left = self.items.iter().filter(|it| shown(it) && !it.risky && !it.checked).count();
                let with_risky = on && safe_left == 0;
                for it in self.items.iter_mut().filter(|it| shown(it) && (!on || with_risky || !it.risky)) {
                    it.checked = on;
                }
                let risky = self.items.iter().filter(|it| shown(it) && it.risky).count();
                if on && risky > 0 {
                    self.status = if with_risky {
                        crate::tf!("⚠ 위험 항목 {risky}개를 선택했습니다. 지우기 전에 정리 사유를 확인하세요.", "⚠ Selected {risky} risky items. Read the reasons before deleting.")
                    } else {
                        crate::tf!("⚠ 위험 항목 {risky}개는 빼고 선택했습니다. 「모두 선택」을 한 번 더 누르면 위험 항목도 선택합니다.", "⚠ {risky} risky items were left out. Press \"Select all\" again to include them.")
                    };
                }
            }
            Some(Action::Sort(key)) => {
                // 같은 기준을 다시 누르면 뒤집는다. 처음에는 크기 · 날짜는 큰(최근) 것부터, 경로는 가나다순.
                self.sort = if self.sort.0 == key { (key, !self.sort.1) } else { (key, key != SortKey::Path) };
                self.sort_items();
            }
            Some(Action::CheckAll(on)) => {
                let filter = self.clean_filter;
                for it in self.items.iter_mut().filter(|it| !it.locked && (!on || !it.risky) && filter_shows(filter, it.recommended)) {
                    it.checked = on;
                }
                if on && self.items.iter().any(|it| it.risky && !it.locked && !it.checked) {
                    self.status = crate::i18n::t("⚠ 위험 항목은 한꺼번에 선택하지 않습니다. 필요하면 하나씩 선택하세요.").to_string();
                }
            }
            None => {}
        }
    }

    /// 정리 후보를 종류별로 묶은 채, 고른 기준으로 줄 세운다.
    fn sort_items(&mut self) {
        let (key, desc) = self.sort;
        self.items.sort_by(|a, b| {
            let order = match key {
                SortKey::Size => a.size.cmp(&b.size),
                SortKey::Date => a.modified.cmp(&b.modified),
                SortKey::Path => scan::path_key(&a.path).cmp(&scan::path_key(&b.path)),
            };
            a.kind.cmp(&b.kind).then(if desc { order.reverse() } else { order })
        });
    }

    // ───────── Git 저장소 압축 ─────────

    /// 이 컴퓨터의 모든 로컬 드라이브에서 저장소를 찾는다.
    fn start_git_search(&mut self) {
        if self.git_ok.is_none() {
            self.git_ok = Some(gitgc::available());
        }
        let roots: Vec<PathBuf> = self.drives.iter().filter(|d| d.local).map(|d| PathBuf::from(&d.root)).collect();
        self.git_repos.clear();
        self.git_searched = true;
        self.git_job = Some(gitgc::start(roots));
    }

    fn poll_git(&mut self) {
        if let Some(job) = &self.git_job {
            let done = job.result.lock().unwrap().take();
            if let Some(repos) = done {
                let cancelled = job.cancel.load(Ordering::Relaxed);
                self.git_job = None;
                self.git_repos = repos;
                let loose: u64 = self.git_repos.iter().map(|r| r.loose).sum();
                self.status = if cancelled {
                    crate::i18n::t("저장소 찾기를 멈췄습니다.").to_string()
                } else {
                    crate::tf!("Git 저장소 {}곳 — 미압축 {}", "{} Git repositories — {} of loose objects", self.git_repos.len(), format_size(loose))
                };
            }
        }
        if let Some(job) = &self.git_run {
            let done = job.result.lock().unwrap().take();
            if let Some(out) = done {
                self.git_run = None;
                let (mut ok, mut failed, mut saved) = (0usize, 0usize, 0u64);
                let mut this_run: Vec<usize> = Vec::new();
                for (i, result) in out {
                    let Some(repo) = self.git_repos.get_mut(i) else { continue };
                    repo.checked = false;
                    match result {
                        Ok(after) => {
                            ok += 1;
                            this_run.push(i);
                            saved += repo.size.saturating_sub(after);
                            repo.after = Some(after);
                            repo.loose = 0;
                            repo.error = None;
                        }
                        Err(e) => {
                            failed += 1;
                            repo.error = Some(e);
                        }
                    }
                }
                let mut msg = crate::tf!("저장소 {ok}곳을 압축했습니다. (확보 {})", "Compacted {ok} repositories. (Freed {})", format_size(saved));
                if failed > 0 {
                    msg += &crate::tf!(" 실패 {failed}곳.", " {failed} failed.");
                }
                self.status = msg;
                self.drives = list_drives();
                // 이번에 압축한 저장소만.
                let done: Vec<PathBuf> = if ok > 0 { this_run.iter().filter_map(|i| self.git_repos.get(*i)).map(|r| r.path.clone()).collect() } else { Vec::new() };
                for path in done {
                    self.mark_cleaned(&path, &format!("git {ok} repos {}", format_size(saved)));
                }
            }
        }
    }

    fn git_tab(&mut self, ui: &mut egui::Ui) {
        let idle = self.git_job.is_none() && self.git_run.is_none();
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_enabled_ui(idle, |ui| {
                if primary_button(ui, crate::i18n::t("저장소 찾기"), true).on_hover_text(crate::i18n::t("이 컴퓨터의 모든 로컬 드라이브에서 Git 저장소를 찾습니다")).clicked() {
                    self.start_git_search();
                }
                if !self.git_repos.is_empty() {
                    ui.separator();
                    ui.checkbox(&mut self.git_aggressive, crate::i18n::t("정밀 압축")).on_hover_text(crate::i18n::t("더 많이 줄어들지만 오래 걸립니다(git gc --aggressive)"));
                }
            });
            // 찾기 단추 바로 옆에 둔다 — 오른쪽 끝에 떨어뜨려 놓지 않는다.
            ui.scope(|ui| {
                let n = self.git_repos.iter().filter(|r| r.checked).count();
                let can = idle && n > 0 && self.git_ok != Some(false);
                if primary_button(ui, crate::i18n::t("선택 항목 압축"), can).clicked() {
                    let jobs: Vec<(usize, PathBuf)> = self.git_repos.iter().enumerate().filter(|(_, r)| r.checked).map(|(i, r)| (i, r.path.clone())).collect();
                    self.git_run = Some(gitgc::run(jobs, self.git_aggressive));
                }
                if n > 0 {
                    let (size, gain): (u64, u64) = self.git_repos.iter().filter(|r| r.checked).fold((0, 0), |a, r| (a.0 + r.size, a.1 + r.estimate()));
                    ui.label(crate::tf!("{n}곳 · {} · 약 {} 확보", "{n} selected · {} · about {} to gain", format_size(size), format_size(gain))).on_hover_text(crate::i18n::t(GIT_ESTIMATE_HINT));
                }
            });
        });
        ui.add_space(4.0);
        ui.separator();

        if self.git_ok == Some(false) {
            ui.colored_label(egui::Color32::from_rgb(0xc0, 0x5c, 0x5c), crate::i18n::t("Git을 찾지 못했습니다. Git을 설치해야 압축할 수 있습니다."));
        }
        if let Some(job) = &self.git_job {
            let title = crate::tf!("저장소를 찾는 중입니다… {}", "Looking for repositories… {}", job.current.lock().unwrap());
            if busy_screen(ui, &title, &crate::tf!("{}곳 찾음", "{} found", job.found.load(Ordering::Relaxed)), true) {
                job.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }
        if let Some(job) = &self.git_run {
            let title = crate::tf!("압축하는 중입니다… {}곳 완료", "Compacting… {} done", job.done.load(Ordering::Relaxed));
            let current = job.current.lock().unwrap().clone();
            // 지금 하는 저장소까지만 하고 멈춘다.
            if busy_screen(ui, &title, &current, true) {
                job.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }
        if self.git_repos.is_empty() {
            ui.centered_and_justified(|ui| {
                if self.git_searched {
                    ui.weak(crate::i18n::t("Git 저장소가 없습니다."));
                } else {
                    ui.weak(crate::i18n::t("「저장소 찾기」로 Git 저장소를 찾아 압축합니다. 커밋과 브랜치는 그대로입니다."));
                }
            });
            return;
        }

        // 합계 줄 — 저장소 수, .git 의 총 크기, 압축하면 줄어들 것으로 보는 크기.
        let (all_size, all_gain): (u64, u64) = self.git_repos.iter().fold((0, 0), |a, r| (a.0 + r.after.unwrap_or(r.size), a.1 + r.estimate()));
        ui.horizontal(|ui| {
            // 전체 선택 — 일부만 골랐으면 중간 상태. 사용 중인 저장소는 빼고 센다.
            let free = self.git_repos.iter().filter(|r| !r.busy).count();
            let picked = self.git_repos.iter().filter(|r| r.checked).count();
            let mut all = free > 0 && picked == free;
            let some = picked > 0 && !all;
            let resp = ui.add_enabled(idle && free > 0, egui::Checkbox::without_text(&mut all).indeterminate(some)).on_hover_text(crate::i18n::t("모두 선택 / 해제"));
            if resp.changed() {
                let on = !some && all;
                for r in self.git_repos.iter_mut().filter(|r| !r.busy) {
                    r.checked = on;
                }
            }
            ui.add_space(4.0);
            ui.label(egui::RichText::new(crate::tf!("저장소 {}곳 · 합계 {}", "{} repositories · {} in total", self.git_repos.len(), format_size(all_size))).strong());
            ui.weak(crate::tf!("· 모두 압축하면 약 {} 확보", "· about {} to gain if all are compacted", format_size(all_gain))).on_hover_text(crate::i18n::t(GIT_ESTIMATE_HINT));
        });
        ui.add_space(2.0);
        ui.separator();

        let row_h = 30.0;
        let total = self.git_repos.len();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, total, |ui, range| {
            ui.add_enabled_ui(idle, |ui| {
                for i in range {
                    let r = &mut self.git_repos[i];
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), row_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add_enabled(!r.busy, egui::Checkbox::without_text(&mut r.checked)).on_disabled_hover_text(crate::i18n::t("다른 Git 작업이 사용 중입니다"));
                        let path = r.path.clone();
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_space(8.0);
                            // 오른쪽: 크기(압축했으면 전 → 후), 그 왼쪽에 묶이지 않은 개체.
                            match (r.after, &r.error) {
                                (_, Some(e)) => {
                                    ui.add(egui::Label::new(egui::RichText::new(e.clone()).color(egui::Color32::from_rgb(0xc0, 0x5c, 0x5c))).truncate());
                                }
                                (Some(after), None) => {
                                    ui.label(egui::RichText::new(format!("{} → {}", format_size(r.size), format_size(after))).strong());
                                    badge_word(ui, tint(ui.visuals().extreme_bg_color, palette(ui)[0], 0.16), crate::i18n::t("완료"), false);
                                }
                                (None, None) => {
                                    ui.add_sized([80.0, 18.0], egui::Label::new(format_size(r.size)));
                                    if r.loose > 0 || r.packs > 1 {
                                        ui.weak(crate::tf!("미압축 {} · 팩 {}개", "loose {} · {} packs", format_size(r.loose), r.packs));
                                    } else {
                                        ui.weak(crate::i18n::t("압축됨"));
                                    }
                                }
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                let resp = ui
                                    .add(egui::Label::new(mid_elide(ui, &path.display().to_string(), ui.available_width() - 4.0)).truncate().sense(egui::Sense::click()))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(format!("{}\n{}", path.display(), crate::i18n::t("누르면 폴더를 엽니다")));
                                if resp.clicked() {
                                    open_folder(&path);
                                }
                                resp.context_menu(|ui| path_menu(ui, &path));
                            });
                        });
                    });
                }
            });
        });
    }

    // ───────── 중복 파일 ─────────

    fn start_dupes(&mut self) {
        let root = PathBuf::from(self.root.trim());
        if !root.is_dir() {
            self.status = crate::tf!("폴더를 찾을 수 없습니다: {}", "Folder not found: {}", root.display());
            return;
        }
        if let Some(why) = user_rules::health() {
            self.status = crate::tf!("규칙 파일에 문제가 있어 검사하지 않습니다. 「설정」에서 고쳐 주세요 — {why}", "Not scanning: the rules file has a problem. Fix it in Settings — {why}");
            return;
        }
        self.dup_groups.clear();
        self.dup_root = root.clone();
        let (min, exclude) = (DUP_MIN[self.dup_min_idx].1, dupes::Exclude::parse(&self.dup_exclude).with_user_rules());
        self.dup_job = Some(if self.dup_similar { dupes::start_similar(root, min, exclude) } else { dupes::start(root, min, exclude) });
    }

    /// 찾기 · 지우기가 끝났으면 결과를 받는다.
    fn poll_dupes(&mut self) {
        if let Some(job) = &self.dup_job {
            let done = job.result.lock().unwrap().take();
            if let Some(groups) = done {
                let cancelled = job.cancel.load(Ordering::Relaxed);
                self.dup_job = None;
                self.dup_groups = groups;
                let wasted: u64 = self.dup_groups.iter().map(|g| g.wasted()).sum();
                self.status = if cancelled {
                    crate::i18n::t("중복 찾기를 멈췄습니다.").to_string()
                } else if self.dup_groups.is_empty() {
                    crate::tf!("{} — 중복 파일이 없습니다.", "{} — no duplicates.", self.dup_root.display())
                } else {
                    crate::tf!("{} — 중복 {}그룹, 줄일 수 있는 공간 {}", "{} — {} duplicate sets, {} reclaimable", self.dup_root.display(), self.dup_groups.len(), format_size(wasted))
                };
            }
        }
        if let Some(job) = &self.dup_del {
            let done = job.result.lock().unwrap().take();
            if let Some(out) = done {
                let freed = job.freed.load(Ordering::Relaxed);
                self.dup_del = None;
                let (mut removed, mut failed) = (0usize, 0usize);
                let mut gone: Vec<(usize, usize)> = Vec::new();
                for (g, f, error) in out {
                    let Some(file) = self.dup_groups.get_mut(g).and_then(|grp| grp.files.get_mut(f)) else { continue };
                    match error {
                        None => {
                            removed += 1;
                            gone.push((g, f));
                        }
                        Some(e) => {
                            failed += 1;
                            file.error = Some(e);
                        }
                    }
                }
                // 뒤에서부터 빼야 자리가 어긋나지 않는다.
                gone.sort();
                for (g, f) in gone.into_iter().rev() {
                    let grp = &mut self.dup_groups[g];
                    grp.files.remove(f);
                    if f < grp.keep {
                        grp.keep -= 1;
                    }
                }
                for g in &mut self.dup_groups {
                    g.checked = false;
                }
                self.dup_groups.retain(|g| g.files.len() > 1);
                let mut msg = if self.dup_linking {
                    crate::tf!("중복 파일 {removed}개를 하드 링크로 합쳤습니다. (확보 {})", "Merged {removed} duplicates into hard links. (Freed {})", format_size(freed))
                } else if self.to_trash {
                    crate::tf!("중복 파일 {removed}개를 휴지통으로 보냈습니다.", "Moved {removed} duplicates to the Recycle Bin.")
                } else {
                    crate::tf!("중복 파일 {removed}개를 지웠습니다. (확보 {})", "Deleted {removed} duplicates. (Freed {})", format_size(freed))
                };
                if failed > 0 {
                    msg += &crate::tf!(" 지우지 못한 항목 {failed}개.", " {failed} items not deleted.");
                }
                self.status = msg;
                self.drives = list_drives();
                if removed > 0 {
                    let root = self.dup_root.clone();
                    self.mark_cleaned(&root, &format!("dupes {removed} files {}", format_size(freed)));
                }
            }
        }
    }

    /// 정리할 그룹에서 지워질 파일 수와 크기 — 그룹마다 원본 하나만 남는다.
    fn dup_selected(&self) -> (usize, u64) {
        let mut n = 0;
        let mut size = 0;
        for g in self.dup_groups.iter().filter(|g| g.checked) {
            n += g.files.len() - 1;
            size += g.wasted();
        }
        (n, size)
    }

    /// 예외 규칙을 저장하고, 지금 보이는 그룹에도 바로 적용한다.
    fn set_dup_exclude(&mut self, text: String) {
        self.dup_exclude = text;
        if let Some(path) = dup_exclude_path() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = user_rules::write_atomic(&path, &self.dup_exclude) {
                self.status = crate::tf!("예외 규칙을 저장하지 못했습니다: {e}", "Could not save the exceptions: {e}");
                return;
            }
        }
        let ex = dupes::Exclude::parse(&self.dup_exclude);
        let before = self.dup_groups.len();
        for g in &mut self.dup_groups {
            let n = g.files.len();
            g.files.retain(|f| !ex.skips_file(&f.path));
            if g.files.len() != n {
                g.keep = dupes::guess_original(&g.files);
            }
        }
        self.dup_groups.retain(|g| g.files.len() > 1);
        let hidden = before - self.dup_groups.len();
        self.status = crate::tf!("예외 규칙을 저장했습니다. 그룹 {hidden}개가 빠졌습니다.", "Exceptions saved. {hidden} sets removed from the list.");
    }

    /// 규칙 파일 편집 창 — 저장하면 글을 읽어 보고, 문제가 없을 때만 반영한다.
    fn rules_edit_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.rules_edit.take() else { return };
        let mut keep_open = true;
        let mut save = false;
        egui::Window::new(egui::RichText::new(crate::i18n::t("규칙 파일 편집")).size(15.0).strong())
            .id(egui::Id::new("win-1"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(egui::Frame::window(&ctx.style()).inner_margin(egui::Margin { left: 18.0, right: 18.0, top: 6.0, bottom: 12.0 }))
            .show(ctx, |ui| {
                ui.set_width((ui.ctx().screen_rect().width() - 80.0).clamp(360.0, 820.0));
                ui.add_space(4.0);
                ui.weak(crate::i18n::t("[[rule]] 블록 하나가 규칙 하나입니다. 항목 설명은 파일 맨 위에 있습니다."));
                ui.add_space(6.0);
                let height = (ui.ctx().screen_rect().height() - 240.0).clamp(160.0, 520.0);
                egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut draft).font(egui::TextStyle::Monospace).code_editor().desired_width(f32::INFINITY).desired_rows(20));
                });
                if !self.rules_edit_err.is_empty() {
                    ui.add_space(6.0);
                    let ink = if ui.visuals().dark_mode { egui::Color32::from_rgb(0xff, 0x8a, 0x80) } else { egui::Color32::from_rgb(0xb3, 0x1b, 0x1b) };
                    ui.add(egui::Label::new(egui::RichText::new(format!("⚠ {}", self.rules_edit_err)).strong().color(ink)).wrap());
                }
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), CTRL_H + 4.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui.button(crate::i18n::t("취소")).clicked() {
                        keep_open = false;
                    }
                    if primary_button(ui, crate::i18n::t("저장"), true).clicked() {
                        save = true;
                    }
                });
                ui.add_space(2.0);
            });
        if save {
            let (rules, problem) = user_rules::parse(&draft);
            match problem {
                // 문제가 있으면 저장하지 않고 창을 그대로 둔다 — 적은 글을 잃지 않게.
                Some(p) => self.rules_edit_err = p,
                None => {
                    self.user_rules = rules;
                    self.rule_err = false;
                    self.rules_edit_err.clear();
                    self.rules_changed(crate::i18n::t("규칙 파일을 저장했습니다."));
                    keep_open = false;
                }
            }
        }
        if keep_open {
            self.rules_edit = Some(draft);
        }
    }

    fn dup_exclude_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.dup_exclude_edit.take() else { return };
        let mut keep_open = true;
        let mut save = false;
        egui::Window::new(egui::RichText::new(crate::i18n::t("중복 예외 규칙")).size(15.0).strong())
            .id(egui::Id::new("win-2"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                // 창 너비 — 화면이 좁으면 그만큼만.
                let width = (ui.ctx().screen_rect().width() - 80.0).clamp(360.0, 760.0);
                ui.set_width(width);
                ui.add_space(4.0);
                ui.weak(crate::i18n::t("여기 맞는 파일은 중복으로 보지 않습니다. 한 줄에 하나씩 적습니다."));
                ui.add_space(6.0);
                let height = (ui.ctx().screen_rect().height() - 220.0).clamp(160.0, 440.0);
                egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut draft).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).desired_rows(18));
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    // 왼쪽에 「기본값으로」, 오른쪽에 「저장」 · 「취소」.
                    if ui.button(crate::i18n::t("기본값으로")).on_hover_text(crate::i18n::t("처음 주어진 규칙으로 되돌립니다(저장을 눌러야 반영)")).clicked() {
                        draft = dupes::DEFAULT_EXCLUDE.to_string();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(crate::i18n::t("취소")).clicked() {
                            keep_open = false;
                        }
                        if primary_button(ui, crate::i18n::t("저장"), true).clicked() {
                            save = true;
                            keep_open = false;
                        }
                    });
                });
                ui.add_space(2.0);
            });
        if save {
            self.set_dup_exclude(draft);
        } else if keep_open {
            self.dup_exclude_edit = Some(draft);
        }
    }

    fn start_dup_delete(&mut self) {
        let mut jobs = Vec::new();
        for (gi, g) in self.dup_groups.iter().enumerate().filter(|(_, g)| g.checked) {
            let Some(original) = g.files.get(g.keep) else { continue };
            for (fi, f) in g.files.iter().enumerate().filter(|(fi, _)| *fi != g.keep) {
                jobs.push(dupes::DelJob { group: gi, file: fi, path: f.path.clone(), keepers: vec![original.path.clone()], same_content: g.similar.is_none(), link: g.similar.is_none() && self.dup_link });
            }
        }
        if !jobs.is_empty() {
            self.dup_linking = jobs.iter().all(|j| j.link);
            self.dup_del = Some(dupes::delete(jobs, self.to_trash));
        }
    }

    fn dupes_tab(&mut self, ui: &mut egui::Ui) {
        let finding = self.dup_job.is_some();
        let deleting = self.dup_del.is_some();
        let idle = !finding && !deleting && !self.dup_confirm && self.dup_exclude_edit.is_none();
        let mut add_rule: Option<String> = None;
        let local = self.target_local();

        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_enabled_ui(idle, |ui| {
                // 찾는 방식 — 바꾸면 앞서 찾은 결과는 비운다.
                let before = self.dup_similar;
                let names = [crate::i18n::t("같은 내용"), crate::i18n::t("비슷한 이름")];
                if let Some(i) = segmented(ui, "seg-dup", self.dup_similar as usize, &names) {
                    self.dup_similar = i == 1;
                }
                if before != self.dup_similar {
                    self.dup_groups.clear();
                    self.dup_root = PathBuf::new();
                }
                ui.separator();
                egui::ComboBox::from_id_salt("dupmin")
                    .selected_text(crate::i18n::t(DUP_MIN[self.dup_min_idx].0))
                    .show_ui(ui, |ui| {
                        for (i, (label, _)) in DUP_MIN.iter().enumerate() {
                            ui.selectable_value(&mut self.dup_min_idx, i, crate::i18n::t(label));
                        }
                    })
                    .response
                    .on_hover_text(crate::i18n::t("이 크기 이상인 파일만 비교합니다. 작게 잡을수록 오래 걸립니다"));
                if local {
                    if primary_button(ui, crate::i18n::t("중복 찾기"), true).on_hover_text(crate::tf!("{}에서 내용이 같은 파일을 찾습니다", "Finds files with identical content in {}", self.root)).clicked() {
                        self.start_dupes();
                    }
                } else {
                    primary_button(ui, crate::i18n::t("중복 찾기"), false).on_disabled_hover_text(crate::i18n::t(NOT_LOCAL));
                }
                if ui.button(crate::i18n::t("예외 규칙")).on_hover_text(crate::i18n::t("중복으로 보지 않을 파일 · 폴더를 정합니다")).clicked() {
                    self.dup_exclude_edit = Some(self.dup_exclude.clone());
                }
                if !self.dup_groups.is_empty() {
                    ui.separator();
                    if ui.button(crate::i18n::t("모두 선택")).on_hover_text(crate::i18n::t("모든 그룹을 정리 대상으로 선택합니다. 정리 방식은 「선택 항목 정리」에서 정합니다")).clicked() {
                        for g in &mut self.dup_groups {
                            g.checked = true;
                        }
                    }
                    if ui.button(crate::i18n::t("모두 해제")).clicked() {
                        for g in &mut self.dup_groups {
                            g.checked = false;
                        }
                    }
                }
            });
            let left_end = ui.cursor().left();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (n, size) = self.dup_selected();
                if primary_button(ui, crate::i18n::t("선택 항목 정리"), idle && n > 0).clicked() {
                    self.dup_confirm = true;
                    self.confirm_ack = false;
                    self.armed_until = None;
                    // 이름만 비슷한 파일은 내용이 다르다 — 되돌릴 수 있게 휴지통을 먼저 권한다.
                    if self.dup_similar {
                        self.to_trash = true;
                    }
                }
                if n > 0 {
                    ui.label(crate::tf!("선택 {n}개 · {}", "{n} selected · {}", format_size(size)));
                    ui.separator();
                }
                if !self.dup_groups.is_empty() {
                    let wasted: u64 = self.dup_groups.iter().map(|g| g.wasted()).sum();
                    ui.weak(crate::tf!("전체 {}그룹 · {}", "{} sets in all · {}", self.dup_groups.len(), format_size(wasted)));
                }
                row_need(ui, left_end);
            });
        });
        ui.add_space(4.0);
        ui.separator();

        if let Some(job) = &self.dup_job {
            let files = job.files.load(Ordering::Relaxed);
            let (done, total) = (job.done.load(Ordering::Relaxed), job.total.load(Ordering::Relaxed));
            let stop = if job.stage.load(Ordering::Relaxed) == 0 {
                busy_screen(ui, crate::i18n::t("파일을 모으는 중입니다…"), &crate::tf!("파일 {}개를 확인했습니다", "{} files examined", group_digits(files)), true)
            } else {
                busy_screen(ui, crate::i18n::t("내용을 비교하는 중입니다…"), &format!("{} / {}", format_size(done), format_size(total)), true)
            };
            if stop {
                job.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }
        if let Some(job) = &self.dup_del {
            let title = crate::tf!("지우는 중입니다… {}개", "Deleting… {}", job.done.load(Ordering::Relaxed));
            if busy_screen(ui, &title, &format_size(job.freed.load(Ordering::Relaxed)), true) {
                job.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }

        if self.dup_groups.is_empty() {
            ui.centered_and_justified(|ui| {
                if self.dup_root.as_os_str().is_empty() {
                    ui.weak(crate::i18n::t("「중복 찾기」는 내용이 같은 파일을 찾기만 하고 지우지 않습니다."));
                } else {
                    ui.weak(if self.dup_similar { crate::i18n::t("이름이 비슷한 파일이 없습니다.") } else { crate::i18n::t("중복 파일이 없습니다.") });
                }
            });
            return;
        }

        // 그룹 머리 줄과 파일 줄을 한 줄 높이로 편다 — 보이는 줄만 그린다.
        let mut rows: Vec<(usize, Option<usize>)> = Vec::new();
        for (gi, g) in self.dup_groups.iter().enumerate() {
            rows.push((gi, None));
            rows.extend((0..g.files.len()).map(|fi| (gi, Some(fi))));
        }
        let row_h = 26.0;
        let enabled = idle;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, rows.len(), |ui, range| {
            ui.add_enabled_ui(enabled, |ui| {
                for &(gi, fi) in &rows[range] {
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), row_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let g = &mut self.dup_groups[gi];
                        match fi {
                            None => {
                                ui.checkbox(&mut g.checked, "").on_hover_text(crate::i18n::t("이 그룹을 정리합니다 — 원본만 남기고 나머지를 지웁니다"));
                                match &g.similar {
                                    Some(name) => ui.label(egui::RichText::new(crate::tf!("{name} · {}개", "{name} · {}", g.files.len())).strong()),
                                    None => ui.label(egui::RichText::new(crate::tf!("{} × {}개", "{} × {}", format_size(g.size), g.files.len())).strong()),
                                };
                                ui.weak(crate::tf!("· 줄일 수 있는 공간 {}", "· {} reclaimable", format_size(g.wasted())));
                            }
                            Some(fi) => {
                                let original = g.keep == fi;
                                let doomed = g.checked && !original;
                                ui.add_space(26.0);
                                // 원본 고르기 — 그룹에서 하나만.
                                if ui.radio(original, "").on_hover_text(crate::i18n::t("이 파일을 원본으로 남깁니다")).clicked() {
                                    g.keep = fi;
                                }
                                let f = &g.files[fi];
                                let path = f.path.clone();
                                let (date, error) = (f.modified.map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d").to_string()).unwrap_or_default(), f.error.clone());
                                // 이름이 비슷한 그룹은 크기가 저마다 다르다 — 날짜 옆에 보인다.
                                let date = if g.similar.is_some() { format!("{}   {date}", format_size(f.size)) } else { date };
                                if original {
                                    let word = if g.similar.is_some() { crate::i18n::t("남김") } else { crate::i18n::t("원본") };
                                    badge_word(ui, tint(ui.visuals().extreme_bg_color, palette(ui)[0], 0.16), word, false);
                                } else if doomed {
                                    badge_word(ui, tint(ui.visuals().extreme_bg_color, DANGER_COLOR, 0.16), crate::i18n::t("삭제"), false);
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.add_space(8.0);
                                    ui.weak(date);
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        let shown = match &error {
                                            Some(e) => format!("{} — {e}", path.display()),
                                            None => path.display().to_string(),
                                        };
                                        let full = shown.to_string();
                                        let mut text = egui::RichText::new(mid_elide(ui, &full, ui.available_width() - 4.0));
                                        if error.is_some() {
                                            text = text.color(egui::Color32::from_rgb(0xc0, 0x5c, 0x5c));
                                        } else if doomed {
                                            text = text.weak();
                                        } else if original {
                                            text = text.strong();
                                        }
                                        let resp = ui
                                            .add(egui::Label::new(text).truncate().sense(egui::Sense::click()))
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(format!("{full}\n{}", crate::i18n::t("누르면 폴더에서 보여 줍니다 · 오른쪽 단추로 예외 추가")));
                                        if resp.clicked() {
                                            reveal(&path);
                                        }
                                        resp.context_menu(|ui| {
                                            path_menu(ui, &path);
                                            ui.separator();
                                            if let Some(ext) = path.extension().map(|e| e.to_string_lossy().to_lowercase()) {
                                                if ui.button(crate::tf!("*.{ext} 파일을 예외로", "Exclude *.{ext} files")).clicked() {
                                                    add_rule = Some(format!("*.{ext}"));
                                                    ui.close_menu();
                                                }
                                            }
                                            if let Some(dir) = path.parent() {
                                                if ui.button(crate::i18n::t("이 폴더를 예외로")).clicked() {
                                                    add_rule = Some(format!("{}{}", dir.display(), std::path::MAIN_SEPARATOR));
                                                    ui.close_menu();
                                                }
                                            }
                                        });
                                    });
                                });
                            }
                        }
                    });
                }
            });
        });
        if let Some(rule) = add_rule {
            let mut text = self.dup_exclude.clone();
            if !text.ends_with('\n') && !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&rule);
            text.push('\n');
            self.set_dup_exclude(text);
        }
    }

    /// 확인 창의 실행 단추. 눌러서 실행해야 하면 true.
    /// 영구 삭제는 두 번 눌러야 한다 — 처음 누르면 10초를 세고, 그 안에 한 번 더 눌렀을 때만 실행한다. 시간이 지나면 처음으로 돌아간다.
    fn final_button(&mut self, ui: &mut egui::Ui, text: &str, enabled: bool, permanent: bool) -> bool {
        if !permanent || !enabled {
            self.armed_until = None;
            if !permanent {
                return primary_button(ui, text, enabled).clicked();
            }
        }
        let now = ui.input(|i| i.time);
        if self.armed_until.is_some_and(|t| now >= t) {
            self.armed_until = None;
        }
        let left = self.armed_until.map(|t| (t - now).ceil().max(1.0) as u32);
        let dark = ui.visuals().dark_mode;
        // 붉은 계열 — 세는 동안은 더 짙게.
        let red = if dark { egui::Color32::from_rgb(0xe0, 0x7a, 0x7a) } else { egui::Color32::from_rgb(0xe5, 0x8a, 0x8a) };
        let fill = tint(ui.visuals().extreme_bg_color, red, if left.is_some() { 0.95 } else { 0.50 });
        let ink = if dark { egui::Color32::from_rgb(0xff, 0xec, 0xec) } else { egui::Color32::from_rgb(0x6e, 0x12, 0x12) };
        let label = match left {
            Some(n) => crate::tf!("한 번 더 누르면 삭제 ({n})", "Press again to delete ({n})"),
            None => text.to_string(),
        };
        let button = if enabled {
            egui::Button::new(egui::RichText::new(label).strong().color(ink)).fill(fill).stroke(egui::Stroke::new(1.0_f32, tint(ui.visuals().extreme_bg_color, red, 1.0)))
        } else {
            egui::Button::new(egui::RichText::new(label).strong())
        };
        let resp = ui.add_enabled(enabled, button.min_size(egui::vec2(0.0, CTRL_H)));
        if left.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        if resp.clicked() {
            if left.is_some() {
                self.armed_until = None;
                return true;
            }
            self.armed_until = Some(now + 10.0);
        }
        false
    }

    fn dup_confirm_window(&mut self, ctx: &egui::Context) {
        let (n, size) = self.dup_selected();
        egui::Window::new(egui::RichText::new(crate::i18n::t("중복 파일 정리")).size(15.0).strong())
            .id(egui::Id::new("win-3"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(egui::Frame::window(&ctx.style()).inner_margin(egui::Margin { left: 22.0, right: 22.0, top: 6.0, bottom: 14.0 }))
            .show(ctx, |ui| {
                // 넉넉한 크기 — 글과 선택지가 붙어 보이지 않게.
                ui.set_width((ui.ctx().screen_rect().width() - 80.0).clamp(320.0, 460.0));
                ui.spacing_mut().item_spacing.y = 9.0;
                ui.add_space(6.0);
                ui.label(crate::tf!("선택한 중복 파일 {n}개({})를 어떻게 정리할까요?", "How should the {n} selected duplicates ({}) be handled?", format_size(size)));
                ui.add_space(4.0);
                if self.dup_similar {
                    let ink = if ui.visuals().dark_mode { egui::Color32::from_rgb(0xff, 0x8a, 0x80) } else { egui::Color32::from_rgb(0xb3, 0x1b, 0x1b) };
                    ui.label(egui::RichText::new(crate::i18n::t("⚠ 이름만 비슷하고 내용은 서로 다른 파일입니다. 그룹마다 「남김」 파일만 남습니다.")).strong().color(ink));
                } else {
                    ui.weak(crate::i18n::t("정리 직전에 원본과 내용을 다시 비교합니다. 달라졌으면 건드리지 않습니다."));
                }
                ui.add_space(8.0);
                // 방식 — 0 하드 링크로 합치기(내용이 같을 때만), 1 휴지통, 2 영구 삭제
                let linkable = !self.dup_similar;
                let mut mode = if linkable && self.dup_link { 0 } else if self.to_trash { 1 } else { 2 };
                if linkable {
                    ui.radio_value(&mut mode, 0, crate::i18n::t("하드 링크로 합치기(권장) — 경로는 모두 남고 공간만 줄어듭니다"));
                    if mode == 0 {
                        ui.weak(crate::i18n::t("합친 파일은 한쪽을 고치면 다른 쪽도 같이 바뀝니다. 같은 드라이브 안에서만 됩니다."));
                    }
                }
                ui.radio_value(&mut mode, 1, crate::i18n::t("휴지통으로 보내기 — 비워야 공간이 생깁니다"));
                ui.radio_value(&mut mode, 2, crate::i18n::t("영구 삭제 — 되돌릴 수 없습니다"));
                if linkable {
                    self.dup_link = mode == 0;
                }
                if mode != 0 {
                    self.to_trash = mode == 1;
                }
                // 지우면 그 경로가 사라진다 — 다른 프로젝트가 그 자리의 파일을 쓰고 있을 수 있다.
                let need_ack = mode != 0;
                if need_ack {
                    ui.add_space(4.0);
                    ui.checkbox(&mut self.confirm_ack, crate::i18n::t("지우는 경로의 파일이 없어져도 되는지 확인했습니다."));
                }
                let dup_ok = !need_ack || self.confirm_ack;
                let action = match mode {
                    0 => crate::i18n::t("하드 링크로 합치기"),
                    1 => crate::i18n::t("휴지통으로 보내기"),
                    _ => crate::i18n::t("영구 삭제"),
                };
                ui.add_space(12.0);
                // 단추는 오른쪽에 — 「취소」가 맨 끝. 높이를 정해 둔다(안 그러면 남은 높이를 다 차지해 창이 길어진다).
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), CTRL_H + 4.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui.button(crate::i18n::t("취소")).clicked() {
                        self.dup_confirm = false;
                    }
                    if self.final_button(ui, action, dup_ok, mode == 2) {
                        self.dup_confirm = false;
                        self.start_dup_delete();
                    }
                });
                ui.add_space(2.0);
            });
    }

    /// 「휴지통 비우기」 확인 창. 되돌릴 수 없으므로 영구 삭제와 같이 두 번 눌러야 한다.
    fn trash_window(&mut self, ctx: &egui::Context) {
        // 끝난 일 받기
        if let Some(job) = &self.trash_job {
            let done = job.lock().unwrap_or_else(|e| e.into_inner()).take();
            match done {
                Some(Ok(freed)) => {
                    self.trash_job = None;
                    self.status = crate::tf!("휴지통을 비웠습니다. (확보 {})", "Recycle Bin emptied. ({} freed)", format_size(freed));
                    self.drives = list_drives();
                }
                Some(Err(e)) => {
                    self.trash_job = None;
                    self.status = e;
                }
                None => ctx.request_repaint_after(Duration::from_millis(200)),
            }
        }
        let Some(usage) = self.trash_confirm else { return };
        let mut close = false;
        egui::Window::new(egui::RichText::new(crate::i18n::t("휴지통 비우기")).size(15.0).strong())
            .id(egui::Id::new("win-4"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(egui::Frame::window(&ctx.style()).inner_margin(egui::Margin { left: 22.0, right: 22.0, top: 6.0, bottom: 14.0 }))
            .show(ctx, |ui| {
                ui.set_width((ui.ctx().screen_rect().width() - 80.0).clamp(320.0, 460.0));
                ui.spacing_mut().item_spacing.y = 9.0;
                ui.add_space(6.0);
                let empty = usage.is_some_and(|u| u.1 == 0);
                match usage {
                    Some((_, 0)) => ui.label(crate::i18n::t("휴지통이 비어 있습니다.")),
                    Some((size, n)) => ui.label(crate::tf!("휴지통에 {n}개 항목({})이 있습니다. 모든 드라이브의 휴지통을 비웁니다.", "The Recycle Bin holds {n} items ({}). Bins on all drives will be emptied.", format_size(size))),
                    None => ui.label(crate::i18n::t("모든 드라이브의 휴지통을 비웁니다.")),
                };
                if !empty {
                    let ink = if ui.visuals().dark_mode { egui::Color32::from_rgb(0xff, 0x8a, 0x80) } else { egui::Color32::from_rgb(0xb3, 0x1b, 0x1b) };
                    ui.label(egui::RichText::new(crate::i18n::t("비우면 되돌릴 수 없습니다. 필요한 것이 없는지 휴지통을 먼저 열어 확인하세요.")).color(ink));
                }
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), CTRL_H + 4.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(crate::i18n::t("취소")).min_size(egui::vec2(0.0, CTRL_H))).clicked() {
                        close = true;
                    }
                    if self.final_button(ui, crate::i18n::t("휴지통 비우기"), !empty, true) {
                        close = true;
                        let job = Arc::new(std::sync::Mutex::new(None));
                        let out = job.clone();
                        std::thread::spawn(move || {
                            let res = clean::empty_all_trash();
                            *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
                        });
                        self.trash_job = Some(job);
                        self.status = crate::i18n::t("휴지통을 비우는 중입니다…").to_string();
                    }
                    if cfg!(windows) && ui.add(egui::Button::new(crate::i18n::t("휴지통 열기")).min_size(egui::vec2(0.0, CTRL_H))).clicked() {
                        let _ = std::process::Command::new("explorer").arg("shell:RecycleBinFolder").spawn();
                    }
                });
            });
        if close {
            self.trash_confirm = None;
            self.armed_until = None;
        }
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let (n, size) = self.selected();
        egui::Window::new(egui::RichText::new(crate::i18n::t("정리")).size(15.0).strong())
            .id(egui::Id::new("win-5"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(egui::Frame::window(&ctx.style()).inner_margin(egui::Margin { left: 22.0, right: 22.0, top: 6.0, bottom: 14.0 }))
            .show(ctx, |ui| {
                // 넉넉한 크기 — 글과 선택지가 붙어 보이지 않게.
                ui.set_width((ui.ctx().screen_rect().width() - 80.0).clamp(320.0, 460.0));
                ui.spacing_mut().item_spacing.y = 9.0;
                ui.add_space(6.0);
                ui.label(crate::tf!("선택한 {n}개 항목({})을 어떻게 지울까요?", "How should the {n} selected items ({}) be deleted?", format_size(size)));
                let risky = self.items.iter().filter(|it| it.checked && it.risky).count();
                if risky > 0 {
                    ui.add_space(6.0);
                    let ink = if ui.visuals().dark_mode { egui::Color32::from_rgb(0xff, 0x8a, 0x80) } else { egui::Color32::from_rgb(0xb3, 0x1b, 0x1b) };
                    ui.label(egui::RichText::new(crate::tf!("⚠ 위험 항목 {risky}개가 포함되어 있습니다.", "⚠ {risky} risky items included.")).strong().color(ink));
                }
                ui.add_space(8.0);
                // 지우는 방법은 지울 때 묻는다.
                ui.radio_value(&mut self.to_trash, false, crate::i18n::t("영구 삭제 — 되돌릴 수 없습니다"));
                ui.radio_value(&mut self.to_trash, true, crate::i18n::t("휴지통으로 보내기 — 비워야 공간이 생깁니다"));
                if self.to_trash {
                    ui.add_space(2.0);
                    ui.weak(crate::i18n::t("휴지통 항목은 이 방식에서 비우지 않습니다. 휴지통이 없는 드라이브의 항목도 지우지 않습니다."));
                }
                // 위험 항목을 영구 삭제하려면 한 번 더 확인한다.
                let need_ack = risky > 0 && !self.to_trash;
                if need_ack {
                    ui.add_space(4.0);
                    ui.checkbox(&mut self.confirm_ack, crate::tf!("위험 항목 {risky}개를 영구 삭제합니다. 되돌릴 수 없음을 확인했습니다.", "I understand: {risky} risky items will be deleted permanently."));
                }
                // 「확인」 항목이 많으면 무엇이 들었는지 보여 주고 한 번 더 확인한다 — 한꺼번에 선택한 수천 개가 그대로 지워지는 일을 막는다.
                let mut kinds: Vec<(String, usize, u64)> = Vec::new();
                let mut many = 0usize;
                for it in self.items.iter().filter(|it| it.checked && !it.locked && !it.recommended) {
                    many += 1;
                    let note = crate::i18n::note(&it.note).to_string();
                    match kinds.iter_mut().find(|k| k.0 == note) {
                        Some(k) => {
                            k.1 += 1;
                            k.2 += it.size;
                        }
                        None => kinds.push((note, 1, it.size)),
                    }
                }
                let need_many = many >= MANY_CHECK;
                if need_many {
                    kinds.sort_by(|a, b| b.1.cmp(&a.1));
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(crate::tf!("「확인」 항목이 {many}개 들어 있습니다. 다시 받거나 다시 만들어야 하는 것들입니다.", "{many} \"Check\" items are included. They must be downloaded or built again.")).strong());
                    for (note, count, size) in kinds.iter().take(5) {
                        ui.add(egui::Label::new(egui::RichText::new(crate::tf!("· {count}개 · {} — {note}", "· {count} · {} — {note}", format_size(*size))).weak()).truncate());
                    }
                    if kinds.len() > 5 {
                        ui.weak(crate::tf!("· 그 밖에 {}종류", "· and {} more kinds", kinds.len() - 5));
                    }
                    ui.checkbox(&mut self.confirm_ack_many, crate::tf!("「확인」 항목 {many}개의 정리 사유를 확인했습니다.", "I have checked the reasons for these {many} items."));
                }
                let clean_ok = (!need_ack || self.confirm_ack) && (!need_many || self.confirm_ack_many);
                ui.add_space(12.0);
                // 단추는 오른쪽에 — 「취소」가 맨 끝. 높이를 정해 둔다(안 그러면 남은 높이를 다 차지해 창이 길어진다).
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), CTRL_H + 4.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui.button(crate::i18n::t("취소")).clicked() {
                        self.confirm = false;
                    }
                    let permanent = !self.to_trash;
                    if self.final_button(ui, if permanent { crate::i18n::t("영구 삭제") } else { crate::i18n::t("휴지통으로 보내기") }, clean_ok, permanent) {
                        self.confirm = false;
                        self.start_clean();
                    }
                });
                ui.add_space(2.0);
            });
    }
}

/// 「확인」 항목을 이만큼 넘게 선택하면 정리할 때 한 번 더 확인한다.
const MANY_CHECK: usize = 10;
/// 단추 · 콤보가 놓이는 줄의 높이 — 높이가 다른 것들이 모두 이 줄의 가운데에 맞는다.
const ROW_H: f32 = 30.0;
/// 단추 · 콤보 · 아이콘 단추의 높이.
const CTRL_H: f32 = 26.0;
/// 「최근에 바뀐 폴더」로 보는 기간 — (이름, 시간). 이 안에 바뀐 폴더는 추천하지 않는다.
const FRESH_CHOICES: [(&str, u32); 6] = [("1시간", 1), ("6시간", 6), ("24시간", 24), ("3일", 72), ("7일", 168), ("30일", 720)];
/// 규칙 추가 양식에서 입력란의 오른쪽 끝을 맞추는 너비(안쪽 여백 12 포함).
const FORM_W: f32 = 420.0;

/// 캡션바 높이.
const CAPTION_H: f32 = 38.0;

/// 창 모서리의 둥글기 — 창틀을 직접 그리는 곳(Windows)에서, 최대화하지 않았을 때만.
fn window_radius(ctx: &egui::Context) -> f32 {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if cfg!(windows) && !maximized {
        9.0
    } else {
        0.0
    }
}

impl eframe::App for App {
    /// 창 바깥(둥근 모서리 밖)은 비워 둔다.
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        if cfg!(windows) {
            [0.0; 4]
        } else {
            egui::Rgba::from(visuals.panel_fill).to_array()
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // 창의 마지막 위치 · 크기를 남긴다.
        self.save_settings();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_update(ctx);
        self.poll_drives(ctx);
        self.update_card(ctx);
        self.track_window(ctx);
        // 도구 줄이 겹치지 않는 너비를 창의 최소 크기로 건다(화면보다 크게는 잡지 않는다).
        let need: f32 = ctx.data(|d| d.get_temp::<f32>(egui::Id::new("need-w"))).unwrap_or(0.0).max(MIN_W);
        if need > self.min_w + 0.5 {
            self.min_w = need;
            let cap = ctx.input(|i| i.viewport().monitor_size).map_or(f32::INFINITY, |m| m.x - 40.0);
            let w = need.min(cap);
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(w, MIN_H)));
            let size = ctx.screen_rect().size();
            if size.x < w || size.y < MIN_H {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(size.x.max(w), size.y.max(MIN_H))));
            }
        }
        // 지우거나 합치거나 압축하는 중에는 창을 닫지 않는다 — 도중에 꺼지면 무엇이 지워졌는지 알릴 수 없다.
        if ctx.input(|i| i.viewport().close_requested()) && (self.working() || self.update_job.is_some()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.status = crate::i18n::t("작업 중에는 닫을 수 없습니다. 끝난 뒤에 닫아 주세요.").to_string();
        }
        self.trash_window(ctx);
        if !self.styled {
            self.styled = true;
            apply_style(ctx);
            apply_theme(ctx, self.theme);
        }
        // 창 바탕을 직접 그린다 — 창은 투명하고, 그 위에 모서리가 둥근 바탕을 깐다(패널은 바탕색을 칠하지 않는다).
        let radius = window_radius(ctx);
        let bg = ctx.layer_painter(egui::LayerId::background());
        let screen = ctx.screen_rect();
        bg.rect_filled(screen, radius, ctx.style().visuals.panel_fill);
        let caption = egui::Rect::from_min_max(screen.min, egui::pos2(screen.right(), screen.top() + CAPTION_H));
        // 포커스가 없으면 캡션바가 바탕색으로 가라앉는다.
        let focused = ctx.input(|i| i.focused);
        let caption_fill = if focused { ctx.style().visuals.extreme_bg_color } else { ctx.style().visuals.panel_fill };
        bg.rect_filled(caption, egui::Rounding { nw: radius, ne: radius, sw: 0.0, se: 0.0 }, caption_fill);
        if !focused {
            bg.line_segment([caption.left_bottom(), caption.right_bottom()], ctx.style().visuals.widgets.noninteractive.bg_stroke);
        }
        let clear = egui::Color32::TRANSPARENT;
        let bar = egui::Frame::side_top_panel(&ctx.style()).fill(clear);
        self.poll(ctx);
        let idle = matches!(self.busy, Busy::Idle);

        self.caption_bar(ctx);

        egui::TopBottomPanel::bottom("bottom").frame(bar).show(ctx, |ui| self.bottom_bar(ui, idle));
        egui::SidePanel::left("drives").resizable(false).exact_width(240.0).frame(bar).show(ctx, |ui| self.sidebar(ui, idle));
        egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.style()).fill(clear)).show(ctx, |ui| {
            let clean_label = crate::i18n::t("파일 정리").to_string();
            let rules_label = crate::i18n::t("설정").to_string();
            self.poll_dupes();
            let dup_label = crate::i18n::t("중복 파일").to_string();
            self.poll_git();
            let git_label = crate::i18n::t("Git 압축").to_string();
            let tabs = [(View::Sizes, crate::i18n::t("폴더 용량").to_string()), (View::Clean, clean_label), (View::Dupes, dup_label), (View::Git, git_label), (View::Rules, rules_label)];
            if let Some(picked) = tab_row(ui, &self.view, tabs) {
                self.view = picked;
            }
            ui.add_space(8.0);
            match self.view {
                View::Sizes => self.size_chart(ui, !matches!(self.busy, Busy::Cleaning(_))),
                View::Rules => self.rules_tab(ui),
                View::Dupes => self.dupes_tab(ui),
                View::Git => self.git_tab(ui),
                View::Clean => {
                    if let (true, Busy::Scanning(sh)) = (self.items.is_empty(), &self.busy) {
                        // 찾는 동안 — 도는 고리, 지금까지 본 파일 수.
                        let files = sh.files.load(Ordering::Relaxed);
                        if busy_screen(ui, crate::i18n::t("정리 후보를 찾는 중입니다…"), &crate::tf!("파일 {}개를 확인했습니다", "{} files examined", group_digits(files)), true) {
                            sh.cancel.store(true, Ordering::Relaxed);
                        }
                    } else if self.items.is_empty() {
                        let msg = if !self.target_local() {
                            crate::i18n::t(NOT_LOCAL)
                        } else if normalize_root(&self.root) == self.scanned_root {
                            crate::i18n::t("정리할 항목을 찾지 못했습니다.")
                        } else {
                            crate::i18n::t("아직 검사하지 않았습니다.")
                        };
                        let can_scan = idle && self.target_local();
                        let mut go_scan = false;
                        ui.vertical_centered(|ui| {
                            ui.add_space((ui.available_height() * 0.36).max(20.0));
                            ui.weak(msg);
                            if can_scan {
                                ui.add_space(12.0);
                                go_scan = primary_button(ui, &crate::tf!("{} 검사", "Scan {}", self.root), true).clicked();
                            }
                        });
                        if go_scan {
                            self.start_scan();
                        }
                    } else if let Busy::Cleaning(sh) = &self.busy {
                        let current = sh.current.lock().unwrap().clone();
                        let freed = sh.freed.load(Ordering::Relaxed);
                        let title = crate::tf!("지우는 중입니다… {}", "Deleting… {}", format_size(freed));
                        if busy_screen(ui, &title, &current, true) {
                            sh.cancel.store(true, Ordering::Relaxed);
                        }
                    } else {
                        self.clean_actions(ui, idle);
                        ui.add_enabled_ui(idle && !self.confirm, |ui| self.table(ui));
                    }
                }
            }
        });
        if self.confirm {
            self.confirm_window(ctx);
        }
        if self.dup_confirm {
            self.dup_confirm_window(ctx);
        }
        self.dup_exclude_window(ctx);
        self.rules_edit_window(ctx);
        if cfg!(windows) {
            // 창틀이 없으니 테두리를 한 줄 긋고, 가장자리에서 크기를 바꾸게 한다.
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            if !maximized {
                // 포커스가 있으면 테두리가 강조색, 없으면 회색.
                let border = if ctx.input(|i| i.focused) {
                    egui::Stroke::new(1.0_f32, tint(ctx.style().visuals.panel_fill, egui::Color32::from_rgb(0x25, 0x7d, 0xe0), 0.75))
                } else {
                    ctx.style().visuals.widgets.noninteractive.bg_stroke
                };
                ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("window-border")))
                    .rect_stroke(ctx.screen_rect().shrink(0.5), radius, border);
                resize_edges(ctx);
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop();
        if let Some(job) = &self.size_job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(job) = &self.dup_job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(job) = &self.dup_del {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(job) = &self.git_job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(job) = &self.git_run {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.save_settings();
    }
}

// ── 도우미 ──────────────────────────────────────────────────

fn default_root() -> String {
    if cfg!(windows) {
        "C:\\".into()
    } else {
        scan::home_dir().map(|p| p.display().to_string()).unwrap_or_else(|| "/".into())
    }
}

/// `E:` 처럼 드라이브만 적으면 그 드라이브의 맨 위로 본다.
/// 필터가 이 항목을 보여 주는가.
fn filter_shows(filter: u8, recommended: bool) -> bool {
    match filter {
        1 => !recommended,
        2 => recommended,
        _ => true,
    }
}

fn normalize_root(text: &str) -> PathBuf {
    let t = text.trim().trim_matches('"');
    let path = if cfg!(windows) && t.len() == 2 && t.ends_with(':') { PathBuf::from(format!("{t}\\")) } else { PathBuf::from(t) };
    real_path(&path)
}

/// 경로를 실제 꼴로 바꾼다 — 짧은 이름(PROGRA~1), `/` 로 적은 경로, `..`, 대소문자, 링크를 모두 풀어서.
/// 안 그러면 같은 폴더를 다르게 적어 「검사하지 않는 곳」 확인을 비켜 갈 수 있다. 없는 경로는 그대로 돌려준다.
pub fn real_path(path: &Path) -> PathBuf {
    let Ok(real) = std::fs::canonicalize(path) else { return path.to_path_buf() };
    let text = real.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => real,
    }
}

#[cfg(windows)]
fn drive_roots() -> Vec<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
    }
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:\\", (b'A' + i) as char)).collect()
}

#[cfg(not(windows))]
fn drive_roots() -> Vec<String> {
    // 시스템 볼륨 `/` 와 /Volumes 아래에 붙은 볼륨. 링크(시스템 볼륨을 가리키는 `Macintosh HD` 등)는 뺀다.
    let mut v = vec!["/".to_string()];
    if let Ok(rd) = std::fs::read_dir("/Volumes") {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                v.push(e.path().display().to_string());
            }
        }
    }
    v
}

/// (남은 공간, 전체 크기). Windows 는 `GetDiskFreeSpaceExW` 를 직접 부른다 — 클러스터 수로 세는 옛 함수는
/// 큰 네트워크 드라이브에서 값이 잘린다(4096 GB 로 나온다).
#[cfg(windows)]
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    (ok != 0).then_some((avail, total))
}

#[cfg(not(windows))]
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    Some((fs2::available_space(path).ok()?, fs2::total_space(path).ok()?))
}

/// 시스템의 모든 드라이브와 남은 공간. 공간을 읽지 못하는 것(비어 있는 카드 리더 등)은 뺀다.
fn list_drives() -> Vec<Drive> {
    drive_roots()
        .into_iter()
        .filter_map(|root| {
            let (free, total) = disk_space(Path::new(&root))?;
            if total == 0 {
                return None;
            }
            let name = if cfg!(windows) { root.trim_end_matches('\\').to_string() } else { root.clone() };
            let local = is_local(Path::new(&root));
            Some(Drive { root, name, free, total, local })
        })
        .collect()
}

/// 드라이브 사용 비율의 구간 — 이 비율부터 「주의」, 「위험」.
const USE_WARN: f32 = 0.75;
const USE_DANGER: f32 = 0.90;
const WARN_COLOR: egui::Color32 = egui::Color32::from_rgb(0xf2, 0xa6, 0x00);
const DANGER_COLOR: egui::Color32 = egui::Color32::from_rgb(0xe0, 0x3a, 0x3a);

/// 중복 파일로 볼 최소 크기.
const DUP_MIN: [(&str, u64); 6] = [("모든 크기", 1), ("10 KB 이상", 10 << 10), ("100 KB 이상", 100 << 10), ("1 MB 이상", 1 << 20), ("10 MB 이상", 10 << 20), ("100 MB 이상", 100 << 20)];

const GIT_ESTIMATE_HINT: &str = "추정치입니다 — 미압축 크기의 절반으로 계산했습니다. 실제 결과는 저장소마다 다릅니다";

const NOT_LOCAL: &str = "로컬 디스크가 아니어서 정리할 수 없습니다.";

/// 이 컴퓨터에 달린 디스크(내장 · USB)에 있는 경로인가. 네트워크 드라이브 · 네트워크 경로 · 광학 드라이브는 아니다.
#[cfg(windows)]
pub fn is_local(path: &Path) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    // `X:\…` 꼴만 — `\\서버\공유` 는 네트워크다.
    let text = path.to_string_lossy();
    let mut chars = text.chars();
    let (Some(letter), Some(':')) = (chars.next(), chars.next()) else { return false };
    if !letter.is_ascii_alphabetic() {
        return false;
    }
    let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain(std::iter::once(0)).collect();
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, REMOVABLE | FIXED)
}

/// macOS — `mount` 가 그 볼륨에 `local` 을 붙였는가(네트워크 볼륨에는 없다).
#[cfg(target_os = "macos")]
pub fn is_local(path: &Path) -> bool {
    let Ok(out) = std::process::Command::new("mount").output() else { return false };
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .filter_map(|line| {
            let (_, rest) = line.split_once(" on ")?;
            let (point, opts) = rest.rsplit_once(" (")?;
            path.starts_with(point).then_some((point.len(), opts))
        })
        .max_by_key(|(len, _)| *len)
        .is_some_and(|(_, opts)| opts.split(',').any(|o| o.trim().trim_end_matches(')') == "local"))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn is_local(_path: &Path) -> bool {
    true
}

/// 원 그래프에 이름을 붙여 그리는 조각 수 — 나머지는 「그 밖」 하나로 모은다.
const PIE_SLICES: usize = 7;

/// 조각 색 — 정해진 순서대로 쓴다(밝은 화면 · 어두운 화면에서 각각 고른 값).
fn palette(ui: &egui::Ui) -> [egui::Color32; PIE_SLICES] {
    let hex: [u32; PIE_SLICES] = if ui.visuals().dark_mode {
        [0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef]
    } else {
        [0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2]
    };
    hex.map(|h| egui::Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8))
}

/// 고리의 한 토막. `from`·`to` 는 한 바퀴를 1 로 본 비율이고, 12시에서 시계 방향으로 돈다.
fn arc(p: &egui::Painter, center: egui::Pos2, radius: f32, from: f32, to: f32, width: f32, color: egui::Color32) {
    let tau = std::f32::consts::TAU;
    let steps = (((to - from) * tau * radius / 3.0).ceil() as usize).max(2);
    let points: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let a = (from + (to - from) * i as f32 / steps as f32) * tau;
            center + radius * egui::vec2(a.sin(), -a.cos())
        })
        .collect();
    p.add(egui::Shape::line(points, egui::Stroke::new(width, color)));
}

/// 제품 이름 표시(캡션바) — 회색 알약 모양에 이름 · 버전 · 펼침 표시(루미 계열 앱과 같은 모양).
/// 새 버전이 있을 때만(`update` 가 그 버전) 깜빡인다.
fn product_badge(ui: &mut egui::Ui, update: Option<&str>) -> egui::Response {
    let text = format!("DiskCleaner v{}", crate::update::current());
    let text = text.as_str();
    let font = egui::TextStyle::Body.resolve(ui.style());
    // 0.6초마다 회색과 주황을 오간다. 깜빡이는 동안은 화면을 계속 다시 그린다.
    let lit = update.is_some() && {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        (ui.input(|i| i.time) / 0.6) as i64 % 2 == 0
    };
    let (fill, ink) = if lit {
        (egui::Color32::from_rgb(0xf6, 0xb8, 0x86), egui::Color32::from_rgb(0x4a, 0x2c, 0x12))
    } else {
        (ui.visuals().widgets.inactive.bg_fill, ui.visuals().text_color())
    };
    let galley = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font, ink));
    // 새 버전이 없으면 이름표일 뿐이다 — 눌리지 않고 펼침 표시도 없다.
    let active = update.is_some();
    let (rect, resp) = ui.allocate_exact_size(galley.size() + egui::vec2(if active { 40.0 } else { 26.0 }, 8.0), if active { egui::Sense::click() } else { egui::Sense::hover() });
    let p = ui.painter();
    let fill = if active && resp.hovered() && !lit { ui.visuals().widgets.hovered.bg_fill } else { fill };
    p.rect_filled(rect, rect.height() / 2.0, fill);
    p.galley(egui::pos2(rect.left() + 13.0, rect.center().y - galley.size().y / 2.0), galley, ink);
    if !active {
        return resp;
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "product badge"));
    // 펼침 표시(⌄)
    let c = egui::pos2(rect.right() - 15.0, rect.center().y + 1.0);
    let stroke = egui::Stroke::new(1.5_f32, ink);
    p.line_segment([c + egui::vec2(-4.0, -2.5), c + egui::vec2(0.0, 1.5)], stroke);
    p.line_segment([c + egui::vec2(4.0, -2.5), c + egui::vec2(0.0, 1.5)], stroke);
    resp
}

/// 캡션바의 앱 아이콘 — 파란 둥근 네모 안에 고리(용량 그래프).
/// 앱 아이콘(64×64 RGBA) — 드라이브와 반짝임. 창 · 작업 표시줄 · 캡션바가 같은 그림을 쓴다.
pub const ICON_RGBA: &[u8] = include_bytes!("../assets/icon64.rgba");

fn app_icon_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::new("app-icon");
    let cached: Option<egui::TextureHandle> = ctx.data_mut(|d| d.get_temp(id));
    cached.unwrap_or_else(|| {
        let image = egui::ColorImage::from_rgba_unmultiplied([64, 64], ICON_RGBA);
        let tex = ctx.load_texture("app-icon", image, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    })
}

fn app_icon(ui: &mut egui::Ui) {
    let tex = app_icon_texture(ui.ctx());
    ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(22.0, 22.0)));
}

#[derive(Clone, Copy, PartialEq)]
enum CapIcon {
    Min,
    Max,
    Restore,
    Close,
}

/// 캡션바의 창 단추(최소화 · 최대화 · 닫기).
fn caption_button(ui: &mut egui::Ui, icon: CapIcon) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(44.0, ui.available_height()), egui::Sense::click());
    let p = ui.painter();
    let mut ink = ui.visuals().text_color();
    if resp.hovered() {
        if icon == CapIcon::Close {
            p.rect_filled(rect, 0.0, egui::Color32::from_rgb(0xea, 0x8a, 0x8a));
            ink = egui::Color32::WHITE;
        } else {
            p.rect_filled(rect, 0.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
    }
    let c = rect.center();
    let s = egui::Stroke::new(1.0_f32, ink);
    match icon {
        CapIcon::Min => {
            p.line_segment([c + egui::vec2(-5.0, 0.5), c + egui::vec2(5.0, 0.5)], s);
        }
        CapIcon::Max => {
            p.rect_stroke(egui::Rect::from_center_size(c, egui::vec2(10.0, 10.0)), 1.0, s);
        }
        CapIcon::Restore => {
            p.rect_stroke(egui::Rect::from_center_size(c + egui::vec2(-1.0, 1.0), egui::vec2(8.0, 8.0)), 1.0, s);
            p.line_segment([c + egui::vec2(-3.0, -3.0), c + egui::vec2(-3.0, -5.0)], s);
            p.line_segment([c + egui::vec2(-3.0, -5.0), c + egui::vec2(5.0, -5.0)], s);
            p.line_segment([c + egui::vec2(5.0, -5.0), c + egui::vec2(5.0, 3.0)], s);
            p.line_segment([c + egui::vec2(5.0, 3.0), c + egui::vec2(3.0, 3.0)], s);
        }
        CapIcon::Close => {
            p.line_segment([c + egui::vec2(-5.0, -5.0), c + egui::vec2(5.0, 5.0)], s);
            p.line_segment([c + egui::vec2(5.0, -5.0), c + egui::vec2(-5.0, 5.0)], s);
        }
    }
    resp
}

/// 보기 전환 단추 — 차트 모양 아이콘(원 그래프 / 히트맵). 고른 쪽은 바탕을 칠한다.
fn chart_button(ui: &mut egui::Ui, heat: bool, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(30.0, CTRL_H), egui::Sense::click());
    let p = ui.painter();
    let accent = palette(ui)[0];
    if selected {
        p.rect_filled(rect, 5.0, tint(ui.visuals().extreme_bg_color, accent, 0.20));
        p.rect_stroke(rect, 5.0, egui::Stroke::new(1.0_f32, tint(ui.visuals().extreme_bg_color, accent, 0.55)));
    } else if resp.hovered() {
        p.rect_filled(rect, 5.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let ink = if selected { accent } else { ui.visuals().text_color().gamma_multiply(0.75) };
    let c = rect.center();
    if heat {
        // 크기가 다른 네모 넷 — 큰 것 하나, 오른쪽에 둘, 아래에 하나
        let o = c - egui::vec2(8.0, 7.0);
        let cell = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(o + egui::vec2(x, y), egui::vec2(w, h));
        p.rect_filled(cell(0.0, 0.0, 9.0, 9.0), 1.5, ink);
        p.rect_filled(cell(10.5, 0.0, 5.5, 4.0), 1.0, ink.gamma_multiply(0.75));
        p.rect_filled(cell(10.5, 5.0, 5.5, 4.0), 1.0, ink.gamma_multiply(0.55));
        p.rect_filled(cell(0.0, 10.5, 16.0, 3.5), 1.0, ink.gamma_multiply(0.65));
    } else {
        // 고리 — 큰 조각과 작은 조각 둘
        arc(p, c, 5.8, 0.03, 0.60, 3.4, ink);
        arc(p, c, 5.8, 0.66, 0.84, 3.4, ink.gamma_multiply(0.7));
        arc(p, c, 5.8, 0.90, 0.97, 3.4, ink.gamma_multiply(0.5));
    }
    resp
}

/// 캡션바의 글자 단추 — 테두리 없이 글자만, 마우스를 올리면 테마 단추처럼 둥근 바탕이 깔린다.
fn text_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font, ui.visuals().text_color()));
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(galley.size().x + 16.0, 26.0), egui::Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
    let p = ui.painter();
    // 다른 단추처럼 테두리와 옅은 바탕을 둔다 — 글자만 있으면 누를 수 있는 것으로 보이지 않는다.
    let look = if resp.hovered() { ui.visuals().widgets.hovered } else { ui.visuals().widgets.inactive };
    p.rect(rect, 6.0, look.weak_bg_fill, look.bg_stroke);
    p.galley(rect.center() - galley.size() / 2.0, galley, ui.visuals().text_color());
    resp
}

/// 일하는 동안의 화면 — 가운데에 도는 고리, 무엇을 하는지, 얼마나 했는지, 「중지」. 모든 탭이 같은 모양을 쓴다.
/// 「중지」를 눌렀으면 true.
fn busy_screen(ui: &mut egui::Ui, title: &str, detail: &str, can_stop: bool) -> bool {
    let mut stop = false;
    ui.ctx().request_repaint_after(Duration::from_millis(100));
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.28).max(20.0));
        scan_ring(ui);
        ui.add_space(14.0);
        ui.add(egui::Label::new(title).truncate());
        if !detail.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(detail).weak()).truncate());
        }
        if can_stop {
            ui.add_space(14.0);
            stop = ui.button(crate::i18n::t("  중지  ")).clicked();
        }
    });
    stop
}

/// 언어 단추 — 글자 「가A」. 내 앱들이 같이 쓰는 모양 · 크기.
fn lang_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(34.0, 26.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 6.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    // 보통 굵기의 글자 「가A」 한 덩어리 — 「가」 높이 11px, 폭 19px 쯤.
    p.text(rect.center(), egui::Align2::CENTER_CENTER, "가A", egui::FontId::proportional(13.0), ui.visuals().strong_text_color());
    resp
}

/// 테마 단추 — 지금 테마를 선 그림으로 보인다(어두우면 초승달, 밝으면 해). 내 앱들이 같이 쓰는 모양.
fn theme_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(30.0, 26.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 6.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    // 가는 회색 선 그림 — 달은 13px, 해는 14px 쯤.
    let ink = if ui.visuals().dark_mode { egui::Color32::from_gray(185) } else { egui::Color32::from_gray(110) };
    let c = rect.center();
    let s = egui::Stroke::new(1.1_f32, ink);
    let tau = std::f32::consts::TAU;
    if ui.visuals().dark_mode {
        // 초승달의 윤곽 — 큰 원에서 비낀 원 밖에 있는 호와, 비낀 원에서 큰 원 안에 있는 호를 잇는다.
        let (r, o, ri) = (6.5_f32, c + egui::vec2(4.2, -3.6), 6.0_f32);
        let n = 96;
        let arc_run = |center: egui::Pos2, radius: f32, keep: &dyn Fn(egui::Pos2) -> bool| -> Vec<egui::Pos2> {
            let pts: Vec<egui::Pos2> = (0..n).map(|k| center + radius * egui::vec2((k as f32 / n as f32 * tau).cos(), (k as f32 / n as f32 * tau).sin())).collect();
            let start = (0..n).find(|&k| keep(pts[k]) && !keep(pts[(k + n - 1) % n])).unwrap_or(0);
            (0..n).map(|k| pts[(start + k) % n]).take_while(|q| keep(*q)).collect()
        };
        let mut outline = arc_run(c, r, &|q| (q - o).length() > ri);
        let mut inner = arc_run(o, ri, &|q| (q - c).length() < r);
        inner.reverse();
        outline.append(&mut inner);
        p.add(egui::Shape::closed_line(outline, s));
    } else {
        p.circle_stroke(c, 3.6, egui::Stroke::new(1.3_f32, ink));
        // 햇살은 선이 아니라 점 여덟 개
        for k in 0..8 {
            let a = k as f32 * tau / 8.0;
            p.circle_filled(c + 6.4 * egui::vec2(a.cos(), a.sin()), 0.9, ink);
        }
    }
    resp
}

/// 색 위에 얹는 글자색 — 밝은 색 위에는 어두운 글자, 어두운 색 위에는 흰 글자.
fn ink_on(c: egui::Color32) -> egui::Color32 {
    let lum = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
    if lum > 150.0 {
        egui::Color32::from_rgb(0x1a, 0x1a, 0x1a)
    } else {
        egui::Color32::WHITE
    }
}

/// 히트맵 배치 — 크기(큰 순)를 넓이로 하는 네모들을 `rect` 안에 되도록 정사각형에 가깝게 채운다.
fn treemap(sizes: &[f32], rect: egui::Rect) -> Vec<egui::Rect> {
    let total: f32 = sizes.iter().sum();
    let mut out = Vec::with_capacity(sizes.len());
    if total <= 0.0 || rect.area() <= 0.0 {
        return out;
    }
    let scale = rect.area() / total;
    let areas: Vec<f32> = sizes.iter().map(|s| s * scale).collect();
    let mut free = rect;
    let mut i = 0;
    while i < areas.len() {
        let short = free.width().min(free.height()).max(0.5);
        // 한 줄에 넣을수록 가장 길쭉한 네모가 덜 길쭉해지는 동안 더 넣는다.
        let worst = |sum: f32, min: f32, max: f32| {
            let s2 = short * short;
            (s2 * max / (sum * sum)).max(sum * sum / (s2 * min.max(1e-6)))
        };
        let mut sum = areas[i];
        let mut cur = worst(sum, areas[i], areas[i]);
        let mut j = i + 1;
        while j < areas.len() {
            let w = worst(sum + areas[j], areas[j], areas[i]);
            if w > cur {
                break;
            }
            sum += areas[j];
            cur = w;
            j += 1;
        }
        let thick = sum / short;
        let wide = free.width() >= free.height();
        let mut off = 0.0;
        for area in &areas[i..j] {
            let len = area / thick.max(1e-6);
            out.push(if wide {
                egui::Rect::from_min_size(egui::pos2(free.left(), free.top() + off), egui::vec2(thick, len))
            } else {
                egui::Rect::from_min_size(egui::pos2(free.left() + off, free.top()), egui::vec2(len, thick))
            });
            off += len;
        }
        if wide {
            free.min.x += thick;
        } else {
            free.min.y += thick;
        }
        i = j;
    }
    out
}

/// 창틀이 없는 창의 가장자리에서 크기를 바꾼다.
fn resize_edges(ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as D;
    use egui::CursorIcon as C;
    let rect = ctx.screen_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let m = 5.0;
    let (l, r, t, b) = (pos.x < rect.left() + m, pos.x > rect.right() - m, pos.y < rect.top() + m, pos.y > rect.bottom() - m);
    let (dir, cursor) = match (l, r, t, b) {
        (true, _, true, _) => (D::NorthWest, C::ResizeNwSe),
        (_, true, true, _) => (D::NorthEast, C::ResizeNeSw),
        (true, _, _, true) => (D::SouthWest, C::ResizeNeSw),
        (_, true, _, true) => (D::SouthEast, C::ResizeNwSe),
        (true, ..) => (D::West, C::ResizeHorizontal),
        (_, true, ..) => (D::East, C::ResizeHorizontal),
        (_, _, true, _) => (D::North, C::ResizeVertical),
        (_, _, _, true) => (D::South, C::ResizeVertical),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
    }
}

/// 검사 중임을 알리는 도는 고리 — 엷은 고리 위를 파란 호가 돈다.
fn scan_ring(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(56.0, 56.0), egui::Sense::hover());
    let t = ui.input(|i| i.time) as f32;
    let p = ui.painter();
    let c = rect.center();
    arc(p, c, 22.0, 0.0, 1.0, 5.0, ui.visuals().widgets.inactive.bg_fill);
    // 한 바퀴 1.2초. 호의 길이도 숨 쉬듯 늘었다 준다.
    let head = (t / 1.2).fract();
    let len = 0.18 + 0.12 * (t * 2.2).sin().abs();
    let accent = palette(ui)[0];
    if head + len <= 1.0 {
        arc(p, c, 22.0, head, head + len, 5.0, accent);
    } else {
        arc(p, c, 22.0, head, 1.0, 5.0, accent);
        arc(p, c, 22.0, 0.0, head + len - 1.0, 5.0, accent);
    }
}

/// 위 폴더로 가는 아이콘 단추(위쪽 화살표).
fn up_button(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(28.0, CTRL_H), sense);
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect_filled(rect, 6.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let ink = if !enabled {
        ui.visuals().weak_text_color().gamma_multiply(0.5)
    } else if resp.hovered() {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let c = rect.center();
    let stroke = egui::Stroke::new(1.7_f32, ink);
    p.line_segment([c + egui::vec2(0.0, 6.0), c + egui::vec2(0.0, -5.5)], stroke);
    p.line_segment([c + egui::vec2(-5.0, -0.5), c + egui::vec2(0.0, -6.0)], stroke);
    p.line_segment([c + egui::vec2(5.0, -0.5), c + egui::vec2(0.0, -6.0)], stroke);
    resp
}

/// 새로 고침 아이콘 단추 — 테두리 없이 둥근 화살표만, 마우스를 올리면 엷은 바탕.
fn refresh_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 6.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let ink = if resp.hovered() { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    let (c, r) = (rect.center(), 6.5);
    // 12시 조금 지난 곳에서 시계 방향으로 돌아 11시쯤에서 끝나는 호, 끝에 화살촉
    let (from, to) = (0.10, 0.88);
    arc(p, c, r, from, to, 1.6, ink);
    let a = to * std::f32::consts::TAU;
    let tip = c + r * egui::vec2(a.sin(), -a.cos());
    let dir = egui::vec2(a.cos(), a.sin()); // 진행 방향(접선)
    let out = egui::vec2(a.sin(), -a.cos()); // 바깥쪽
    p.add(egui::Shape::convex_polygon(
        vec![tip + dir * 4.2, tip + out * 3.4 - dir * 0.8, tip - out * 3.4 - dir * 0.8],
        ink,
        egui::Stroke::NONE,
    ));
    resp
}

/// 단추가 단추처럼 보이게 — 테두리 · 넉넉한 안쪽 여백 · 둥근 모서리.
fn apply_theme(ctx: &egui::Context, theme: u8) {
    ctx.set_theme(match theme {
        1 => egui::ThemePreference::Light,
        2 => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    });
}

fn apply_style(ctx: &egui::Context) {
    // 밝은 테마 · 어두운 테마 모두에 입힌다.
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = egui::vec2(10.0, 4.0);
        // 단추 · 콤보 · 체크 상자 줄의 높이를 하나로 — 줄 안에서 위아래가 어긋나지 않게 한다.
        style.spacing.interact_size.y = CTRL_H;
        // 스크롤바를 늘 보이게 — 기본은 마우스를 올려야 나타나서, 옆으로 더 있는지 알 수 없다.
        style.spacing.scroll = egui::style::ScrollStyle::solid();
        style.spacing.item_spacing.x = 6.0;
        let v = &mut style.visuals;
        let border = v.widgets.noninteractive.bg_stroke.color;
        let face = v.extreme_bg_color;
        let round = egui::Rounding::same(4.0); // 더 둥글면 체크 상자가 동그라미로 보인다
        v.widgets.inactive.weak_bg_fill = face;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, border);
        v.widgets.inactive.rounding = round;
        v.widgets.hovered.rounding = round;
        v.widgets.active.rounding = round;
        v.widgets.open.rounding = round;
        v.widgets.noninteractive.rounding = round;
    });
}

/// 한 줄 입력 칸 — 콤보 · 단추와 높이가 같도록 안쪽 여백을 맞춘다.
fn edit_line(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).margin(egui::Margin::symmetric(6.0, 3.0)).min_size(egui::vec2(0.0, CTRL_H)).vertical_align(egui::Align::Center)
}

/// 강조 단추(검사 · 삭제) — 쓸 수 있을 때 강조색으로 채운다.
/// 여럿 가운데 하나를 고르는 단추 묶음 — ( 옵션1 | 옵션2 ) 꼴. 다른 것을 누르면 그 번호를 돌려준다.
fn segmented(ui: &mut egui::Ui, id: &str, selected: usize, labels: &[&str]) -> Option<usize> {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let widths: Vec<f32> = labels.iter().map(|l| ui.fonts(|f| f.layout_no_wrap(l.to_string(), font.clone(), egui::Color32::WHITE).size().x) + 26.0).collect();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(widths.iter().sum(), CTRL_H), egui::Sense::hover());
    let dark = ui.visuals().dark_mode;
    let accent = if dark { egui::Color32::from_rgb(0x7e, 0xa6, 0xdc) } else { egui::Color32::from_rgb(0x8d, 0xb4, 0xea) };
    let base = ui.visuals().extreme_bg_color;
    let border = ui.visuals().widgets.inactive.bg_stroke;
    let enabled = ui.is_enabled();
    let text = if enabled { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    let p = ui.painter().clone();
    p.rect(rect, 6.0, ui.visuals().widgets.inactive.weak_bg_fill, border);
    let mut picked = None;
    let mut x = rect.left();
    let last = labels.len() - 1;
    for (i, label) in labels.iter().enumerate() {
        let seg = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(widths[i], rect.height()));
        x += widths[i];
        let resp = ui.interact(seg, ui.id().with((id, i)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, enabled, i == selected, *label));
        // 양 끝 조각만 바깥쪽 모서리를 둥글게.
        let round = egui::Rounding { nw: if i == 0 { 6.0 } else { 0.0 }, sw: if i == 0 { 6.0 } else { 0.0 }, ne: if i == last { 6.0 } else { 0.0 }, se: if i == last { 6.0 } else { 0.0 } };
        if i == selected {
            p.rect(seg, round, tint(base, accent, 0.45), egui::Stroke::new(1.0_f32, tint(base, accent, 0.95)));
        } else if resp.hovered() {
            p.rect_filled(seg.shrink(1.0), round, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        if i > 0 && i != selected && i - 1 != selected {
            p.line_segment([seg.left_top() + egui::vec2(0.0, 5.0), seg.left_bottom() - egui::vec2(0.0, 5.0)], border);
        }
        p.text(seg.center(), egui::Align2::CENTER_CENTER, *label, font.clone(), text);
        if resp.clicked() && i != selected {
            picked = Some(i);
        }
    }
    picked
}

/// 필터를 켜는 단추 — 켜져 있으면 다른 단추와 같은 모양에 파스텔 바탕만 입힌다(크기 · 글자 굵기는 그대로).
fn filter_button<'a>(ui: &egui::Ui, text: &'a str, on: bool) -> egui::Button<'a> {
    let button = egui::Button::new(text);
    if !on {
        return button;
    }
    let dark = ui.visuals().dark_mode;
    let accent = if dark { egui::Color32::from_rgb(0x7e, 0xa6, 0xdc) } else { egui::Color32::from_rgb(0x8d, 0xb4, 0xea) };
    let base = ui.visuals().extreme_bg_color;
    button.fill(tint(base, accent, if dark { 0.45 } else { 0.45 })).stroke(egui::Stroke::new(1.0_f32, tint(base, accent, 0.95)))
}

fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    // 단추에는 원색을 쓰지 않는다 — 차트 색과 따로 둔 파스텔 파랑.
    let accent = if ui.visuals().dark_mode { egui::Color32::from_rgb(0x7e, 0xa6, 0xdc) } else { egui::Color32::from_rgb(0x8d, 0xb4, 0xea) };
    let label = egui::RichText::new(text).strong();
    let button = if enabled {
        // 파스텔 바탕에 짙은 글자 — 원색 단추는 쓰지 않는다.
        let fill = tint(ui.visuals().extreme_bg_color, accent, if ui.visuals().dark_mode { 0.55 } else { 0.60 });
        let ink = if ui.visuals().dark_mode { egui::Color32::from_rgb(0xea, 0xf1, 0xfb) } else { egui::Color32::from_rgb(0x1f, 0x3a, 0x5f) };
        egui::Button::new(label.color(ink)).fill(fill).stroke(egui::Stroke::new(1.0_f32, tint(ui.visuals().extreme_bg_color, accent, 0.95)))
    } else {
        egui::Button::new(label)
    };
    ui.add_enabled(enabled, button.min_size(egui::vec2(0.0, CTRL_H)))
}

/// 탭 줄 — 고른 탭은 아래 내용과 이어진 면으로, 나머지는 글자만. 누른 탭을 돌려준다.
/// 고른 탭은 위 모서리가 둥글고, 아래는 바닥 줄로 부드럽게 퍼지며 이어진다.
fn tab_row(ui: &mut egui::Ui, current: &View, tabs: [(View, String); 5]) -> Option<View> {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    let face = ui.visuals().extreme_bg_color;
    let (text, weak) = (ui.visuals().text_color(), ui.visuals().weak_text_color());
    let mut picked = None;
    let mut chosen_rect = None;
    // 고른 탭의 면은 글자 밑에 깔려야 한다 — 자리를 먼저 잡아 두고, 탭 위치를 안 뒤에 채운다.
    let under = ui.painter().add(egui::Shape::Noop);

    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_space(12.0); // 왼쪽 여백
        for (view, label) in tabs {
            let chosen = view == *current;
            let galley = ui.fonts(|f| f.layout_no_wrap(label, font.clone(), if chosen { text } else { weak }));
            let (rect, resp) = ui.allocate_exact_size(galley.size() + egui::vec2(30.0, 16.0), egui::Sense::click());
            if chosen {
                chosen_rect = Some(rect);
            } else if resp.hovered() {
                ui.painter().rect_filled(rect.shrink2(egui::vec2(0.0, 2.0)), 7.0, ui.visuals().faint_bg_color);
            }
            ui.painter().galley(rect.center() - galley.size() / 2.0, galley, text);
            if resp.clicked() && !chosen {
                picked = Some(view);
            }
        }
    });

    let y = row.response.rect.bottom();
    let (left, right) = (ui.max_rect().left(), ui.max_rect().right());
    let p = ui.painter();
    let Some(r) = chosen_rect else {
        p.line_segment([egui::pos2(left, y), egui::pos2(right, y)], border);
        return picked;
    };
    // 고른 탭의 윤곽 — 왼발(바닥에서 휘어 올라옴) → 왼쪽 위 모서리 → 오른쪽 위 모서리 → 오른발(바닥으로 휘어 내려감)
    let (top_r, foot) = (8.0_f32, 7.0_f32);
    let quarter = |c: egui::Pos2, radius: f32, from: f32, to: f32| -> Vec<egui::Pos2> {
        (0..=8)
            .map(|k| {
                let a = (from + (to - from) * k as f32 / 8.0).to_radians();
                c + radius * egui::vec2(a.cos(), a.sin())
            })
            .collect()
    };
    let mut outline = Vec::new();
    outline.extend(quarter(egui::pos2(r.left() - foot, y - foot), foot, 90.0, 0.0));
    outline.extend(quarter(egui::pos2(r.left() + top_r, r.top() + top_r), top_r, 180.0, 270.0));
    outline.extend(quarter(egui::pos2(r.right() - top_r, r.top() + top_r), top_r, 270.0, 360.0));
    outline.extend(quarter(egui::pos2(r.right() + foot, y - foot), foot, 180.0, 90.0));
    // 면 — 몸통과 두 발(발은 모서리 점에서 부채꼴로 채운다)
    let mut shapes = vec![egui::Shape::rect_filled(
        egui::Rect::from_min_max(r.left_top(), egui::pos2(r.right(), y + 1.0)),
        egui::Rounding { nw: top_r, ne: top_r, sw: 0.0, se: 0.0 },
        face,
    )];
    for (corner, c, from, to) in [
        (egui::pos2(r.left(), y + 1.0), egui::pos2(r.left() - foot, y - foot), 90.0, 0.0),
        (egui::pos2(r.right(), y + 1.0), egui::pos2(r.right() + foot, y - foot), 180.0, 90.0),
    ] {
        let mut fan = vec![corner];
        fan.extend(quarter(c, foot, from, to));
        shapes.push(egui::Shape::convex_polygon(fan, face, egui::Stroke::NONE));
    }
    shapes.push(egui::Shape::line(outline, border));
    p.set(under, egui::Shape::Vec(shapes));
    p.line_segment([egui::pos2(left, y), egui::pos2(r.left() - foot, y)], border);
    p.line_segment([egui::pos2(r.right() + foot, y), egui::pos2(right, y)], border);
    picked
}

/// 「추천」 · 「확인」 표시 — 폭이 같아서 글이 줄 맞춰 선다.
fn badge(ui: &mut egui::Ui, recommended: bool) {
    if recommended {
        let fill = tint(ui.visuals().extreme_bg_color, palette(ui)[0], 0.16);
        badge_word(ui, fill, crate::i18n::t("추천"), false);
    } else {
        let fill = ui.visuals().widgets.inactive.bg_fill;
        badge_word(ui, fill, crate::i18n::t("확인"), false);
    }
}

/// 정리 후보 한 줄의 판정 — 추천 / 확인 / 위험 / 잠김. 위험은 색만이 아니라 ⚠ 와 글자로도 알린다.
fn verdict_badge(ui: &mut egui::Ui, it: &Item) {
    if it.locked {
        badge_word(ui, egui::Color32::TRANSPARENT, crate::i18n::t("잠김"), true);
    } else if it.risky {
        risk_badge(ui).on_hover_text(crate::i18n::t("되돌리기 어렵거나, 사용 중이거나, 내 자료일 수 있습니다."));
    } else {
        badge(ui, it.recommended);
    }
}

/// 「⚠ 위험」 표시.
fn risk_badge(ui: &mut egui::Ui) -> egui::Response {
    let word = format!("⚠ {}", crate::i18n::t("위험"));
    let font = egui::TextStyle::Small.resolve(ui.style());
    let w = ui.fonts(|f| f.layout_no_wrap(word.clone(), font.clone(), egui::Color32::WHITE).size().x);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2((w + 12.0).max(38.0), 18.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 4.0, tint(ui.visuals().extreme_bg_color, DANGER_COLOR, 0.16));
    let ink = if ui.visuals().dark_mode { egui::Color32::from_rgb(0xff, 0x8a, 0x80) } else { egui::Color32::from_rgb(0xb3, 0x1b, 0x1b) };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, word, font, ink);
    resp
}

fn badge_word(ui: &mut egui::Ui, fill: egui::Color32, word: &str, outline: bool) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let w = ui.fonts(|f| f.layout_no_wrap(word.to_string(), font, egui::Color32::WHITE).size().x);
    let (rect, _) = ui.allocate_exact_size(egui::vec2((w + 12.0).max(38.0), 18.0), egui::Sense::hover());
    let stroke = if outline { ui.visuals().widgets.noninteractive.bg_stroke } else { egui::Stroke::NONE };
    ui.painter().rect(rect, 4.0, fill, stroke);
    let ink = if word == crate::i18n::t("추천") { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, word, egui::TextStyle::Small.resolve(ui.style()), ink);
}

/// `base` 에 `accent` 를 `amount`(0~1)만큼 섞은 색.
fn tint(base: egui::Color32, accent: egui::Color32, amount: f32) -> egui::Color32 {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    egui::Color32::from_rgb(mix(base.r(), accent.r()), mix(base.g(), accent.g()), mix(base.b(), accent.b()))
}

/// 중복 예외 규칙 파일 — 설정 파일 옆.
fn dup_exclude_path() -> Option<PathBuf> {
    settings_path().map(|p| p.with_file_name("dup_exclude.txt"))
}

/// 시험에서는 진짜 설정 폴더를 절대 쓰지 않는다 — 시험이 사용자의 규칙을 읽어 결과가 달라지거나, 규칙 파일을 덮어쓰는 일을 막는다.
#[cfg(test)]
pub(crate) fn settings_path() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("dc-test-config-{}", std::process::id())).join("DiskCleaner").join("settings.txt"))
}

#[cfg(not(test))]
pub(crate) fn settings_path() -> Option<PathBuf> {
    let dir = if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else if cfg!(target_os = "macos") {
        scan::home_dir()?.join("Library").join("Application Support")
    } else {
        scan::home_dir()?.join(".config")
    };
    Some(dir.join("DiskCleaner").join("settings.txt"))
}

const HOME_URL: &str = crate::update::REPO_URL;

/// 홈 아이콘(가는 선) + 주소. 누르면 브라우저로 연다.
/// 후원 페이지(GitHub Sponsors).
const SPONSOR_URL: &str = "https://github.com/sponsors/civilian7";

/// 아래 줄의 후원 링크 — 하트와 「후원」. 평소에는 글자색, 올리면 분홍.
fn sponsor_link(ui: &mut egui::Ui) -> egui::Response {
    let text = crate::i18n::t("후원");
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE).size().x);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0 + width, 18.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(crate::i18n::t("이 프로그램이 도움이 되었다면 후원으로 응원해 주세요 — GitHub Sponsors 를 엽니다"));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, "sponsor"));
    let pink = egui::Color32::from_rgb(0xdb, 0x61, 0xa2);
    let color = if resp.hovered() { pink } else { ui.visuals().text_color() };
    let p = ui.painter();
    // 하트 — 위의 두 원과 아래 세모.
    let (cx, cy) = (rect.left() + 7.0, rect.center().y);
    let r = 3.3_f32;
    p.circle_filled(egui::pos2(cx - r + 0.4, cy - 1.6), r, pink);
    p.circle_filled(egui::pos2(cx + r - 0.4, cy - 1.6), r, pink);
    p.add(egui::Shape::convex_polygon(
        vec![egui::pos2(cx - 6.0, cy - 0.3), egui::pos2(cx + 6.0, cy - 0.3), egui::pos2(cx, cy + 6.0)],
        pink,
        egui::Stroke::NONE,
    ));
    p.text(egui::pos2(rect.left() + 20.0, rect.center().y), egui::Align2::LEFT_CENTER, text, font, color);
    resp
}

fn home_link(ui: &mut egui::Ui) -> egui::Response {
    let text = "github.com/civilian7/DiskCleaner";
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE).size().x);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(23.0 + width, 18.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(HOME_URL);
    let color = if resp.hovered() { ui.visuals().hyperlink_color } else { ui.visuals().text_color() };
    let p = ui.painter();
    // 집 — 지붕과 몸통, 문.
    let (cx, cy) = (rect.left() + 7.0, rect.center().y);
    let at = |x: f32, y: f32| egui::pos2(cx + x, cy + y);
    let line = egui::Stroke::new(1.2_f32, color);
    p.add(egui::Shape::line(vec![at(-6.0, 0.0), at(0.0, -5.5), at(6.0, 0.0)], line));
    p.add(egui::Shape::line(vec![at(-4.2, -1.2), at(-4.2, 5.5), at(4.2, 5.5), at(4.2, -1.2)], line));
    p.add(egui::Shape::line(vec![at(-1.3, 5.5), at(-1.3, 2.0), at(1.3, 2.0), at(1.3, 5.5)], line));
    p.text(egui::pos2(rect.left() + 23.0, rect.center().y), egui::Align2::LEFT_CENTER, text, font, color);
    resp
}

/// 온도의 색 — 30도 아래는 파랑, 40도 초록, 50도 주황, 60도부터 빨강. 사이는 이어서 바뀐다.
/// 디스크가 알려 주는 경고 온도가 더 낮으면(60도 미만) 그 온도에서 빨강이 되도록 당긴다.
fn temp_color(deg: i16, warn: Option<i16>) -> egui::Color32 {
    const STOPS: [(f32, [u8; 3]); 4] = [(30.0, [0x2f, 0x8f, 0xd8]), (40.0, [0x1f, 0xa3, 0x4a]), (50.0, [0xd9, 0x8a, 0x1c]), (60.0, [0xd0, 0x3b, 0x3b])];
    let hot = warn.map_or(60.0, |w| (w as f32).min(60.0));
    // 30~60 을 30~hot 에 맞춘다.
    let t = 30.0 + (deg as f32 - 30.0) * 30.0 / (hot - 30.0).max(1.0);
    let t = t.clamp(30.0, 60.0);
    let i = STOPS.windows(2).position(|w| t <= w[1].0).unwrap_or(2);
    let ((a, ca), (b, cb)) = (STOPS[i], STOPS[i + 1]);
    let f = (t - a) / (b - a);
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f).round() as u8;
    egui::Color32::from_rgb(mix(ca[0], cb[0]), mix(ca[1], cb[1]), mix(ca[2], cb[2]))
}

/// `x,y,너비,높이,최대화` 한 줄을 읽는다.
fn parse_window(v: &str) -> Option<([f32; 4], bool)> {
    let n: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    (n.len() == 5 && n[2] >= 200.0 && n[3] >= 200.0).then(|| ([n[0], n[1], n[2], n[3]], n[4] != 0.0))
}

/// 지난번 창의 위치 · 크기 — 창을 만들기 전에 읽는다. 위치가 지금 화면 밖이면(모니터를 뗐을 때) 크기만 돌려준다.
pub fn saved_window() -> Option<(Option<[f32; 2]>, [f32; 2], bool)> {
    let text = std::fs::read_to_string(settings_path()?).ok()?;
    let (rect, max) = text.lines().filter_map(|l| l.strip_prefix("win=")).find_map(parse_window)?;
    let [x, y, w, h] = rect;
    Some((on_screen(x, y, w).then_some([x, y]), [w, h], max))
}

/// 창의 제목 줄이 화면 안에 걸치는가.
#[cfg(windows)]
fn on_screen(x: f32, y: f32, w: f32) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
    }
    // 모든 모니터를 합친 화면(가상 화면)의 왼쪽 · 위 · 너비 · 높이.
    let (vx, vy, vw, vh) = unsafe { (GetSystemMetrics(76) as f32, GetSystemMetrics(77) as f32, GetSystemMetrics(78) as f32, GetSystemMetrics(79) as f32) };
    x + w > vx + 120.0 && x < vx + vw - 120.0 && y >= vy - 8.0 && y < vy + vh - 80.0
}

#[cfg(not(windows))]
fn on_screen(_x: f32, _y: f32, _w: f32) -> bool {
    true
}

/// 창의 가장 작은 높이.
const MIN_H: f32 = 560.0;
/// 창의 가장 작은 너비(바닥값) — 도구 줄이 더 넓으면 [`row_need`] 가 잰 값으로 늘어난다.
const MIN_W: f32 = 900.0;

/// 도구 줄이 겹치지 않으려면 창이 얼마나 넓어야 하는지 잰다 — 왼쪽 단추들이 끝나는 곳 + 오른쪽 무리의 너비.
/// 오른쪽 글(「선택 N개 · 크기」「전체 N개 · 크기」)은 지금 보이지 않아도 가장 길 때를 잡는다.
/// 가장 큰 값을 모아 두면 `update` 가 창의 최소 크기로 건다.
fn row_need(ui: &egui::Ui, left_end: f32) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let measure = |s: &str| ui.fonts(|f| f.layout_no_wrap(s.to_string(), font.clone(), egui::Color32::WHITE).size().x);
    let worst = measure(crate::i18n::t("선택 항목 정리")) + 26.0 + measure("선택 9999개 · 999.9 GB") + measure("전체 9999그룹 · 999.9 GB") + 44.0;
    let right = ui.min_rect().width().max(worst);
    let margin = ui.ctx().screen_rect().right() - ui.max_rect().right();
    let need = (left_end + 12.0 + right + margin).ceil();
    let id = egui::Id::new("need-w");
    ui.ctx().data_mut(|d| {
        let now: f32 = d.get_temp(id).unwrap_or(0.0);
        if need > now {
            d.insert_temp(id, need);
        }
    });
}

/// 칸에 다 들어가지 않는 경로는 가운데를 「…」로 줄인다 — 드라이브 쪽 앞머리와 파일 · 폴더 이름이 든 끝이 함께 보인다.
fn mid_elide(ui: &egui::Ui, text: &str, width: f32) -> String {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let measure = |s: &str| ui.fonts(|f| f.layout_no_wrap(s.to_string(), font.clone(), egui::Color32::WHITE).size().x);
    if width <= 0.0 || measure(text) <= width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    // 남길 글자 수를 이분 탐색한다. 앞 1/3, 뒤 2/3 — 끝 쪽 이름이 더 중요하다.
    let cut = |keep: usize| {
        let head = keep / 3;
        let tail = keep - head;
        let mut out: String = chars[..head].iter().collect();
        out.push('…');
        out.extend(&chars[chars.len() - tail..]);
        out
    };
    let (mut lo, mut hi) = (2usize, chars.len().saturating_sub(1));
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if measure(&cut(mid)) <= width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    cut(lo.min(chars.len().saturating_sub(1)))
}

pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB * KB {
        format!("{:.1} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn format_date(it: &Item) -> String {
    match it.modified {
        Some(t) => chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d").to_string(),
        None => String::new(),
    }
}

/// 경로의 오른쪽 단추 메뉴에 넣는 공통 항목 — 든 폴더 열기 · 탐색기에서 보기 · 경로 복사. 모든 탭이 같이 쓴다.
fn path_menu(ui: &mut egui::Ui, path: &Path) {
    let folder = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    if ui.button(crate::i18n::t("폴더 열기")).on_hover_text(folder.display().to_string()).clicked() {
        open_folder(folder);
        ui.close_menu();
    }
    let show = if cfg!(target_os = "macos") { crate::i18n::t("Finder에서 보기") } else { crate::i18n::t("탐색기에서 보기") };
    if ui.button(show).clicked() {
        reveal(path);
        ui.close_menu();
    }
    if ui.button(crate::i18n::t("경로 복사")).clicked() {
        ui.ctx().copy_text(path.display().to_string());
        ui.close_menu();
    }
    if ui.button(crate::i18n::t("폴더 경로 복사")).clicked() {
        ui.ctx().copy_text(folder.display().to_string());
        ui.close_menu();
    }
}

/// 폴더를 파일 관리자에서 연다.
fn open_folder(path: &Path) {
    use std::process::Command;
    let _ = if cfg!(windows) {
        Command::new("explorer").arg(path).spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(path).spawn()
    } else {
        Command::new("xdg-open").arg(path).spawn()
    };
}

fn reveal(path: &Path) {
    use std::process::Command;
    let _ = if cfg!(windows) {
        // 경로를 따옴표로 직접 싼다 — 빈칸이나 쉼표가 든 경로를 Rust 가 통째로 따옴표에 넣으면 탐색기가 알아듣지 못한다.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn()
        }
        #[cfg(not(windows))]
        {
            Command::new("explorer").arg(path).spawn()
        }
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg("-R").arg(path).spawn()
    } else {
        Command::new("xdg-open").arg(path.parent().unwrap_or(path)).spawn()
    };
}
