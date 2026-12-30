//! 系统托盘图标与右键菜单（显示 / 隐藏 / 退出）。

use std::sync::Arc;

use tauri::menu::{Menu, MenuItem};
use tauri::path::BaseDirectory;
use tauri::tray::TrayIconBuilder;
use tauri::Manager;

use crate::background::shutdown_app_resources;
use crate::AppState;

const TRAY_ID: &str = "main-tray";

#[cfg(windows)]
fn system_ui_locale() -> &'static str {
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: Win32 GetUserDefaultUILanguage 无参数、无副作用，仅返回当前用户 UI LANGID。
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    match lang_id & 0x03FF {
        0x04 => "zh-CN",
        0x11 => "ja",
        _ => "en",
    }
}

#[cfg(not(windows))]
fn system_ui_locale() -> &'static str {
    "en"
}

fn resolve_tray_locale(language_pref: &str) -> &'static str {
    match language_pref {
        "zh-CN" => "zh-CN",
        "en" => "en",
        "ja" => "ja",
        _ => system_ui_locale(),
    }
}

fn build_tray_menu<R: tauri::Runtime>(
    app: &impl tauri::Manager<R>,
    language_pref: &str,
) -> Result<Menu<R>, tauri::Error> {
    let (show_label, hide_label, quit_label) = match resolve_tray_locale(language_pref) {
        "zh-CN" => ("显示 LoopMaster", "隐藏窗口", "退出"),
        "ja" => ("LoopMaster を表示", "ウィンドウを隠す", "終了"),
        _ => ("Show LoopMaster", "Hide Window", "Quit"),
    };
    let show_i = MenuItem::with_id(app, "show", show_label, true, None::<&str>)?;
    let hide_i = MenuItem::with_id(app, "hide", hide_label, true, None::<&str>)?;
    let quit_i = MenuItem::with_id(app, "quit", quit_label, true, None::<&str>)?;
    Menu::with_items(app, &[&show_i, &hide_i, &quit_i])
}

/// 切换界面语言后即时刷新系统托盘右键菜单文案。
pub(crate) fn update_tray_language(app: &tauri::AppHandle, language_pref: &str) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(menu) = build_tray_menu(app, language_pref) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

/// 创建系统托盘图标和右键菜单，实现应用常驻后台。
pub(crate) fn setup_tray(
    app: &mut tauri::App,
    language_pref: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let menu = build_tray_menu(app, language_pref)?;

    // 托盘图标的候选加载路径（按优先级尝试），覆盖 dev 与各种打包布局。
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(p) = app
        .path()
        .resolve("icons/tray-icon.png", BaseDirectory::Resource)
    {
        candidates.push(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("icons/tray-icon.png"));
            candidates.push(dir.join("resources/icons/tray-icon.png"));
        }
    }
    candidates.push(std::path::PathBuf::from("icons/tray-icon.png"));

    let icon = candidates
        .iter()
        .find_map(|p| tauri::image::Image::from_path(p).ok())
        .ok_or_else(|| "所有候选路径均无法加载托盘图标".to_string())?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("LoopMaster")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
            "hide" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }
            "quit" => {
                let app_handle = app.clone();
                let shutdown_state = app.state::<Arc<AppState>>().inner().clone();
                // 后台有序释放引擎、桥接、Web 服务与 mDNS，完成后再退出进程。
                if std::thread::Builder::new()
                    .name("loopmaster-graceful-quit".into())
                    .spawn(move || {
                        shutdown_app_resources(&shutdown_state);
                        app_handle.exit(0);
                    })
                    .is_err()
                {
                    shutdown_app_resources(&app.state::<Arc<AppState>>());
                    app.exit(0);
                }
            }
            _ => {}
        })
        .build(app)?;

    Ok(())
}
