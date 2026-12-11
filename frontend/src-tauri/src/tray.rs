//! 系统托盘图标与右键菜单（显示 / 隐藏 / 退出）。

use std::sync::Arc;

use tauri::menu::{Menu, MenuItem};
use tauri::path::BaseDirectory;
use tauri::tray::TrayIconBuilder;
use tauri::Manager;

use crate::background::shutdown_app_resources;
use crate::AppState;

/// 创建系统托盘图标和右键菜单，实现应用常驻后台。
pub(crate) fn setup_tray(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let show_i = MenuItem::with_id(app, "show", "显示 LoopMaster", true, None::<&str>)?;
    let hide_i = MenuItem::with_id(app, "hide", "隐藏窗口", true, None::<&str>)?;
    let quit_i = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_i, &hide_i, &quit_i])?;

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

    TrayIconBuilder::new()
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
