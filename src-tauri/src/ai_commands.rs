//! AI 库的 Tauri 命令包装层。
//! 并发约定（v0.1.1）：
//! 1) Tauri 同步命令在主线程执行，含网络请求的命令必须声明为 async；
//! 2) blocking reqwest 调用通过 spawn_blocking 丢进线程池，绝不占用 UI 主线程；
//! 3) DB 连接只用于短时读写快照/日志，网络期间不持锁。
use crate::ai_router::{self, ProviderView};
use crate::commands::Db;
use tauri::State;

#[derive(serde::Deserialize)]
pub struct ProviderPayload {
    pub preset: String,
    pub name: String,
    pub url: String,
    pub key: String,
    pub model: String,
    pub capabilities: Vec<String>,
    pub priority: i32,
    pub set_active: Option<bool>,
}

#[tauri::command]
pub fn ai_list_providers(db: State<'_, Db>) -> Result<Vec<ProviderView>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    ai_router::list_providers(&conn)
}

#[tauri::command]
pub fn ai_presets() -> Vec<serde_json::Value> {
    ai_router::PRESETS.iter().map(|(id, name, url, model)| {
        serde_json::json!({"id":id,"name":name,"url":url,"model":model})
    }).collect()
}

#[tauri::command]
pub fn ai_add_provider(payload: ProviderPayload, db: State<'_, Db>) -> Result<ProviderView, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    ai_router::add_provider(&conn, &payload.preset, &payload.name, &payload.url, &payload.key,
        &payload.model, payload.capabilities.clone(), payload.priority, payload.set_active.unwrap_or(false))
}

#[tauri::command]
pub fn ai_update_provider(id: String, payload: ProviderPayload, db: State<'_, Db>) -> Result<ProviderView, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    ai_router::update_provider(&conn, &id, &payload.name, &payload.url, &payload.key,
        &payload.model, payload.capabilities.clone(), payload.priority)
}

#[tauri::command]
pub fn ai_set_active(id: String, db: State<'_, Db>) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    ai_router::set_active(&conn, &id)
}

#[tauri::command]
pub fn ai_delete_provider(id: String, db: State<'_, Db>) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    ai_router::delete_provider(&conn, &id)
}

/// 测试连接：快照 → 线程池网络 → 短锁写回状态。全程不阻塞 UI 主线程。
#[tauri::command]
pub async fn ai_test_provider(id: String, db: State<'_, Db>) -> Result<(bool, i64, Option<String>), String> {
    let cfg = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        ai_router::prepare_by_id(&conn, &id)?
    };
    let (ok, latency, detail) = tauri::async_runtime::spawn_blocking(move || ai_router::test_remote(&cfg))
        .await.map_err(|e| e.to_string())?;
    let kind = if ok { "ok" } else if detail.as_deref().unwrap_or("").contains("超时") { "timeout" }
        else if detail.as_deref().unwrap_or("").contains("网络错误") { "network" } else { "unknown" };
    {
        let conn = db.lock().map_err(|e| e.to_string())?;
        let _ = conn.execute(
            "UPDATE ai_providers SET last_test_ok=?,last_test_at=datetime('now'),last_latency=? WHERE id=?1",
            rusqlite::params![if ok {1} else {0}, latency, id],
        );
        ai_router::log_call(&conn, Some(&id), "test", latency, ok, if ok { None } else { Some(kind) });
    }
    Ok((ok, latency, detail))
}

/// 拉取模型列表：线程池执行网络请求。
#[tauri::command]
pub async fn ai_list_models(id: String, db: State<'_, Db>) -> Result<Vec<String>, String> {
    let cfg = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        ai_router::prepare_by_id(&conn, &id)?
    };
    tauri::async_runtime::spawn_blocking(move || ai_router::models_remote(&cfg))
        .await.map_err(|e| e.to_string())?
}

/// 统一 AI 聊天入口：线程池执行，主线程与 DB 均不阻塞。
#[tauri::command]
pub async fn ai_chat(task: String, prompt: String, json_mode: Option<bool>, db: State<'_, Db>) -> Result<String, String> {
    let cfg = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        ai_router::prepare(&conn, &task)?.ok_or_else(|| "未配置 AI 服务商，请在设置中添加并启用".to_string())?
    };
    let json_mode = json_mode.unwrap_or(false);
    let log_cfg = cfg.clone();
    let result = tauri::async_runtime::spawn_blocking(move || ai_router::chat_remote(&cfg, &prompt, json_mode))
        .await.map_err(|e| e.to_string())?;
    match result {
        Ok(r) => {
            if let Ok(conn) = db.lock() {
                ai_router::log_call(&conn, Some(&log_cfg.id), &task, r.latency_ms, true, None);
            }
            Ok(r.content)
        }
        Err(e) => {
            if let Ok(conn) = db.lock() {
                ai_router::log_call(&conn, Some(&log_cfg.id), &task, 0, false, Some(e.kind()));
            }
            Err(e.message())
        }
    }
}
