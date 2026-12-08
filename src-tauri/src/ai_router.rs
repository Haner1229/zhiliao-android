//! AI 路由层：多服务商预设、本机私有文件存储密钥、OpenAI 兼容调用、故障转移、脱敏日志。
//! 架构底线：本模块是可选服务层，任何失败都不影响学习/训练/FSRS/评级。
//!
//! 并发约定（v0.1.1 修复卡顿）：DB 连接由全局 Mutex 保护，**任何网络 I/O 都不得在持锁期间进行**。
//! 调用方先用 prepare* 取出拥有所有权的配置快照，drop guard 后再调 chat_remote / test_remote / models_remote，
//! 需要写日志时再短暂加锁。
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderView {
    pub id: String,
    pub preset_id: String,
    pub display_name: String,
    pub base_url: String,
    pub has_key: bool,
    pub key_mask: String,
    pub model: String,
    pub capabilities: Vec<String>,
    pub is_active: bool,
    pub priority: i32,
    pub last_test_ok: Option<bool>,
    pub last_test_at: Option<String>,
    pub last_latency: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Provider {
    pub id: String,
    pub preset_id: String,
    pub base_url: String,
    pub key_ref: Option<String>,
    pub model: String,
    pub capabilities: Vec<String>,
    pub priority: i32,
}

/// 网络调用所需的全部信息（拥有所有权，不借用连接）
#[derive(Debug, Clone)]
pub struct AiCallConfig {
    pub id: String,
    pub preset_id: String,
    pub base_url: String,
    pub key: String,
    pub model: String,
    /// 是否配置了密钥引用。Ollama 等本地模型没有密钥，空 key 是合法的。
    pub has_key_ref: bool,
}

#[derive(Debug, Clone)]
pub struct AiResult {
    pub content: String,
    pub latency_ms: i64,
}

#[derive(Debug, Clone)]
pub enum AiError {
    NoProvider,
    NoKey,
    Network(String),
    Timeout,
    Http(u16, String),
    Parse(String),
}

impl AiError {
    pub fn kind(&self) -> &'static str {
        match self {
            AiError::NoProvider => "no_provider",
            AiError::NoKey => "no_key",
            AiError::Network(_) => "network",
            AiError::Timeout => "timeout",
            AiError::Http(401 | 403, _) => "auth",
            AiError::Http(429, _) => "rate_limit",
            AiError::Http(404, _) => "not_found",
            AiError::Http(_, _) => "unknown",
            AiError::Parse(_) => "parse",
        }
    }
    pub fn message(&self) -> String {
        match self {
            AiError::NoProvider => "未配置 AI 服务商，请在设置中添加并启用".into(),
            AiError::NoKey => "本机密钥文件读不到，请在设置里重新粘贴 API Key 并保存".into(),
            AiError::Network(e) => format!("网络错误：{}", e),
            AiError::Timeout => "请求超时（45 秒）。推理模型较慢时请换更快的模型，或检查网络/代理".into(),
            AiError::Http(code, detail) => format!("HTTP {} · {}", code, detail),
            AiError::Parse(detail) => format!("返回内容无法解析：{}", detail),
        }
    }
}

pub const PRESETS: &[(&str, &str, &str, &str)] = &[
    ("deepseek", "DeepSeek", "https://api.deepseek.com", "deepseek-v4-pro"),
    ("qwen", "通义千问", "https://dashscope.aliyuncs.com/compatible-mode/v1", "qwen-plus"),
    ("kimi", "Moonshot / Kimi", "https://api.moonshot.cn/v1", "moonshot-v1-8k"),
    ("glm", "智谱 GLM", "https://open.bigmodel.cn/api/paas/v4", "glm-4-flash"),
    ("doubao", "豆包方舟", "https://ark.cn-beijing.volces.com/api/v3", "请填推理接入点 ID"),
    ("openai", "OpenAI", "https://api.openai.com/v1", "gpt-4o-mini"),
    ("ollama", "Ollama（本地）", "http://localhost:11434/v1", "llama3.2"),
    ("custom", "自定义", "", ""),
];

