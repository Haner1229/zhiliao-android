import { invoke } from '@tauri-apps/api/core';

export interface VocabItem {
  id: string;
  front: string;
  back: string;
  stage: string;
  type: string;
  theme: string;
  example?: string | null;
  example_cn?: string | null;
  definition_en?: string | null;
  audio_path?: string | null;
  image_path?: string | null;
}

export interface ReviewInfo {
  item_id: string;
  mastery: number;
  mastery_label: string;
  cadence: string;
  evidence_score: number;
  stability_days: number;
  due_date: string;
  queue_status: string;
  rep_count: number;
  lapses: number;
  basis: string;
}

export interface TodayInfo {
  stage: number;
  stage_total: number;
  progress: number;
  due_count: number;
  new_count: number;
  output_count: number;
  streak: number;
  unlocked: string;
}

export const api = {
  today: () => invoke<TodayInfo>('get_today'),
  getAudioPath: (itemId: string) => invoke<string | null>('get_audio_path', { itemId }),
  speak: (itemId: string, text: string, mastery: number, rate: number) =>
    invoke<string>('speak', { itemId, text, mastery, rate }),
  getImagePath: (itemId: string) => invoke<string | null>('get_image_path', { itemId }),
  dueItems: (limit: number) => invoke<VocabItem[]>('get_due_items', { limit }),
  getFamily: (itemId: string) => invoke<{
    family_id: string;
    members: { id:string; front:string; back:string; stage:string; item_type:string; mastery:number; is_headword:boolean }[];
  }>('get_family', { itemId }),
  submitBinary: (itemId: string, answer: string) =>
    invoke<ReviewInfo>('submit_binary', { itemId, answer }),
  undoBinary: (itemId: string) =>
    invoke<ReviewInfo | null>('undo_binary', { itemId }),
  recordEvent: (itemId: string, eventType: string, correct: boolean) =>
    invoke<ReviewInfo>('record_event', { itemId, eventType, correct }),
  getRating: (itemId: string) => invoke<ReviewInfo | null>('get_rating', { itemId }),
  getSettings: () => invoke<Record<string, string>>('get_settings'),
  appearance: () => invoke<string>('get_appearance'),
  setAppearance: (mode: 'auto' | 'light' | 'dark') => invoke<void>('set_appearance', { mode }),
  setSetting: (key: string, value: string) =>
    invoke<void>('set_setting', { payload: { key, value } }),
  searchVocab: (q: string, limit = 20) =>
    invoke<VocabItem[]>('search_vocab', { q, limit }),
  // AI 库
  aiListProviders: () => invoke<AiProvider[]>('ai_list_providers'),
  aiPresets: () => invoke<AiPreset[]>('ai_presets'),
  aiAddProvider: (payload: AiProviderPayload) => invoke<AiProvider>('ai_add_provider', { payload }),
  aiUpdateProvider: (id: string, payload: AiProviderPayload) =>
    invoke<AiProvider>('ai_update_provider', { id, payload }),
  aiSetActive: (id: string) => invoke<void>('ai_set_active', { id }),
  aiDeleteProvider: (id: string) => invoke<void>('ai_delete_provider', { id }),
  aiTestProvider: (id: string) => invoke<[boolean, number, string | null]>('ai_test_provider', { id }),
  aiListModels: (id: string) => invoke<string[]>('ai_list_models', { id }),
  aiChat: (task: string, prompt: string, jsonMode = false) =>
    invoke<string>('ai_chat', { task, prompt, jsonMode }),
  // 阅读 / 输出
  getReading: (theme: string | null, useAi: boolean) =>
    invoke<ReadingPassage>('get_reading', { theme, useAi }),
  lookupWord: (q: string) => invoke<Record<string, string> | null>('lookup_word', { q }),
  evaluateOutput: (situation: string, sentence: string, useAi: boolean) =>
    invoke<OutputEvaluation>('evaluate_output', { situation, sentence, useAi }),
  saveOutput: (sentence: string, situation: string, usedWords: string[]) =>
    invoke<string>('save_output', { sentence, situation, usedWords }),
  dueSentences: (limit = 10) => invoke<[string,string,string][]>('due_sentences', { limit }),
  logError: (itemId: string, errorType: string) =>
    invoke<void>('log_error', { itemId, errorType }),
  topDifficult: (limit = 10) => invoke<[string,string,number][]>('top_difficult', { limit }),
  contextQuiz: (itemId: string) => invoke<ContextQuiz>('context_quiz', { itemId }),
  definitionQuiz: (itemId: string) => invoke<DefinitionQuiz>('definition_quiz', { itemId }),
  // 本地内容库
  getContentMode: () => invoke<string>('get_content_mode'),
  setContentMode: (mode: 'local' | 'ai') => invoke<void>('set_content_mode', { mode }),
  getContentPackInfo: () => invoke<ContentPackInfo>('get_content_pack_info'),
  packContextQuiz: (itemId: string) => invoke<PackQuiz | null>('pack_context_quiz', { itemId }),
  clearAiCache: () => invoke<number>('clear_ai_cache'),
  getStats: () => invoke<Stats>('get_stats'),
  exportData: () => invoke<string>('export_data'),
  importData: (json: string) => invoke<{reviews_imported:number;reviews_skipped:number;sentences_imported:number}>('import_data', { json }),
  // 语音输入
  asrStart: (locale = 'en-US') => invoke<string>('asr_start', { locale }),
  asrStop: () => invoke<string>('asr_stop'),
};

export interface ContextQuiz {
  front: string; example: string; prompt: string; options: string[]; answer: number; meaning: string;
  kind?: 'cloze' | 'usage' | 'meaning'; // 预置题有此字段；动态回退题没有
}
export interface ContentPackInfo {
  version: string | null;
  passages?: number; quizzes?: number; collocations?: number; scoring_rules?: number;
}
export interface PackQuiz extends ContextQuiz {
  explanation: string; source: string;
  kind: 'cloze' | 'usage' | 'meaning';
}
export interface DefinitionQuiz {
  prompt: string; prompt_kind: 'definition' | 'example'; options: string[];
  answer: number; meaning: string; example: string;
}

export interface Stats {
  total: number; families: number; reviewed: number;
  distribution: Record<string, number>;
  difficult: { id:string; front:string; errors:number }[];
}

export interface ReadingPassage {
  title: string;
  sentences: { text: string; words: string[]; cn?: string }[];
  source: 'local' | 'pack' | 'ai';
  notice?: string | null;
}
export interface OutputEvaluation {
  total: number; relevance: number; vocabulary: number; fluency: number;
  feedback: string; used_words: string[]; source: 'local' | 'pack' | 'ai';
  notice?: string | null;
}

export interface AiProvider {
  id: string; preset_id: string; display_name: string; base_url: string;
  has_key: boolean; key_mask: string; model: string; capabilities: string[];
  is_active: boolean; priority: number; last_test_ok: boolean | null;
  last_test_at: string | null; last_latency: number | null;
}
export interface AiPreset { id: string; name: string; url: string; model: string; }
export interface AiProviderPayload {
  preset: string; name: string; url: string; key: string; model: string;
  capabilities: string[]; priority: number; set_active?: boolean;
}
