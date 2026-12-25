//! 새 버전 알림 카드(egui) — 창 오른쪽 위에 뜬다.
//!
//! 주색 그라데이션 머리(앱 아이콘 · "새 버전이 있습니다" · `현재 → 새` 알약), 알림 줄, 업데이트 내용(스크롤),
//! [릴리스 노트 전체 보기] 링크, 아래 같은 크기 세 단추 `[업데이트] [보류] [건너뛰기]`.
//! 카드는 무엇을 눌렀는지만 알려 준다 — 하는 일은 앱이 정한다. Esc 는 보류.

use egui::{pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke};

use crate::Release;

/// 카드 재료.
pub struct Card<'a> {
    /// 지금 버전(`v` 없이).
    pub current: &'a str,
    pub release: &'a Release,
    /// 머리에 넣을 앱 아이콘.
    pub icon: Option<&'a egui::TextureHandle>,
    /// 주색(머리 바탕 · [업데이트] 단추).
    pub primary: Color32,
    pub english: bool,
    /// 자동 설치를 할 수 있는가 — 아니면 [업데이트]는 릴리스 페이지를 여는 뜻이 된다(앱이 그렇게 처리한다).
    pub can_install: bool,
    /// 지금 설치할 수 없는 까닭(작업 중 등). 있으면 [업데이트]가 흐려지고 이 글이 풍선말로 나온다.
    pub blocked: Option<&'a str>,
    /// 제목 표시줄 아래로 띄울 거리.
    pub top: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// [업데이트]
    Update,
    /// [보류] — 카드만 닫는다.
    Later,
    /// [건너뛰기] — 이 버전은 다시 알리지 않는다.
    Skip,
    /// [릴리스 노트 전체 보기]
    Notes,
}

const WIDTH: f32 = 380.0;
const LOGO: f32 = 56.0;
const HEAD: f32 = 166.0;
const ROUND: f32 = 12.0;

fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// 위쪽 모서리만 둥근 대각선 그라데이션.
fn gradient_head(p: &egui::Painter, rect: Rect, from: Color32, to: Color32) {
    let mut outline = Vec::new();
    let steps = 8;
    for (cx, start) in [(rect.left() + ROUND, std::f32::consts::PI), (rect.right() - ROUND, 1.5 * std::f32::consts::PI)] {
        for i in 0..=steps {
            let a = start + std::f32::consts::FRAC_PI_2 * i as f32 / steps as f32;
            outline.push(pos2(cx + ROUND * a.cos(), rect.top() + ROUND + ROUND * a.sin()));
        }
    }
    outline.push(rect.right_bottom());
    outline.push(rect.left_bottom());
    let shade = |at: egui::Pos2| lerp(from, to, (((at.x - rect.left()) / rect.width() + (at.y - rect.top()) / rect.height()) / 2.0).clamp(0.0, 1.0));
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), shade(rect.center()));
    for at in &outline {
        mesh.colored_vertex(*at, shade(*at));
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(egui::Shape::mesh(mesh));
}

