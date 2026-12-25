//! DiskCleaner — 빌드 산출물·캐시·임시 파일·큰 파일을 찾아 디스크 공간을 되찾는다.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod clean;
mod dupes;
#[cfg(test)]
mod fuzz;
mod gitgc;
mod groups;
mod health;
mod i18n;
mod pool;
mod rules;
mod scan;
mod sizes;
mod update;
mod user_rules;

use eframe::egui;

fn main() -> eframe::Result {
    // `DiskCleaner --scan <폴더>` — 화면 없이 검사만 하고 후보를 탭으로 나눠 찍는다. 아무것도 지우지 않는다.
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--scan" {
        print_scan(&args[2]);
        return Ok(());
    }

    // `DiskCleaner --dupes-list <폴더>` — 화면 없이 중복 파일 그룹만 찍는다. 아무것도 지우지 않는다.
    if args.len() >= 3 && args[1] == "--dupes-list" {
        let groups = dupes::find(std::path::Path::new(&args[2]), 1 << 20, &dupes::Exclude::parse(dupes::DEFAULT_EXCLUDE), &dupes::Shared::default());
        for g in &groups {
            println!("{}\t{}", app::format_size(g.size), g.files.len());
            for f in &g.files {
                println!("\t{}", f.path.display());
            }
        }
        let wasted: u64 = groups.iter().map(|g| g.wasted()).sum();
        println!("중복 {}그룹, 줄일 수 있는 공간 {}", groups.len(), app::format_size(wasted));
        return Ok(());
    }
    // `DiskCleaner --dupes <폴더>` — 중복 파일 탭을 열고 바로 찾는다.
    let mut args = args;
    if args.len() >= 3 && args[1] == "--dupes" {
        std::env::set_var("DISKCLEANER_DUPES", "1");
        args.remove(1);
    }

    // 지난번 창의 위치 · 크기를 되살린다.
    let saved = app::saved_window();
    let size = saved.map_or([1120.0, 720.0], |(_, size, _)| size);
    let mut viewport = egui::ViewportBuilder::default().with_inner_size(size);
    if let Some((Some(at), _, _)) = saved {
        viewport = viewport.with_position(at);
    }
    if let Some((_, _, true)) = saved {
        viewport = viewport.with_maximized(true);
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_icon(egui::IconData { rgba: app::ICON_RGBA.to_vec(), width: 64, height: 64 })
            .with_title("DiskCleaner")
            .with_min_inner_size([900.0, 560.0])
            // Windows 에서는 캡션바를 직접 그린다(제품 이름 · 테마 · 언어 단추를 거기 둔다).
            .with_decorations(!cfg!(windows))
            // 모서리를 둥글게 그리려면 창이 투명해야 한다.
            .with_transparent(cfg!(windows)),
        ..Default::default()
    };
    eframe::run_native(
        "DiskCleaner",
        options,
        Box::new(move |cc| {
            install_korean_font(&cc.egui_ctx);
            // `DiskCleaner <폴더>` 는 그 폴더를 바로 검사하고, `DiskCleaner --sizes <폴더>` 는 폴더 용량 그래프를 연다.
            let sizes = args.get(1).map(String::as_str) == Some("--sizes");
            let start = if sizes { args.get(2) } else { args.get(1) };
            Ok(Box::new(app::App::new(start.cloned(), sizes)))
        }),
    )
}

/// egui 기본 글꼴에는 한글이 없다 — 운영체제의 한글 글꼴을 읽어 맨 앞에 둔다.
fn install_korean_font(ctx: &egui::Context) {
    let candidates: Vec<std::path::PathBuf> = if cfg!(windows) {
        let win = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        ["malgun.ttf", "gulim.ttc"].iter().map(|f| std::path::Path::new(&win).join("Fonts").join(f)).collect()
    } else {
        [
            "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
        ]
        .iter()
        .map(Into::into)
        .collect()
    };
    let Some(bytes) = candidates.iter().find_map(|p| std::fs::read(p).ok()) else { return };

    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("korean".to_owned(), egui::FontData::from_owned(bytes));
    fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "korean".to_owned());
    fonts.families.entry(egui::FontFamily::Monospace).or_default().push("korean".to_owned());
    ctx.set_fonts(fonts);
}

fn print_scan(root: &str) {
    let shared = scan::start(root.into(), 500 << 20, 24);
    let items = loop {
        if let Some(items) = shared.result.lock().unwrap().take() {
            break items;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    for it in &items {
        println!(
            "{}\t{}\t{}\t{}\t{}",
            rules::KIND_TITLES[it.kind as usize],
            app::format_size(it.size),
            if it.locked { "잠김" } else if it.recommended { "추천" } else { "-" },
            it.path.display(),
            it.note
        );
    }
    let total: u64 = items.iter().map(|i| i.size).sum();
    println!("후보 {}개, {}", items.len(), app::format_size(total));
}
