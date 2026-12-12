//! Windows 防火墙规则检测与提权放行命令（VBAN UDP + Web TCP + WebRTC UDP）。

use std::path::PathBuf;
use std::sync::Arc;

use loopmaster_app_service::{DEFAULT_WEB_PORT, VBAN_SERVICE_PORT};

use crate::background::log_line;
use crate::dto::FirewallCheckResult;
use crate::AppState;

/// VBAN（UDP 6980）入站放行规则名（不含空格，避免 netsh 截断）。
const FW_RULE_VBAN_UDP: &str = "LoopMaster-VBAN-UDP";
/// Web 控制台（TCP）入站放行规则名。
const FW_RULE_WEB_TCP: &str = "LoopMaster-Web-TCP";
/// 历史遗留规则名（含空格被 netsh 截断产物），放行时一并清理。
const FW_RULE_LEGACY: &str = "LoopMaster";
/// 监听媒体（WebRTC）程序级 UDP 放行规则名。
const FW_RULE_WEBRTC_UDP: &str = "LoopMaster-WebRTC-UDP";

struct TempScriptGuard(PathBuf);

impl Drop for TempScriptGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// WebRTC 媒体 UDP 程序级放行命令（纯 netsh 命令，不含 PowerShell 管道，供用户手动复制）。
fn webrtc_udp_rule_command_raw() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!(
        "netsh advfirewall firewall add rule name=\"{FW_RULE_WEBRTC_UDP}\" dir=in action=allow protocol=UDP program=\"{}\" profile=any",
        exe.display()
    ))
}

/// PowerShell 单引号字面量转义（`'` → `''`），防止路径含单引号导致语法错误或命令注入。
fn ps_single_quote_escape(text: &str) -> String {
    text.replace('\'', "''")
}

/// WebRTC 媒体 UDP 程序级放行命令（用于提权 PowerShell 脚本，使用单引号防止 `$`/反引号展开）。
fn webrtc_udp_rule_ps_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let escaped = ps_single_quote_escape(&exe.display().to_string());
    Some(format!(
        "& netsh advfirewall firewall add rule 'name={FW_RULE_WEBRTC_UDP}' 'dir=in' 'action=allow' 'protocol=UDP' 'program={escaped}' 'profile=any' | Out-Null"
    ))
}

/// 抑制子进程控制台窗口闪现（netsh/powershell 是控制台程序，不加会闪黑框）。
fn suppress_child_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
}

/// 查询某条入站放行规则是否存在。
fn firewall_rule_exists(name: &str) -> Option<bool> {
    let mut cmd = std::process::Command::new("netsh");
    cmd.args([
        "advfirewall",
        "firewall",
        "show",
        "rule",
        &format!("name={name}"),
    ]);
    suppress_child_console(&mut cmd);
    let output = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    Some(text.contains(name))
}

/// 构造手动放行命令（纯 CMD/netsh 兼容命令，UAC 不可用或自动放行失败时给用户复制执行）。
fn manual_firewall_commands(web_port: u16) -> String {
    let webrtc = webrtc_udp_rule_command_raw().unwrap_or_default();
    format!(
        "netsh advfirewall firewall add rule name=\"{FW_RULE_VBAN_UDP}\" dir=in action=allow protocol=UDP localport={VBAN_SERVICE_PORT} profile=any remoteip=localsubnet && netsh advfirewall firewall add rule name=\"{FW_RULE_WEB_TCP}\" dir=in action=allow protocol=TCP localport={web_port} profile=any remoteip=localsubnet{}",
        if webrtc.is_empty() {
            String::new()
        } else {
            format!(" && {webrtc}")
        }
    )
}

