mod db;
mod rating;
mod scheduler;
mod commands;
mod ai_router;
mod ai_commands;
mod content;
mod content_pack;
mod content_commands;
mod asr;
mod adaptive;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle();
            let conn = db::open(handle);
            // 首次启动导入词库种子（从应用资源目录读取）
            let seed = handle.path().resource_dir().ok().map(|d| d.join("resources").join("vocab_seed.tsv"));
            match db::import_seed_if_empty(&conn, seed) {
                Ok(n) if n > 0 => eprintln!("[zhiliao] imported {} vocab items", n),
                Ok(_) => {}
                Err(e) => eprintln!("[zhiliao] seed import skipped: {}", e),
            }
            app.manage(std::sync::Mutex::new(conn));
            app.manage(asr::AsrState { child: std::sync::Mutex::new(None) });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_today,
            commands::get_due_items,
            commands::get_family,
            commands::get_audio_path,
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
            asr::asr_start,
            asr::asr_stop,
        ])
        .run(tauri::generate_context!())
        .expect("error while running zhiliao");
}
