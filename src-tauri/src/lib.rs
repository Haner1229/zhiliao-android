mod db;
mod rating;
mod scheduler;
mod commands;
mod ai_router;
mod ai_commands;
mod content;
mod content_pack;
mod content_commands;
mod platform;
#[cfg(target_os = "android")]
mod android_audio;
mod adaptive;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_fs::init())
        .setup(|app| {
            let handle = app.handle();
            // Android 上 bundle resources 是 APK assets，需先落地到应用私有目录，
            // 否则 ATTACH DATABASE / std::fs 无法读取内容包与词种子。
            if let Err(e) = platform::ensure_bundled_assets(handle) {
                eprintln!("[zhiliao] bundled assets prepare failed: {}", e);
            }
            // Android 上密钥改存应用私有目录（无 ~/Library 概念）
            #[cfg(target_os = "android")]
            if let Ok(dir) = handle.path().app_data_dir() {
                ai_router::init_keys_dir(dir);
            }
            let conn = db::open(handle);
            // 首次启动导入词库种子（统一从 platform 解析出的可读路径读取）
            let seed = platform::seed_path(handle);
            match db::import_seed_if_empty(&conn, seed) {
                Ok(n) if n > 0 => eprintln!("[zhiliao] imported {} vocab items", n),
                Ok(_) => {}
                Err(e) => eprintln!("[zhiliao] seed import skipped: {}", e),
            }
            app.manage(std::sync::Mutex::new(conn));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_today,
            commands::get_due_items,
            commands::get_family,
            commands::get_audio_path,
            commands::get_audio_data_url,
            commands::speak,
            commands::get_image_path,
            commands::submit_binary,
            commands::undo_binary,
            commands::record_event,
            commands::get_rating,
            commands::get_settings,
            commands::set_setting,
            commands::get_appearance,
            commands::set_appearance,
            commands::search_vocab,
            ai_commands::ai_list_providers,
            ai_commands::ai_presets,
            ai_commands::ai_add_provider,
            ai_commands::ai_update_provider,
            ai_commands::ai_set_active,
            ai_commands::ai_delete_provider,
            ai_commands::ai_test_provider,
            ai_commands::ai_list_models,
            ai_commands::ai_chat,
            content_commands::get_reading,
            content_commands::lookup_word,
            content_commands::evaluate_output,
            content_commands::save_output,
            content_commands::due_sentences,
            content_commands::log_error,
            content_commands::top_difficult,
            content_commands::context_quiz,
            content_commands::definition_quiz,
            content_commands::get_content_mode,
            content_commands::set_content_mode,
            content_commands::get_content_pack_info,
            content_commands::pack_context_quiz,
            content_commands::clear_ai_cache,
            content_commands::get_stats,
            content_commands::export_data,
            content_commands::import_data,
        ])
        .run(tauri::generate_context!())
        .expect("error while running zhiliao");
}
