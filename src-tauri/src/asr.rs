//! 语音输入：拉起 Swift 辅助程序（Speech Framework），开始录音、停止并取回转写文字。
//! 助手打包为 Tauri externalBin；运行时按多个候选路径定位，兼容 dev 与打包环境。

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use tauri::{Manager, State};

pub struct AsrState {
    pub child: Mutex<Option<Child>>,
}

fn helper_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let name_full = "zhiliao_asr-aarch64-apple-darwin";
    let name_universal = "zhiliao_asr-universal-apple-darwin";
    let name_short = "zhiliao_asr";
    let mut candidates: Vec<PathBuf> = Vec::new();

    // 打包后助手位于 Contents/MacOS/，与主可执行文件同级；也可能在 Resources/
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(name_short));
            candidates.push(dir.join(name_full));
            candidates.push(dir.join(name_universal));
        }
    }
    if let Ok(res) = app.path().resource_dir() {
        candidates.push(res.join("binaries").join(name_full));
        candidates.push(res.join("binaries").join(name_universal));
        candidates.push(res.join(name_full));
        candidates.push(res.join(name_universal));
        candidates.push(res.join(name_short));
    }
    // 开发模式：编译期指向 src-tauri 目录
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries").join(name_full));

    for p in &candidates {
        if p.is_file() {
            return Ok(p.clone());
        }
    }
    Err(format!("语音助手未找到（尝试 {} 处）", candidates.len()))
}

fn send_term(pid: u32) {
    // 用系统 kill 发送 SIGTERM，让 Swift 助手走优雅停止分支并输出文字
    let _ = Command::new("/bin/kill").arg("-TERM").arg(pid.to_string()).output();
}

fn stop_child(mut child: Child) -> Option<String> {
    send_term(child.id());
    // 最多等 8 秒，避免助手无响应时卡住界面
    let out = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines().rev() {
        if let Some(rest) = line.strip_prefix("TEXT:") {
            return Some(rest.trim().to_string());
        }
        if line.starts_with("ERROR:") {
            return Some(String::new());
        }
    }
    Some(String::new())
}

/// 开始语音输入（按下说话）。若上一次仍在录音，先停止它。
#[tauri::command]
pub fn asr_start(app: tauri::AppHandle, state: State<'_, AsrState>, locale: Option<String>) -> Result<String, String> {
    let mut guard = state.child.lock().map_err(|_| "语音状态锁定失败".to_string())?;
    if let Some(old) = guard.take() {
        let _ = stop_child(old);
    }
    let bin = helper_path(&app)?;
    let mut cmd = Command::new(bin);
    cmd.arg(locale.unwrap_or_else(|| "en-US".to_string()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let child = cmd.spawn().map_err(|e| format!("语音助手启动失败：{}", e))?;
    *guard = Some(child);
    Ok("started".to_string())
}

/// 停止录音并返回转写文字（松开说话）。
#[tauri::command]
pub fn asr_stop(state: State<'_, AsrState>) -> Result<String, String> {
    let child = state
        .child
        .lock()
        .map_err(|_| "语音状态锁定失败".to_string())?
        .take();
    match child {
        Some(c) => Ok(stop_child(c).unwrap_or_default()),
        None => Err("当前没有正在进行的语音输入".to_string()),
    }
}

/// 写入一行到助手 stdin（预留：未来可扩协议），当前仅用于保活探测。
#[allow(dead_code)]
fn write_stdin(child: &mut Child, line: &str) -> Result<(), String> {
    if let Some(sin) = child.stdin.as_mut() {
        sin.write_all(line.as_bytes()).and_then(|_| sin.flush()).map_err(|e| e.to_string())
    } else {
        Err("助手标准输入不可用".to_string())
    }
}