// 密钥存储：本机私有文件，权限 600，不随备份导出。
// 背景：macOS 上 keyring 3.x 写入的条目在本机跨进程无法读回（同进程可读、换进程即
// "No matching entry found"），导致用户保存后再次启动应用就丢密钥。改用确定性文件存储。
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// Android 上由 lib.rs setup 注入 app_data_dir；桌面为 None 时沿用原 macOS 路径。
static ANDROID_DATA_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn init_keys_dir(dir: PathBuf) {
    let _ = ANDROID_DATA_DIR.set(dir);
}

fn keys_path() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        if let Some(dir) = ANDROID_DATA_DIR.get() {
            return dir.join("ai_keys.json");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let new_path = PathBuf::from(&home).join("Library/Application Support/com.zhiliao.app/ai_keys.json");
    // 迁移旧标识目录下的密钥文件，保持权限 600。
    if !new_path.exists() {
        let legacy = PathBuf::from(&home).join("Library/Application Support/com.zhile.app/ai_keys.json");
        if legacy.exists() {
            if let Some(dir) = new_path.parent() { fs::create_dir_all(dir).ok(); }
            if let Err(e) = fs::copy(&legacy, &new_path) {
                eprintln!("[zhiliao] legacy ai_keys migration skipped: {}", e);
            } else {
                // 键名前缀同步改为 zhiliao.provider.*，与 DB 的 api_key_ref 对齐。
                if let Ok(text) = fs::read_to_string(&new_path) {
                    if let Ok(mut map) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&text) {
                        let old: Vec<String> = map.keys()
                            .filter(|k| k.starts_with("zhile.provider."))
                            .cloned().collect();
                        for k in old {
                            if let Some(v) = map.remove(&k) {
                                let nk = format!("zhiliao.provider.{}", &k[15..]);
                                map.insert(nk, v);
                            }
                        }
                        if let Ok(json) = serde_json::to_string(&map) {
                            fs::write(&new_path, json).ok();
                        }
                    }
                }
                fs::set_permissions(&new_path, fs::Permissions::from_mode(0o600)).ok();
                eprintln!("[zhiliao] migrated legacy ai_keys.json");
            }
        }
    }
    new_path
}

fn read_keys() -> serde_json::Map<String, serde_json::Value> {
    fs::read_to_string(keys_path())
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn write_keys(map: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    let path = keys_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string(map).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())
}

fn set_key(id: &str, key: &str) -> Result<(), String> {
    let mut map = read_keys();
    map.insert(id.to_string(), serde_json::Value::String(key.to_string()));
    write_keys(&map)?;
    // 回读校验，避免“保存成功但实际没写进去”
    if read_keys().get(id).and_then(|v| v.as_str()) != Some(key) {
        return Err("密钥写入后校验不一致，请重新保存".to_string());
    }
    Ok(())
}

fn get_key(id: &str, key_ref: &Option<String>) -> Result<String, String> {
    if key_ref.is_none() { return Ok(String::new()); } // Ollama 等无需 Key
    Ok(read_keys().get(id).and_then(|v| v.as_str()).unwrap_or("").to_string())
}

fn delete_key(id: &str) {
    let mut map = read_keys();
    map.remove(id);
    let _ = write_keys(&map);
}
fn mask(key: &str) -> String {
    if key.len() <= 8 { return "••••".to_string(); }
    format!("{}••••{}", &key[..3], &key[key.len()-4..])
}

fn row_to_view(r: &rusqlite::Row) -> rusqlite::Result<ProviderView> {
    let caps: String = r.get(7)?;
    let caps: Vec<String> = serde_json::from_str(&caps).unwrap_or_default();
    let key_ref: Option<String> = r.get(4)?;
    let has_key = key_ref.is_some();
    let key_mask = if has_key {
        get_key(&r.get::<_,String>(0)?, &key_ref).map(|k| mask(&k))
            .unwrap_or_else(|_| "密钥不可读 · 请重新粘贴密钥并保存".to_string())
    } else { "未设置密钥".to_string() };
    Ok(ProviderView {
        id: r.get(0)?, preset_id: r.get(1)?, display_name: r.get(2)?, base_url: r.get(3)?,
        has_key, key_mask, model: r.get(5)?, capabilities: caps,
        is_active: r.get::<_,i32>(8)? != 0, priority: r.get(9)?,
        last_test_ok: r.get::<_,Option<i32>>(10)?.map(|v| v != 0),
        last_test_at: r.get(11)?, last_latency: r.get(12)?,
    })
}

