//! 后台工作线程与进程退出资源清理（进程重绑、监听抽头 pump、状态 revision 推送、日志）。

use std::sync::Arc;

use loopmaster_app_service::{EngineCommand, ProcessRepository, RouteEdit};
use loopmaster_audio_core::{SourceId, SourceKind};
use tauri::Emitter;

use crate::network::stop_network_bridge;
use crate::{persist_config, AppState};

/// 日志文件路径（`%LOCALAPPDATA%\com.loopmaster.app\loopmaster.log`）。
fn log_file_path() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|dir| {
        std::path::PathBuf::from(dir)
            .join("com.loopmaster.app")
            .join("loopmaster.log")
    })
}

/// 追加一行诊断日志到日志文件（同步、容错，失败静默）。
///
/// Windows GUI release 构建中 `eprintln!` 不可见，诊断日志统一写文件，方便排查。
pub(crate) fn log_line(message: &str) {
    let Some(path) = log_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let line = format!(
        "[{}] {message}\n",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::io::Write;
        let _ = file.write_all(line.as_bytes());
    }
    eprintln!("[loopmaster] {message}");
}

/// 进程声源自动重连：定期枚举当前音频进程，对失效的 ProcessLoopback
/// 声源按可执行路径重新匹配未被占用的新 PID，更新编辑图并持久化，向前端 emit `process-restored`。
pub(crate) fn spawn_process_watcher(app: tauri::AppHandle, state: Arc<AppState>) {
    std::thread::Builder::new()
        .name("loopmaster-process-watcher".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let processes =
                match ProcessRepository::new().and_then(|repo| repo.list_audio_processes()) {
                    Ok(list) => list,
                    Err(_) => continue,
                };
            let mut restored_events: Vec<(String, u32)> = Vec::new();
            {
                let _op = state.route_operation();
                let mut used_pids: std::collections::HashSet<u32> =
                    std::collections::HashSet::new();
                let stale: Vec<(SourceId, String, u32)> = {
                    let editor = state.editor();
                    let mut stale_list = Vec::new();
                    for s in &editor.draft().sources {
                        if s.kind != SourceKind::ProcessLoopback {
                            continue;
                        }
                        let Some(pid) = s.process_id else {
                            continue;
                        };
                        let alive = processes.iter().any(|p| p.pid == pid);
                        if alive {
                            used_pids.insert(pid);
                        } else if let Some(path) = s.executable_path.clone() {
                            stale_list.push((s.id.clone(), path, pid));
                        }
                    }
                    stale_list
                };
                for (source_id, path, old_pid) in stale {
                    let new_pid = processes
                        .iter()
                        .find(|p| {
                            p.executable_path.as_deref() == Some(path.as_str())
                                && p.pid != old_pid
                                && !used_pids.contains(&p.pid)
                        })
                        .map(|p| p.pid);
                    let Some(new_pid) = new_pid else {
                        continue;
                    };
                    let applied = {
                        state.editor().apply(RouteEdit::SetSourceProcessId {
                            source_id: source_id.clone(),
                            process_id: Some(new_pid),
                        })
                    };
                    if applied.is_err() {
                        continue;
                    }
                    used_pids.insert(new_pid);
                    state.bump();
                    let _ = persist_config(&state);
                    restored_events.push((source_id.0, new_pid));
                }
            }
            for (source_id, new_pid) in restored_events {
                let _ = app.emit(
                    "process-restored",
                    serde_json::json!({
                        "source_id": source_id,
                        "process_id": new_pid,
                    }),
                );
            }
        })
        .expect("创建进程监控线程失败");
}

/// 6.3 监听抽头 pump：随引擎 session 重建把 MonitorTap 句柄写入 StateHub；引擎停止时清空。
pub(crate) fn spawn_monitor_tap_pump(state: Arc<AppState>) {
    std::thread::Builder::new()
        .name("loopmaster-monitor-tap-pump".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let (polled, running) = {
                let engine = state.engine();
                let Some(engine) = engine.as_ref() else {
                    continue;
                };
                (engine.poll_monitor_tap_handles(), engine.status().running)
            };
            if let Some(handles) = polled {
                let count = handles.taps.len();
                state.set_monitor_taps(handles.taps);
                log_line(&format!("monitor-tap: 已注册 {count} 条 bus 监听抽头"));
            } else if !running {
                state.clear_monitor_taps();
            }
        })
        .expect("创建监听抽头 pump 线程失败");
}

/// 权威状态 revision 订阅：把远程 Web 控制台等外部状态变更实时推送给桌面前端。
pub(crate) fn spawn_revision_forwarder(app: tauri::AppHandle, state: &AppState) {
    let mut rev_rx = state.subscribe();
    tauri::async_runtime::spawn(async move {
        while rev_rx.changed().await.is_ok() {
            let revision = *rev_rx.borrow_and_update();
            let _ = app.emit(
                "state-revision-changed",
                serde_json::json!({ "revision": revision }),
            );
        }
    });
}

/// 进程退出前有序释放运行时资源：停止音频引擎、VBAN 桥接、内嵌 Web 控制台与 mDNS。
pub(crate) fn shutdown_app_resources(state: &AppState) {
    log_line("shutdown: 开始有序释放引擎与网络资源");
    state.clear_monitor_taps();
    if let Some(engine) = state.take_engine() {
        let _ = engine.command(EngineCommand::Stop);
        drop(engine);
    }
    let _ = state.restore_local_output_mute();
    stop_network_bridge(state);
    if let Some(web) = state.web().take() {
        web.shutdown();
    }
    let advertiser = {
        let mut slot = state.discovery();
        slot.as_mut().and_then(|d| d.take_advertiser())
    };
    drop(advertiser);
    let _ = state.discovery().take();
    log_line("shutdown: 资源释放完成");
}