/// 组装检测结果（引导文案按三条规则各自状态生成）。
fn firewall_result(
    web_port: u16,
    port_available: bool,
    vban_rule_exists: bool,
    web_rule_exists: bool,
    webrtc_rule_exists: bool,
    checked: bool,
) -> FirewallCheckResult {
    let rule_exists = vban_rule_exists && web_rule_exists && webrtc_rule_exists;
    let message = if !checked {
        "当前平台未检查防火墙规则。".to_owned()
    } else if rule_exists && port_available {
        format!(
            "防火墙已放行：UDP {VBAN_SERVICE_PORT}（VBAN）、TCP {web_port}（Web 控制台）与监听媒体（WebRTC UDP）。"
        )
    } else if vban_rule_exists && web_rule_exists && !webrtc_rule_exists {
        format!(
            "VBAN 与 Web 控制台已放行，但网页端监听的 WebRTC UDP 未放行（手机监听会无声）。请点「一键放行」或在管理员终端运行：{}",
            webrtc_udp_rule_command_raw().unwrap_or_default()
        )
    } else if rule_exists {
        format!("防火墙规则已存在，但 UDP {VBAN_SERVICE_PORT} 端口当前被占用。")
    } else {
        let mut missing = Vec::new();
        if !vban_rule_exists {
            missing.push(format!("UDP {VBAN_SERVICE_PORT}（VBAN 音频）"));
        }
        if !web_rule_exists {
            missing.push(format!("TCP {web_port}（Web 控制台）"));
        }
        if !webrtc_rule_exists {
            missing.push("UDP（网页端监听/WebRTC，程序级放行）".to_owned());
        }
        format!(
            "尚未放行：{}。请在管理员终端运行：{}",
            missing.join("、"),
            manual_firewall_commands(web_port)
        )
    };

    FirewallCheckResult {
        port_available,
        rule_exists,
        vban_rule_exists,
        web_rule_exists,
        webrtc_rule_exists,
        checked,
        message,
    }
}

fn current_web_port(state: &AppState) -> u16 {
    let port = state.identity().web_port;
    if port == 0 {
        DEFAULT_WEB_PORT
    } else {
        port
    }
}

/// 检测网络功能所需的 Windows 防火墙放行情况（VBAN UDP + Web TCP + WebRTC UDP）。
#[tauri::command]
pub(crate) fn check_network_firewall(
    state: tauri::State<'_, Arc<AppState>>,
) -> FirewallCheckResult {
    let web_port = current_web_port(&state);
    let port_available =
        state.bridge().is_some() || std::net::UdpSocket::bind("0.0.0.0:6980").is_ok();

    let (vban_rule_exists, web_rule_exists, webrtc_rule_exists, checked) = if cfg!(windows) {
        match (
            firewall_rule_exists(FW_RULE_VBAN_UDP),
            firewall_rule_exists(FW_RULE_WEB_TCP),
            firewall_rule_exists(FW_RULE_WEBRTC_UDP),
        ) {
            (Some(vban), Some(web), Some(webrtc)) => (vban, web, webrtc, true),
            _ => (false, false, false, false),
        }
    } else {
        (false, false, false, false)
    };

    firewall_result(
        web_port,
        port_available,
        vban_rule_exists,
        web_rule_exists,
        webrtc_rule_exists,
        checked,
    )
}

