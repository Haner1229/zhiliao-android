//! Android 发音桥接。
//!
//! Tauri 在 Android 上把 bundle resources 解包为 asset:// URI，WebView 可直接
//! 用 <audio> 播放；TTS 走 WebView 的 speechSynthesis（系统 TTS，无需麦克风权限）。
//! 本模块把播放意图作为事件发给前端，由 App.tsx 的监听器执行实际播放。
//! 这样 Rust 侧不依赖 macOS 的 afplay/say，也不需要额外 Kotlin 插件即可工作。

use serde_json::json;
use tauri::{AppHandle, Emitter};

/// 播放预置音频：把 asset:// URL 与语速发给前端。
pub fn play_audio(app: &AppHandle, path: &str, rate: f64) -> Result<String, String> {
    let url = crate::platform::to_asset_url(&std::path::PathBuf::from(path));
    app.emit("zhiliao-speak", json!({ "kind": "audio", "url": url, "rate": rate }))
        .map_err(|e| format!("播放事件发送失败：{}", e))?;
    Ok("playing".to_string())
}

/// TTS 兜底：把文本与语速发给前端，由 speechSynthesis 朗读。
pub fn play_tts(app: &AppHandle, text: &str, rate: f64) -> Result<String, String> {
    app.emit("zhiliao-speak", json!({ "kind": "tts", "text": text, "rate": rate }))
        .map_err(|e| format!("朗读事件发送失败：{}", e))?;
    Ok("tts".to_string())
}
