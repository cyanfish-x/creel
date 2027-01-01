use crate::{config::LocalConfigStore, Shared};
use std::sync::Mutex;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager,
};

#[derive(Clone, Copy, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Busy,
    Always,
    Exit,
}
#[derive(Default, Clone, Copy)]
struct Preferences {
    mode: Mode,
    english: bool,
}
struct Tray {
    prefs: Mutex<Preferences>,
    count: MenuItem<tauri::Wry>,
    open: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}
fn running(app: &AppHandle) -> usize {
    let mut active: std::collections::HashSet<String> = app
        .state::<Shared>()
        .lock()
        .unwrap()
        .sessions
        .iter()
        .filter(|(_, s)| s.busy)
        .map(|((_, _, chat), _)| chat.clone())
        .collect();
    if let Some(mgr) = app.try_state::<crate::runtime::RuntimeManager>() {
        active.extend(mgr.active_work_session_ids());
    }
    active.len()
}
pub fn refresh(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || refresh_menu(&handle));
}

fn refresh_menu(app: &AppHandle) {
    let Some(t) = app.try_state::<Tray>() else {
        return;
    };
    let en = t.prefs.lock().unwrap().english;
    let _ = t
        .open
        .set_text(if en { "Open Creel" } else { "打开 Creel" });
    let _ = t
        .quit
        .set_text(if en { "Quit Creel" } else { "退出 Creel" });
    let n = running(app);
    let label = if en {
        format!("Running tasks: {n}")
    } else {
        format!("运行中任务：{n}")
    };
    let _ = t.count.set_text(&label);
    if let Some(icon) = app.tray_by_id("creel") {
        let _ = icon.set_tooltip(Some(format!("Creel · {label}")));
    }
}
#[tauri::command]
pub async fn tray_preferences(app: AppHandle, mode: Mode, english: bool) -> Result<(), String> {
    if let Some(t) = app.try_state::<Tray>() {
        *t.prefs.lock().unwrap() = Preferences { mode, english };
        refresh(&app);
    }
    app.state::<LocalConfigStore>()
        .cache_close_mode(match mode {
            Mode::Busy => "busy",
            Mode::Exit => "exit",
            Mode::Always => "always",
        })
}
pub fn restore(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
fn cached_mode(mode: Option<&str>) -> Mode {
    match mode {
        Some("always") => Mode::Always,
        Some("exit") => Mode::Exit,
        _ => Mode::Busy,
    }
}

fn hide(mode: Mode, n: usize) -> bool {
    matches!(mode, Mode::Always) || matches!(mode, Mode::Busy) && n > 0
}
fn quit(app: &AppHandle, n: usize, en: bool) {
    if n > 0 {
        restore(app);
        let message = if en {
            format!("Quitting may interrupt {n} running task(s). Quit Creel?")
        } else {
            format!("仍有 {n} 个任务正在执行，退出可能中断任务。确定退出 Creel？")
        };
        if rfd::MessageDialog::new()
            .set_title("Creel")
            .set_description(message)
            .set_buttons(rfd::MessageButtons::YesNo)
            .set_level(rfd::MessageLevel::Warning)
            .show()
            != rfd::MessageDialogResult::Yes
        {
            return;
        }
    }
    app.exit(0);
}
pub fn install(app: &AppHandle, window: &tauri::WebviewWindow) -> tauri::Result<()> {
    let count = MenuItem::new(app, "运行中任务：0", false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "打开 Creel", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出 Creel", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&count, &open, &quit_item])?;
    let cached = app.state::<LocalConfigStore>().close_mode();
    let mode = cached_mode(cached.as_deref());
    app.manage(Tray {
        prefs: Mutex::new(Preferences {
            mode,
            english: false,
        }),
        count,
        open,
        quit: quit_item,
    });
    TrayIconBuilder::with_id("creel")
        .icon(app.default_window_icon().unwrap().clone())
        .tooltip("Creel")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|icon, e| {
            if matches!(
                e,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                restore(icon.app_handle())
            }
        })
        .on_menu_event(|app, e| match e.id.as_ref() {
            "open" => restore(app),
            "quit" => {
                let en = app.state::<Tray>().prefs.lock().unwrap().english;
                quit(app, running(app), en)
            }
            _ => (),
        })
        .build(app)?;
    let a = app.clone();
    window.on_window_event(move |e| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = e {
            api.prevent_close();
            let p = *a.state::<Tray>().prefs.lock().unwrap();
            let n = running(&a);
            if hide(p.mode, n)
                && a.get_webview_window("main")
                    .is_some_and(|w| w.hide().is_ok())
            {
                return;
            }
            quit(&a, n, p.english);
        }
    });
    Ok(())
}
#[tauri::command]
pub fn window_foreground(app: AppHandle) -> bool {
    app.get_webview_window("main").is_some_and(|w| {
        w.is_visible().unwrap_or(false)
            && !w.is_minimized().unwrap_or(true)
            && w.is_focused().unwrap_or(false)
    })
}

#[tauri::command]
pub async fn task_notification(
    app: AppHandle,
    chat: String,
    message: String,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        if window_foreground(app.clone()) {
            return Ok(());
        }
        let id = app.config().identifier.clone();
        tauri_winrt_notification::Toast::new(&id)
            .title("Creel")
            .text1(&message)
            .on_activated(move |_| {
                let _ = app.emit_to("main", "tray-select", &chat);
                restore(&app);
                Ok(())
            })
            .show()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
#[test]
fn close_policy() {
    for n in [0, 1, 3] {
        assert_eq!(hide(Mode::default(), n), n > 0);
        assert!(hide(Mode::Always, n));
        assert!(!hide(Mode::Exit, n));
    }
}

#[test]
fn close_policy_before_webview_loads() {
    let dir = tempfile::tempdir().unwrap();
    for value in ["always", "exit", "busy", "unknown"] {
        let store = LocalConfigStore::with_dir(dir.path().to_owned());
        store.cache_close_mode(value).unwrap();
        let saved = LocalConfigStore::with_dir(dir.path().to_owned()).snapshot();
        let mode = cached_mode(saved.close_mode.as_deref());
        assert_eq!(hide(mode, 0), value == "always");
        assert_eq!(hide(mode, 1), value != "exit");
    }
}
