//! 平台适配：资源路径解析与首启关键资源落地。
//!
//! 桌面版：bundle resources 在真实文件系统（resource_dir），直接读取。
//! Android：bundle resources 存在 APK assets 中，路径为 asset://localhost/ URI，
//!          std::fs / ATTACH DATABASE 无法直接使用。因此首启时把
//!          content_pack.db 与 vocab_seed.tsv 通过 tauri-plugin-fs 读出来，
//!          写入应用私有目录（真实文件系统），后续统一从私有目录读取。
//!          音频/图片则保留 asset:// URI，直接交给 WebView 加载。

use std::path::PathBuf;
use tauri::{Manager, path::BaseDirectory};

/// 应用私有目录（真实文件系统，可读写）
pub fn asset_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// 解析 bundle 资源路径：桌面返回真实路径，Android 返回 asset://localhost/ URI。
fn resolve_resource(app: &tauri::AppHandle, name: &str) -> Option<PathBuf> {
    app.path().resolve(name, BaseDirectory::Resource).ok()
}

/// 把关键资源从 bundle 落地到应用私有目录（Android 必需）。
/// 用 fs 插件读取 asset:// 内容，再用 std::fs 写入真实路径。
pub fn ensure_bundled_assets(app: &tauri::AppHandle) -> Result<bool, String> {
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_fs::FsExt;
        let dest = asset_root(app)?;
        let mut copied = false;
        for name in ["content_pack.db", "vocab_seed.tsv"] {
            let dst = dest.join(name);
            if dst.exists() { continue; }
            let src = match resolve_resource(app, name) {
                Some(p) => p,
                None => { eprintln!("[zhiliao] resource missing: {}", name); continue; }
            };
            // Android 上 src 是 asset://localhost/... URI，需用 fs 插件读取
            let bytes = app.fs().read(&src).map_err(|e| format!("读取资源 {} 失败：{}", name, e))?;
            std::fs::write(&dst, bytes).map_err(|e| format!("写入资源 {} 失败：{}", name, e))?;
            copied = true;
            eprintln!("[zhiliao] bundled {} -> {:?}", name, dst);
        }
        return Ok(copied);
    }

    #[cfg(not(target_os = "android"))]
    {
        // 桌面版资源已是真实路径，无需复制。
        let _ = app;
        Ok(false)
    }
}

/// 内容包实际路径：优先私有目录（Android 已落地），回退 bundle 资源目录（桌面）。
pub fn content_pack_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    let private = asset_root(app).ok()?.join("content_pack.db");
    if private.exists() { return Some(private); }
    let bundled = resolve_resource(app, "content_pack.db")?;
    if bundled.exists() { Some(bundled) } else { None }
}

/// 词种子实际路径，规则同 content_pack_path。
pub fn seed_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    let private = asset_root(app).ok()?.join("vocab_seed.tsv");
    if private.exists() { return Some(private); }
    let bundled = resolve_resource(app, "vocab_seed.tsv")?;
    if bundled.exists() { Some(bundled) } else { None }
}

/// 媒体文件 URL：Android 返回 asset:// URI 供 WebView 直接加载；桌面返回真实路径。
/// 返回类型是前端可直接使用 convertFileSrc 的路径或 asset URL。
pub fn media_path(app: &tauri::AppHandle, sub: &str, file_name: &str) -> Option<PathBuf> {
    let rel = format!("{}/{}", sub, file_name);
    resolve_resource(app, &rel)
}

/// 把路径转成前端 asset:// URL（Tauri assetProtocol）。
pub fn to_asset_url(path: &PathBuf) -> String {
    let p = path.to_string_lossy().replace('\\', "/");
    // Android 上 resolve_resource 已返回 asset://localhost/... URI，直接透传
    if p.starts_with("asset://") {
        return p;
    }
    let normalized = if p.starts_with('/') { p } else { format!("/{}", p) };
    format!("asset://localhost{}", normalized)
}