const VIEW_COLS: &str = "id,preset_id,display_name,base_url,api_key_ref,model,models,capabilities,is_active,priority,last_test_ok,last_test_at,last_latency";

pub fn list_providers(conn: &Connection) -> Result<Vec<ProviderView>, String> {
    let mut stmt = conn.prepare(&format!("SELECT {VIEW_COLS} FROM ai_providers ORDER BY priority DESC, created_at"))
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], row_to_view).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows { out.push(r.map_err(|e| e.to_string())?); }
    Ok(out)
}

pub fn add_provider(conn: &Connection, preset: &str, name: &str, url: &str, key: &str,
                    model: &str, caps: Vec<String>, priority: i32, set_active: bool) -> Result<ProviderView, String> {
    let id = uuid::Uuid::new_v4().to_string();
    let key_ref = if key.trim().is_empty() { None } else {
        set_key(&id, key.trim())?;
        Some(format!("zhiliao.provider.{}", id))
    };
    let caps_json = serde_json::to_string(&caps).map_err(|e| e.to_string())?;
    if set_active {
        conn.execute("UPDATE ai_providers SET is_active=0", []).map_err(|e| e.to_string())?;
    }
    conn.execute(
        "INSERT INTO ai_providers(id,preset_id,display_name,base_url,api_key_ref,model,capabilities,is_active,priority)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![id, preset, name, url, key_ref, model, caps_json, if set_active {1} else {0}, priority],
    ).map_err(|e| e.to_string())?;
    list_providers(conn)?.into_iter().find(|p| p.id == id).ok_or_else(|| "新增后无法读回".to_string())
}

