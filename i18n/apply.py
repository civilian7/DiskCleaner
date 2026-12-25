import io,re,sys
sys.stdout.reconfigure(encoding='utf-8')
def load(p): return io.open(p, encoding='utf-8').read()
def save(p, s): io.open(p, 'w', encoding='utf-8', newline='\n').write(s)
HAN=re.compile(r'[가-힣]')
pairs=[]
for line in load('i18n/tr.txt').split('\n'):
    if ' ||| ' not in line: continue
    ko,en=line.split(' ||| ',1)
    pairs.append((ko,en.replace('"','\\"')))
T=dict(pairs)
missing=set()

# i18n.rs
rows=''.join(f'    ("{k}", "{v}"),\n' for k,v in pairs)
save('src/i18n.rs', '''//! 화면 언어 — 한국어(기본)와 영어.
//!
//! 소스의 글은 한국어다. 영어는 아래 표에서 찾는다(`t`). 값을 끼워 넣는 글은 `tf!` 가 두 언어의 틀을 같이 든다.
//! 표는 `i18n/tr.txt` 에서 `i18n/apply.py` 로 만든다.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn en() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn set_en(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

/// 한국어 글을 지금 언어로. 표에 없으면 그대로 돌려준다(경로 · 사용자가 적은 글).
pub fn t(ko: &str) -> &str {
    if !en() {
        return ko;
    }
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| TABLE.iter().copied().collect()).get(ko).copied().unwrap_or(ko)
}

/// 정리 후보의 설명 — 검사 때 한국어로 만들어 둔 것을 보여 줄 때 옮긴다.
pub fn note(s: &str) -> String {
    if !en() {
        return s.to_string();
    }
    let (base, fresh) = match s.strip_suffix(FRESH) {
        Some(b) => (b, true),
        None => (s, false),
    };
    let mut out = match base.strip_prefix("내 규칙") {
        Some(rest) => format!("My rule{rest}"),
        None => t(base).to_string(),
    };
    if fresh {
        out.push_str(t(FRESH));
    }
    out
}

/// 최근에 바뀐 폴더의 설명 뒤에 붙는 말.
pub const FRESH: &str = " · 최근에 바뀜 — 사용 중일 수 있어 추천에서 제외";

/// 값을 끼워 넣는 글 — `tf!("한국어 틀", "영어 틀", 값…)`.
#[macro_export]
macro_rules! tf {
    ($ko:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::en() { format!($en $(, $arg)*) } else { format!($ko $(, $arg)*) }
    };
}

const TABLE: &[(&str, &str)] = &[
''' + rows + '];\n')

LIT=r'"((?:[^"\\]|\\.)*)"'
def do(path, wrap_plain):
    s=load(path)
    cut=s.find('#[cfg(test)]\nmod tests')
    head,tail=(s,'') if cut<0 else (s[:cut],s[cut:])
    def f(m):
        ko=m.group(1)
        if not HAN.search(ko): return m.group(0)
        if ko not in T: missing.add(ko); return m.group(0)
        return f'crate::tf!("{ko}", "{T[ko]}"'
    head=re.sub(r'format!\(\s*'+LIT, f, head)
    if wrap_plain:
        out=[]
        prev=''
        for line in head.split('\n'):
            st=line.lstrip()
            was,prev=prev,line
            if was.rstrip().endswith('tf!('):
                out.append(line); continue
            if st.startswith('//') or 'const ' in line or 'concat!' in line or re.match(r'\s*\("\d+ [MG]B 이상"', line) or 'crate::tf!(' in line and False:
                out.append(line); continue
            def g(m):
                ko=m.group(1)
                pre=line[:m.start()]
                if not HAN.search(ko): return m.group(0)
                if pre.rstrip().endswith('tf!(') or pre.endswith('i18n::t(') : return m.group(0)
                # 줄 끝 주석 안
                if re.search(r'(^|\s)//', re.sub(LIT,'""',pre)): return m.group(0)
                if ko not in T: missing.add(ko); return m.group(0)
                return f'crate::i18n::t("{ko}")'
            # tf!( 로 바뀐 줄은 첫 두 글(한국어 · 영어 틀)을 건드리지 않는다
            if 'crate::tf!(' in line:
                i=line.index('crate::tf!(')
                m2=re.match(r'crate::tf!\('+LIT+r',\s*'+LIT, line[i:])
                j=i+(m2.end() if m2 else 0)
                rest=line[j:]
                base=line[:j]
                def g2(m):
                    ko=m.group(1)
                    if not HAN.search(ko) or ko not in T: return m.group(0)
                    return f'crate::i18n::t("{ko}")'
                out.append(base+re.sub(LIT,g2,rest)); continue
            out.append(re.sub(LIT,g,line))
        head='\n'.join(out)
    save(path, head+tail)

s=load('src/app.rs')
a='''None => ui.weak(concat!("DiskCleaner v", env!("CARGO_PKG_VERSION"), " — 최신 버전입니다")),'''
s=s.replace(a,'''None => ui.weak(format!("DiskCleaner v{} — {}", env!("CARGO_PKG_VERSION"), crate::i18n::t("최신 버전입니다"))),''')
# 언어 단추 → 아이콘
a='@@none@@'
s=s.replace(a,'''                    if lang_button(ui).on_hover_text(if en { "Language: English → 한국어" } else { "언어: 한국어 → English" }).clicked() {
''')
s=s.replace('@@none2@@','''/// 언어 단추 — 「가A」 아이콘.
fn lang_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(34.0, 26.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 6.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let ink = ui.visuals().text_color();
    let c = rect.center();
    p.text(c + egui::vec2(-6.0, -1.0), egui::Align2::CENTER_CENTER, "가", egui::FontId::proportional(14.0), ink);
    p.text(c + egui::vec2(7.0, 2.0), egui::Align2::CENTER_CENTER, "A", egui::FontId::proportional(11.5), ink);
    resp
}

/// 테마 단추 — 지금 테마를''',1)
save('src/app.rs',s)
s=load('src/scan.rs')
a='(false, format!("{} · 최근 24시간 안에 바뀜 — 쓰는 중일 수 있어 추천에서 뺌", h.note))'
s=s.replace(a,'(false, format!("{}{}", h.note, crate::i18n::FRESH))')
save('src/scan.rs',s)

do('src/app.rs', True)
do('src/user_rules.rs', False)
do('src/clean.rs', True)
print('MISSING', len(missing))
for m in sorted(missing): print(repr(m))
