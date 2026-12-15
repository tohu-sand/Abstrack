#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod annotate;
mod api;
mod ask;
mod bitmaps;
mod checks;
mod clock;
mod comments;
mod document;
mod edit;
mod engine;
mod host;
mod marked;
mod memory;
mod menu;
mod open;
mod placement;
mod recovery;
mod restore;
mod save;
mod selection;
mod settings;
mod state;
mod texts;
mod ui;
mod unsaved;
mod watch;

use engine::EngineHandle;
use gpui::{App, AppContext, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use host::AppHandle;
use settings::Settings;
use state::{AppState, lock, refresh_menu, status};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use ui::workspace::Workspace;

/// The folder name the settings and the copies kept against a crash live under.
const IDENTIFIER: &str = "app.abstrack.desktop";

/// Where settings are kept, and where data that stays on this machine is.
fn data_dirs() -> (Option<PathBuf>, Option<PathBuf>) {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        (var("APPDATA").map(|d| d.join(IDENTIFIER)), var("LOCALAPPDATA").map(|d| d.join(IDENTIFIER)))
    } else if cfg!(target_os = "macos") {
        let dir = var("HOME").map(|d| d.join("Library/Application Support").join(IDENTIFIER));
        (dir.clone(), dir)
    } else {
        let home = var("HOME");
        let config = var("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|d| d.join(".config")));
        let data = var("XDG_DATA_HOME").or_else(|| home.as_ref().map(|d| d.join(".local/share")));
        (config.map(|d| d.join(IDENTIFIER)), data.map(|d| d.join(IDENTIFIER)))
    }
}

pub fn first_pdf(paths: &[PathBuf]) -> Option<&PathBuf> {
    paths
        .iter()
        .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")))
}

fn main() {
    // With DirectComposition the system does not draw a menu bar on the window.
    // SAFETY: no other thread has been started yet.
    #[cfg(windows)]
    unsafe {
        std::env::set_var("GPUI_DISABLE_DIRECT_COMPOSITION", "1");
    }
    let (config_dir, data_dir) = data_dirs();
    let settings_path = config_dir.map(|d| d.join("settings.json"));
    let (settings, problem) = match &settings_path {
        Some(path) => Settings::load(path),
        None => (Settings::default(), Some("設定の保存場所が分かりません。設定は保存されません。".to_string())),
    };
    let (app, events) = AppHandle::new(AppState {
        document: Mutex::new(None),
        comments: Mutex::new(None),
        places: Mutex::new(Default::default()),
        generation: AtomicU64::new(0),
        engine: EngineHandle::start(engine::library_dir()),
        settings: Mutex::new(settings),
        menu: Mutex::new(None),
        settings_path,
        last_status: Mutex::new(None),
    });
    let recovery_dir = data_dir.map(|d| d.join("recovery"));
    if recovery_dir.is_none() {
        status(&app, "復元用データの保存場所が分かりません。異常終了すると、保存していない変更は戻せません。", true);
    }
    app.start_recovery(recovery::Recovery::start(&app, recovery_dir));
    watch::start(&app);
    // The window takes a while to come up: the document is read and its
    // first page drawn meanwhile.
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    match first_pdf(&args) {
        Some(path) => {
            let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
            open::open_path(&app, &path);
        }
        None => refresh_menu(&app),
    }
    if let Some(problem) = problem {
        status(&app, problem, true);
    }

    let handle = app.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        ui::field::bind_keys(cx);
        let open = lock(&handle.state::<AppState>().document).clone();
        let title = open.map_or_else(|| "Abstrack".to_string(), |doc| state::window_title(&doc.file_name(), doc.edit().is_dirty()));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(None, size(px(1200.0), px(820.0)), cx))),
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
            window_min_size: Some(size(px(640.0), px(400.0))),
            // Shown once it is where it was last, so that it does not jump.
            show: false,
            ..Default::default()
        };
        let app = handle.clone();
        let opened = cx.open_window(options, move |window, cx| cx.new(|cx| Workspace::new(app, events, window, cx)));
        cx.spawn(async move |cx| match opened.await {
            Ok(window) => {
                let _ = window.update(cx, |workspace, window, cx| workspace.show_window(window, cx));
            }
            Err(e) => {
                eprintln!("cannot open the window: {e}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    // Every way out asked before giving changes up, so the copy kept against
    // a crash is no longer needed.
    app.state::<recovery::Recovery>().finish();
}