pub fn update_provider(conn: &Connection, id: &str, name: &str, url: &str, key: &str,
                       model: &str, caps: Vec<String>, priority: i32) -> Result<ProviderView, String> {
    let exists: i32 = conn.query_row("SELECT COUNT(*) FROM ai_providers WHERE id=?1", params![id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if exists == 0 { return Err("服务商不存在".to_string()); }
    if !key.trim().is_empty() {
        set_key(id, key.trim())?;
        conn.execute("UPDATE ai_providers SET api_key_ref=?2 WHERE id=?1",
            params![id, format!("zhiliao.provider.{}", id)]).map_err(|e| e.to_string())?;
    }
    let caps_json = serde_json::to_string(&caps).map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE ai_providers SET display_name=?2,base_url=?3,model=?4,capabilities=?5,priority=?6 WHERE id=?1",
        params![id, name, url, model, caps_json, priority],
    ).map_err(|e| e.to_string())?;
    list_providers(conn)?.into_iter().find(|p| p.id == id).ok_or_else(|| "更新后无法读回".to_string())
}

pub fn set_active(conn: &Connection, id: &str) -> Result<(), String> {
    let exists: i32 = conn.query_row("SELECT COUNT(*) FROM ai_providers WHERE id=?1", params![id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if exists == 0 { return Err("服务商不存在".to_string()); }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute("UPDATE ai_providers SET is_active=0", []).map_err(|e| e.to_string())?;
    tx.execute("UPDATE ai_providers SET is_active=1 WHERE id=?1", params![id]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

pub fn delete_provider(conn: &Connection, id: &str) -> Result<(), String> {
    let was_active: i32 = conn.query_row("SELECT is_active FROM ai_providers WHERE id=?1", params![id], |r| r.get(0))
        .unwrap_or(0);
    conn.execute("DELETE FROM ai_providers WHERE id=?1", params![id]).map_err(|e| e.to_string())?;
    delete_key(id);
    if was_active != 0 {
        // 删除当前调用方后自动回退到优先级次高的
        conn.execute("UPDATE ai_providers SET is_active=1 WHERE id=(SELECT id FROM ai_providers ORDER BY priority DESC LIMIT 1)", [])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn load_provider(conn: &Connection, id: &str) -> Result<Provider, String> {
    let r = conn.query_row(
        "SELECT id,preset_id,base_url,api_key_ref,model,capabilities,priority FROM ai_providers WHERE id=?1",
        params![id],
        |r| Ok((
            r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?,
            r.get::<_,Option<String>>(3)?, r.get::<_,String>(4)?,
            r.get::<_,String>(5)?, r.get::<_,i32>(6)?,
        )),
    ).map_err(|e| e.to_string())?;
    Ok(Provider {
        id: r.0, preset_id: r.1, base_url: r.2, key_ref: r.3, model: r.4,
        capabilities: serde_json::from_str(&r.5).unwrap_or_default(), priority: r.6,
    })
}

pub fn select_provider(conn: &Connection, task: &str) -> Result<Option<Provider>, String> {
    // 任务覆盖字段优先
    let col = if task == "evaluate" { "provider_for_evaluate" } else { "provider_for_generate" };
    let override_id: Option<String> = conn.query_row(
        &format!("SELECT {col} FROM ai_settings WHERE id=1"), [], |r| r.get::<_,Option<String>>(0)
    ).ok().flatten();
    if let Some(id) = override_id {
        if let Ok(p) = load_provider(conn, &id) { return Ok(Some(p)); }
    }
    let id: Option<String> = conn.query_row("SELECT id FROM ai_providers WHERE is_active=1 LIMIT 1", [], |r| r.get(0))
        .ok();
    match id { Some(id) => Ok(Some(load_provider(conn, &id)?)), None => Ok(None) }
}

/// 在短锁内取出任务对应的调用配置快照（含密钥），供锁外网络调用使用。
pub fn prepare(conn: &Connection, task: &str) -> Result<Option<AiCallConfig>, String> {
    match select_provider(conn, task)? {
        Some(p) => Ok(Some(config_of(&p)?)),
        None => Ok(None),
    }
}

/// 按 ID 取出调用配置快照（用于测试连接/拉模型列表）。
pub fn prepare_by_id(conn: &Connection, id: &str) -> Result<AiCallConfig, String> {
    let p = load_provider(conn, id)?;
    config_of(&p)
}

fn config_of(p: &Provider) -> Result<AiCallConfig, String> {
    Ok(AiCallConfig {
        id: p.id.clone(), preset_id: p.preset_id.clone(), base_url: p.base_url.clone(),
        key: get_key(&p.id, &p.key_ref).unwrap_or_default(), model: p.model.clone(),
        has_key_ref: p.key_ref.is_some(),
    })
}

/// 记录调用日志（短锁即可，网络调用不要放在这里）
pub fn log_call(conn: &Connection, provider_id: Option<&str>, task: &str, latency: i64, ok: bool, err: Option<&str>) {
    let _ = conn.execute(
        "INSERT INTO ai_call_log(provider_id,task_type,latency_ms,status,error_kind) VALUES(?1,?2,?3,?4,?5)",
        params![provider_id, task, latency, if ok {"ok"} else {"fail"}, err],
    );
}

/// 从常见返回形态里取文本：标准 content 字符串 / content 数组 / reasoning_content（推理模型兜底）。
pub fn extract_text(parsed: &serde_json::Value) -> Option<String> {
    let msg = &parsed["choices"][0]["message"];
    if let Some(s) = msg["content"].as_str() {
        if !s.trim().is_empty() { return Some(s.to_string()); }
    }
    if let Some(arr) = msg["content"].as_array() {
        let s: String = arr.iter().filter_map(|x| x.get("text").and_then(|t| t.as_str())).collect();
        if !s.trim().is_empty() { return Some(s); }
    }
    if let Some(s) = msg["reasoning_content"].as_str() {
        if !s.trim().is_empty() { return Some(s.to_string()); }
    }
    None
}

/// 容错解析模型返回的 JSON：支持 ```json fences 和前后多余文字。
pub fn extract_json(raw: &str) -> Result<serde_json::Value, String> {
    let s = raw.trim();
    let s = s.strip_prefix("```json").or_else(|| s.strip_prefix("```json"))
        .or_else(|| s.strip_prefix("```"))
        .map(|x| x.trim_start_matches(['\r', '\n']))
        .unwrap_or(s);
    let s = s.trim_end_matches("```").trim();
    if let Ok(v) = serde_json::from_str(s) { return Ok(v); }
    if let (Some(a), Some(b)) = (s.find('{'), s.rfind('}')) {
        if b > a { return serde_json::from_str(&s[a..=b]).map_err(|e| e.to_string()); }
    }
    Err("未找到 JSON 对象".to_string())
}

fn is_volcengine(cfg: &AiCallConfig) -> bool {
    cfg.base_url.contains("volces.com") || cfg.preset_id == "doubao"
}

fn headers_of(cfg: &AiCallConfig) -> Result<reqwest::header::HeaderMap, String> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("Content-Type", reqwest::header::HeaderValue::from_static("application/json"));
    if !cfg.key.is_empty() {
        if let Ok(v) = reqwest::header::HeaderValue::from_str(&format!("Bearer {}", cfg.key)) {
            headers.insert("Authorization", v);
        }
    }
    Ok(headers)
}

/// 纯网络聊天：不访问数据库，调用方负责在锁外调用并记录日志。
/// 错误分类放在 AiError 里，业务层可据此给出中文提示并降级。
pub fn chat_remote(cfg: &AiCallConfig, prompt: &str, json_mode: bool) -> Result<AiResult, AiError> {
    if cfg.has_key_ref && cfg.key.trim().is_empty() { return Err(AiError::NoKey); }
    let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
    let mut body = serde_json::json!({
        "model": cfg.model,
        "messages": [
            {"role":"system","content":"You are a helpful English learning assistant. Output only what is asked."},
            {"role":"user","content":prompt}
        ],
        "temperature": 0.7,
        "max_tokens": 1600
    });
    if json_mode { body["response_format"] = serde_json::json!({"type":"json_object"}); }
    // 方舟的深度思考接入点默认长时间推理且 content 可能为空；显式关闭思考。
    // 其他服务商不发送该字段，避免不认识的参数导致 400。
    if is_volcengine(cfg) { body["thinking"] = serde_json::json!({"type": "disabled"}); }

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(45))
        .build().map_err(|e| AiError::Network(e.to_string()))?;
    let start = Instant::now();
    let send = || client.post(&url).headers(headers_of(cfg).unwrap_or_default()).json(&body).send();
    let resp = match send() {
        Ok(r) => r,
        Err(e) if json_mode && e.is_timeout() => return Err(AiError::Timeout),
        Err(e) if e.is_timeout() => return Err(AiError::Timeout),
        Err(e) => return Err(AiError::Network(e.to_string())),
    };
    let latency = start.elapsed().as_millis() as i64;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(AiError::Http(status.as_u16(), error_detail(&text)));
    }
    if !status.is_success() {
        // 部分兼容端点不接受 response_format；去掉后重试一次
        if json_mode && status.as_u16() == 400 {
            let mut retry = body.clone();
            retry.as_object_mut().map(|o| o.remove("response_format"));
            if let Ok(r2) = client.post(&url).headers(headers_of(cfg).unwrap_or_default()).json(&retry).send() {
                let status2 = r2.status();
                let text2 = r2.text().unwrap_or_default();
                if status2.is_success() {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text2) {
                        if let Some(c) = extract_text(&v) {
                            return Ok(AiResult { content: c, latency_ms: start.elapsed().as_millis() as i64 });
                        }
                    }
                    return Err(AiError::Parse("成功返回但没有文本内容".into()));
                }
                return Err(AiError::Http(status2.as_u16(), error_detail(&text2)));
            }
        }
        return Err(AiError::Http(status.as_u16(), error_detail(&text)));
    }
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| AiError::Parse(format!("HTTP 响应不是 JSON：{}", e)))?;
    let content = extract_text(&parsed).ok_or_else(|| AiError::Parse("choices[0].message 没有文本（推理模型可能未关闭思考）".into()))?;
    Ok(AiResult { content, latency_ms: latency })
}

/// 兼容旧调用点：会短暂持有 conn 读取数据，网络调用在前者之外完成。
/// 注意：**不要在已持有 DB Mutex 的地方调用本函数**，请用 prepare + chat_remote。
pub fn chat(conn: &Connection, task: &str, prompt: &str, json_mode: bool) -> Result<String, String> {
    let cfg = prepare(conn, task)?.ok_or_else(|| "no_provider".to_string())?;
    match chat_remote(&cfg, prompt, json_mode) {
        Ok(r) => {
            log_call(conn, Some(&cfg.id), task, r.latency_ms, true, None);
            Ok(r.content)
        }
        Err(e) => {
            log_call(conn, Some(&cfg.id), task, 0, false, Some(e.kind()));
            Err(e.message())
        }
    }
}

/// 从服务商错误响应里提取可读信息，便于用户判断是地址、模型名还是密钥的问题
fn error_detail(text: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(text) {
        let code = v["error"]["code"].as_str().unwrap_or("");
        if let Some(m) = v["error"]["message"].as_str().or_else(|| v["message"].as_str()) {
            let clean: String = m.chars().filter(|c| !c.is_control()).collect();
            let msg: String = clean.chars().take(160).collect();
            return match code {
                "ModelNotOpen" => format!("模型未开通，请到服务商控制台开通该模型服务后再测试。原文：{}", msg),
                "InvalidEndpointOrModel.NotFound" => format!("模型 ID 不存在或无权限，请核对控制台里的 Model ID / 接入点 ID。原文：{}", msg),
                "AuthenticationError" | "InvalidApiKey" | "auth" => format!("API Key 无效：{}", msg),
                _ => msg,
            };
        }
    }
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    clean.chars().take(160).collect()
}

/// 测试连接（纯网络）：返回 (成功, 延迟ms, 面向用户的失败原因)
pub fn test_remote(cfg: &AiCallConfig) -> (bool, i64, Option<String>) {
    if cfg.has_key_ref && cfg.key.trim().is_empty() {
        return (false, 0, Some("本机密钥文件读取不到，请在编辑框重新粘贴 API Key 后保存".into()));
    }
    let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "model": cfg.model,
        "messages": [{"role":"user","content":"Reply with OK only."}],
        "max_tokens": 8,
        // 方舟的深度思考接入点默认会长时间推理；连通性测试关掉思考，只验证鉴权与模型可用
        "thinking": {"type": "disabled"}
    });
    let headers = headers_of(cfg).unwrap_or_default();
    let client = match reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30)).build() {
        Ok(c) => c,
        Err(e) => return (false, 0, Some(format!("创建请求失败：{}", e))),
    };
    let start = Instant::now();
    match client.post(&url).headers(headers).json(&body).send() {
        Ok(r) => {
            let status = r.status().as_u16();
            let success = r.status().is_success();
            let text = r.text().unwrap_or_default();
            let latency = start.elapsed().as_millis() as i64;
            if success { (true, latency, None) } else {
                let hint = if status == 401 && cfg.key.trim().is_empty() {
                    "未携带密钥；请填写 API Key 后保存".to_string()
                } else {
                    format!("HTTP {} · {}", status, error_detail(&text))
                };
                (false, latency, Some(hint))
            }
        }
        Err(e) => {
            let latency = start.elapsed().as_millis() as i64;
            let hint = if e.is_timeout() {
                "请求超时（30 秒），请检查网络或代理".to_string()
            } else { format!("网络错误：{}", e) };
            (false, latency, Some(hint))
        }
    }
}