/// 카드를 그린다. 이번 프레임에 누른 것이 있으면 돌려준다.
pub fn show(ctx: &egui::Context, card: &Card) -> Option<Choice> {
    let tr = |ko: &'static str, en: &'static str| if card.english { en } else { ko };
    let mut out = None;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        out = Some(Choice::Later);
    }
    let r = card.release;
    egui::Area::new(egui::Id::new("ghupdate-card")).order(egui::Order::Foreground).anchor(Align2::RIGHT_TOP, vec2(-12.0, card.top + 12.0)).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).inner_margin(0.0).rounding(ROUND).show(ui, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            // ── 머리 ──
            let (head, _) = ui.allocate_exact_size(vec2(WIDTH, HEAD), Sense::hover());
            let p = ui.painter().clone();
            let primary = card.primary;
            gradient_head(&p, head, primary, lerp(primary, Color32::BLACK, 0.24));
            let white = Color32::WHITE;
            let logo = Rect::from_center_size(pos2(head.center().x, head.top() + 24.0 + LOGO / 2.0), vec2(LOGO, LOGO));
            p.rect_filled(logo.translate(vec2(0.0, 2.0)), 14.0, Color32::from_black_alpha(40));
            p.rect_filled(logo, 14.0, Color32::from_white_alpha(242));
            match card.icon {
                Some(tex) => {
                    let at = Rect::from_center_size(logo.center(), vec2(LOGO - 12.0, LOGO - 12.0));
                    p.image(tex.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), white);
                }
                None => {
                    // 내려받기 화살표
                    let (c, line) = (logo.center(), Stroke::new(2.4_f32, primary));
                    p.line_segment([c + vec2(0.0, -11.0), c + vec2(0.0, 5.0)], line);
                    p.add(egui::Shape::line(vec![c + vec2(-7.0, -2.0), c + vec2(0.0, 5.0), c + vec2(7.0, -2.0)], line));
                    p.line_segment([c + vec2(-10.0, 11.0), c + vec2(10.0, 11.0)], line);
                }
            }
            let title_y = logo.bottom() + 10.0 + 11.0;
            p.text(pos2(head.center().x, title_y), Align2::CENTER_CENTER, tr("새 버전이 있습니다", "A new version is available"), FontId::proportional(17.0), white);
            // `v현재 → v새` 알약
            let small = FontId::proportional(12.5);
            let now = p.layout_no_wrap(format!("v{}", card.current), small.clone(), white);
            let new = p.layout_no_wrap(format!("v{}", r.version), small.clone(), primary);
            let arrow = p.layout_no_wrap("→".to_string(), small, white);
            let (pad, gap, h) = (10.0, 8.0, 22.0);
            let total = now.size().x + new.size().x + arrow.size().x + pad * 4.0 + gap * 2.0;
            let y = title_y + 11.0 + 10.0 + h / 2.0;
            let mut x = head.center().x - total / 2.0;
            let mut pill = |galley: std::sync::Arc<egui::Galley>, fill: Option<Color32>, ink: Color32| {
                let w = galley.size().x + if fill.is_some() { pad * 2.0 } else { 0.0 };
                let at = Rect::from_min_size(pos2(x, y - h / 2.0), vec2(w, h));
                if let Some(fill) = fill {
                    p.rect_filled(at, h / 2.0, fill);
                }
                p.galley(pos2(at.center().x - galley.size().x / 2.0, y - galley.size().y / 2.0), galley, ink);
                x += w + gap;
            };
            pill(now, Some(Color32::from_white_alpha(56)), white);
            pill(arrow, None, white);
            pill(new, Some(white), primary);

            // ── 몸 ──
            egui::Frame::none().inner_margin(egui::Margin { left: 18.0, right: 18.0, top: 14.0, bottom: 14.0 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                let muted = ui.visuals().weak_text_color();
                let warn = ui.visuals().warn_fg_color;
                let line = |ui: &mut egui::Ui, text: String, color: Color32| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(color)).wrap());
                };
                let mut facts = Vec::new();
                if let Some(day) = &r.published {
                    facts.push(format!("{} {day}", tr("게시일", "Released")));
                }
                if let Some(size) = r.size {
                    facts.push(crate::size_text(size));
                }
                if !facts.is_empty() {
                    line(ui, facts.join(" · "), muted);
                }
                if !r.has_sum {
                    line(ui, tr("검증할 해시가 릴리스에 없어 자동으로 설치하지 않습니다. [업데이트]는 릴리스 페이지를 엽니다.", "This release has no checksum, so it is not installed automatically. [Update] opens the release page.").into(), warn);
                } else if !card.can_install {
                    line(ui, tr("이 위치에서는 자동으로 설치할 수 없습니다. [업데이트]는 릴리스 페이지를 엽니다.", "Automatic install is not available here. [Update] opens the release page.").into(), warn);
                } else {
                    line(ui, tr("내려받은 파일은 SHA-256 해시가 맞을 때만 설치합니다.", "The download is installed only if its SHA-256 checksum matches.").into(), muted);
                }

                let notes = crate::plain_notes(&r.notes);
                if !notes.is_empty() {
                    line(ui, tr("업데이트 내용", "What's new").into(), muted);
                    egui::Frame::none()
                        .fill(ui.visuals().faint_bg_color)
                        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                        .rounding(6.0)
                        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().id_salt("ghupdate-notes").max_height(190.0).auto_shrink([false, true]).show(ui, |ui| {
                                ui.add(egui::Label::new(RichText::new(notes).size(13.0)).wrap());
                            });
                        });
                }
                if ui.link(RichText::new(tr("릴리스 노트 전체 보기", "View Full Release Notes")).size(12.5)).clicked() {
                    out = Some(Choice::Notes);
                }

                // 같은 크기 세 단추
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let size = vec2((ui.available_width() - 16.0) / 3.0, 30.0);
                    let update = egui::Button::new(RichText::new(tr("업데이트", "Update")).color(white)).fill(primary).min_size(size);
                    let resp = ui.add_enabled(card.blocked.is_none(), update);
                    let resp = match card.blocked {
                        Some(why) => resp.on_disabled_hover_text(why),
                        None => resp,
                    };
                    if resp.clicked() {
                        out = Some(Choice::Update);
                    }
                    if ui.add(egui::Button::new(tr("보류", "Later")).min_size(size)).on_hover_text(tr("카드를 닫습니다. 제목 표시줄 버전 표시를 눌러 다시 열 수 있습니다", "Close the card. Click the version in the title bar to open it again")).clicked() {
                        out = Some(Choice::Later);
                    }
                    if ui.add(egui::Button::new(tr("건너뛰기", "Skip")).min_size(size)).on_hover_text(tr("이 버전은 다시 알리지 않습니다", "Do not notify about this version again")).clicked() {
                        out = Some(Choice::Skip);
                    }
                });
            });
        });
    });
    out
}