/// 自动放行 VBAN（UDP）、Web 控制台（TCP）与 WebRTC（程序级 UDP）入站防火墙（单次 UAC）。
#[tauri::command]
pub(crate) fn enable_network_firewall(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<FirewallCheckResult, String> {
    let web_port = current_web_port(&state);
    let port_available =
        state.bridge().is_some() || std::net::UdpSocket::bind("0.0.0.0:6980").is_ok();

    let vban_rule_exists = firewall_rule_exists(FW_RULE_VBAN_UDP).unwrap_or(false);
    let web_rule_exists = firewall_rule_exists(FW_RULE_WEB_TCP).unwrap_or(false);
    let webrtc_rule_exists = firewall_rule_exists(FW_RULE_WEBRTC_UDP).unwrap_or(false);
    let legacy_exists = firewall_rule_exists(FW_RULE_LEGACY).unwrap_or(false);
    if vban_rule_exists && web_rule_exists && webrtc_rule_exists && !legacy_exists {
        log_line("enable_network_firewall: 三条规则均已存在且无遗留，跳过提权");
        return Ok(firewall_result(
            web_port,
            port_available,
            true,
            true,
            true,
            true,
        ));
    }

    let mut lines: Vec<String> = Vec::new();
    if legacy_exists {
        log_line("enable_network_firewall: 清理遗留规则 LoopMaster");
        lines.push(format!(
            "netsh advfirewall firewall delete rule name=\"{FW_RULE_LEGACY}\" | Out-Null"
        ));
    }
    if !vban_rule_exists {
        lines.push(format!(
            "netsh advfirewall firewall add rule name=\"{FW_RULE_VBAN_UDP}\" dir=in action=allow protocol=UDP localport={VBAN_SERVICE_PORT} profile=any remoteip=localsubnet | Out-Null"
        ));
    }
    if !web_rule_exists {
        lines.push(format!(
            "netsh advfirewall firewall add rule name=\"{FW_RULE_WEB_TCP}\" dir=in action=allow protocol=TCP localport={web_port} profile=any remoteip=localsubnet | Out-Null"
        ));
    }
    if !webrtc_rule_exists {
        match webrtc_udp_rule_ps_command() {
            Some(cmd) => lines.push(cmd),
            None => {
                log_line("enable_network_firewall: 无法定位当前可执行文件，跳过 WebRTC UDP 规则")
            }
        }
    }
    lines.push("exit $LASTEXITCODE".to_owned());

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let script_path = std::env::temp_dir().join(format!(
        "loopmaster-firewall-allow-{}-{stamp}.ps1",
        std::process::id()
    ));
    let _script_guard = TempScriptGuard(script_path.clone());
    std::fs::write(&script_path, lines.join("\r\n"))
        .map_err(|e| format!("写入放行脚本失败: {e}"))?;
    let escaped_script = ps_single_quote_escape(&script_path.display().to_string());
    let command = format!(
        "$p = Start-Process -FilePath 'powershell' -ArgumentList '-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File','{escaped_script}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode"
    );
    log_line(&format!(
        "enable_network_firewall: 提权放行（vban={vban_rule_exists} web={web_rule_exists} legacy={legacy_exists}）"
    ));
    let mut cmd = std::process::Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &command]);
    suppress_child_console(&mut cmd);
    let status = cmd.status().map_err(|e| format!("触发放行失败: {e}"))?;

    if !status.success() {
        return Err(format!(
            "未获得管理员授权或 netsh 执行失败，防火墙未放行。可在管理员终端手动执行：{}",
            manual_firewall_commands(web_port)
        ));
    }

    let vban_rule_exists = firewall_rule_exists(FW_RULE_VBAN_UDP).unwrap_or(false);
    let web_rule_exists = firewall_rule_exists(FW_RULE_WEB_TCP).unwrap_or(false);
    let webrtc_rule_exists = firewall_rule_exists(FW_RULE_WEBRTC_UDP).unwrap_or(false);
    if !vban_rule_exists || !web_rule_exists || !webrtc_rule_exists {
        let mut missing = Vec::new();
        if !vban_rule_exists {
            missing.push(format!("UDP {VBAN_SERVICE_PORT}（{FW_RULE_VBAN_UDP}）"));
        }
        if !web_rule_exists {
            missing.push(format!("TCP {web_port}（{FW_RULE_WEB_TCP}）"));
        }
        if !webrtc_rule_exists {
            missing.push(format!("UDP（{FW_RULE_WEBRTC_UDP}）"));
        }
        return Err(format!(
            "防火墙规则校验失败，仍缺少：{}。请手动执行：{}",
            missing.join("、"),
            manual_firewall_commands(web_port)
        ));
    }

    log_line("enable_network_firewall: 三条规则均已放行");
    Ok(firewall_result(
        web_port,
        port_available,
        vban_rule_exists,
        web_rule_exists,
        webrtc_rule_exists,
        true,
    ))
}