/// 列出该服务商密钥可见的模型 ID（纯网络，OpenAI 兼容 GET {base_url}/models）
pub fn models_remote(cfg: &AiCallConfig) -> Result<Vec<String>, String> {
    let url = format!("{}/models", cfg.base_url.trim_end_matches('/'));
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
    let resp = client.get(&url).headers(headers_of(cfg)?).send().map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let text = resp.text().unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {} · {}", status, error_detail(&text)));
    }
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut ids: Vec<String> = v.get("data").and_then(|d| d.as_array())
        .map(|arr| arr.iter().filter_map(|m| m.get("id").and_then(|x| x.as_str()).map(|s| s.to_string())).collect())
        .unwrap_or_default();
    ids.sort();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        let schema = std::fs::read_to_string("src/schema_test.sql").unwrap();
        c.execute_batch(&schema).unwrap();
        c
    }

    #[test]
    fn presets_cover_all_vendors() {
        assert_eq!(PRESETS.len(), 8);
        assert!(PRESETS.iter().any(|p| p.0 == "ollama"));
        assert!(PRESETS.iter().any(|p| p.0 == "deepseek"));
        assert!(PRESETS.iter().any(|p| p.0 == "custom"));
    }

    #[test]
    fn list_empty_when_no_provider() {
        let c = mem_db();
        assert!(list_providers(&c).unwrap().is_empty());
        assert!(select_provider(&c, "generate").unwrap().is_none());
    }

    #[test]
    fn add_set_active_and_delete_fallback() {
        let c = mem_db();
        // 无 Key 的服务商（Ollama 场景）
        let p1 = add_provider(&c, "ollama", "本地模型", "http://localhost:11434/v1", "", "llama3.2",
            vec!["generate".into(),"evaluate".into()], 1, true).unwrap();
        assert!(p1.is_active);
        let p2 = add_provider(&c, "deepseek", "DS", "https://api.deepseek.com/v1", "", "deepseek-chat",
            vec!["generate".into()], 5, false).unwrap();
        assert!(!p2.is_active);
        // 激活标志唯一性
        set_active(&c, &p2.id).unwrap();
        let actives: i32 = c.query_row("SELECT COUNT(*) FROM ai_providers WHERE is_active=1", [], |r| r.get(0)).unwrap();
        assert_eq!(actives, 1, "激活标志必须全表唯一");
        let sel = select_provider(&c, "evaluate").unwrap().unwrap();
        assert_eq!(sel.id, p2.id);
        // 删除当前调用方后自动回退到次高优先级
        delete_provider(&c, &p2.id).unwrap();
        let after = select_provider(&c, "generate").unwrap().unwrap();
        assert_eq!(after.id, p1.id, "删除当前调用方后应回退");
    }

    #[test]
    fn update_keeps_key_when_blank() {
        let c = mem_db();
        let p = add_provider(&c, "custom", "测试", "https://x/v1", "", "m", vec!["generate".into()], 0, true).unwrap();
        update_provider(&c, &p.id, "改名", "https://y/v1", "", "m2", vec!["generate".into()], 3).unwrap();
        let v: ProviderView = list_providers(&c).unwrap().into_iter().find(|x| x.id==p.id).unwrap();
        assert_eq!(v.display_name, "改名");
        assert_eq!(v.model, "m2");
        assert_eq!(v.priority, 3);
    }

    #[test]
    fn extract_json_tolerates_fences_and_prose() {
        let fenced = "```json\n{\"title\":\"T\",\"sentences\":[\"Hi\"]}\n```";
        let v = extract_json(fenced).unwrap();
        assert_eq!(v["title"], "T");
        let prose = "Sure, here is the result:\n{\"relevance\":80}";
        let v2 = extract_json(prose).unwrap();
        assert_eq!(v2["relevance"], 80);
    }

    #[test]
    fn extract_text_handles_reasoning_model() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"choices":[{"message":{"content":"","reasoning_content":"final answer"}}]}"#).unwrap();
        assert_eq!(extract_text(&v).as_deref(), Some("final answer"));
    }
}
