#!/usr/bin/env python3
"""用 AI 批量重写词库例句：自然、地道、语法正确、符合真实使用场景。

用法：
  python3 gen_examples_ai.py --only-theme 问候与告别     # 试跑某主题
  python3 gen_examples_ai.py --limit 60                  # 试跑前 60 条
  python3 gen_examples_ai.py                             # 全量生成

输出：examples_ai.jsonl（每行 {"id","front","en","cn"}），支持断点续传。
"""
import argparse
import json
import os
import re
import sqlite3
import time
import urllib.error
import urllib.request
from pathlib import Path

BASE = Path.home() / 'Library/Application Support/com.zhiliao.app'
DB = BASE / 'zhiliao.db'
KEYS = BASE / 'ai_keys.json'
OUT = Path(__file__).parent / 'examples_ai.jsonl'

SYSTEM = (
    'You are an expert English-as-a-second-language textbook writer. '
    'You write short, natural, correct example sentences that show how a word or phrase '
    'is really used. Output ONLY valid JSON, no explanations.'
)

PROMPT = '''Write one natural example sentence for each item below. The sentence must:
1. Be grammatically correct and sound like real everyday English a native speaker would say.
2. Use the target word/phrase exactly as given (capitalization/punctuation may adapt to the sentence).
3. For multi-sense words, use ONLY the meaning given by the Chinese gloss — ignore other meanings.
4. Match the real-life situation:
   - Greeting phrases (hello, good morning, what's up, nice to meet you) -> a MEETING scene.
   - Farewell phrases (goodbye, see you, take care, have a good day) -> a LEAVING scene.
   - Thanks / apologies / replies -> the matching social situation.
5. Be simple for A1/A2 (5-10 words), slightly richer for B1/B2.
6. Special cases: pronouns (I, you, it) and prepositions (in, on) must appear in a normal, meaningful sentence.

Return ONE JSON object with a single key "examples" whose value is an array containing ALL items in the SAME order. Each entry: {"id": "...", "en": "...", "cn": "..."}
where "en" is the English sentence and "cn" is an accurate Chinese translation. Do not skip any item.

Items:
{items}

Output the JSON object now.'''


def load_config():
    db = sqlite3.connect(f'file:{DB}?mode=ro', uri=True)
    row = db.execute('SELECT id,base_url,model FROM ai_providers WHERE is_active=1 LIMIT 1').fetchone()
    db.close()
    if not row:
        raise SystemExit('没有启用的 AI 服务商')
    pid, base_url, model = row
    keys = json.load(open(KEYS, encoding='utf-8'))
    key = keys.get(pid, '')
    if not key:
        raise SystemExit('密钥文件读不到')
    return base_url.rstrip('/'), model, key


def call_api(base_url, model, key, prompt, retries=3):
    body = {
        'model': model,
        'messages': [
            {'role': 'system', 'content': SYSTEM},
            {'role': 'user', 'content': prompt},
        ],
        'temperature': 0.6,
        'max_tokens': 3600,
        'response_format': {'type': 'json_object'},
    }
    if 'volces.com' in base_url:
        body['thinking'] = {'type': 'disabled'}
    data = json.dumps(body).encode()
    last = None
    for attempt in range(retries):
        try:
            req = urllib.request.Request(
                base_url + '/chat/completions', data=data,
                headers={'Content-Type': 'application/json', 'Authorization': 'Bearer ' + key},
            )
            with urllib.request.urlopen(req, timeout=90) as resp:
                raw = json.loads(resp.read())
            content = raw['choices'][0]['message'].get('content', '')
            content = content.strip()
            if content.startswith('```'):
                content = re.sub(r'^```(?:json)?\s*', '', content)
                content = re.sub(r'\s*```$', '', content)
            obj = json.loads(content)
            if isinstance(obj, dict):
                for v in obj.values():
                    if isinstance(v, list):
                        return v
                raise ValueError('JSON 对象里没有数组')
            return obj
        except Exception as e:  # noqa: BLE001
            last = e
            if attempt < retries - 1:
                time.sleep(2 * (attempt + 1))
    raise last


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--limit', type=int, default=0)
    ap.add_argument('--only-theme', default='')
    ap.add_argument('--batch', type=int, default=25)
    args = ap.parse_args()

    base_url, model, key = load_config()

    db = sqlite3.connect(f'file:{DB}?mode=ro', uri=True)
    q = 'SELECT id,front,back,type,theme,stage FROM vocab_items'
    cond, params = [], []
    if args.only_theme:
        cond.append('theme=?'); params.append(args.only_theme)
    if cond:
        q += ' WHERE ' + ' AND '.join(cond)
    q += ' ORDER BY id'
    if args.limit:
        q += ' LIMIT ?'; params.append(args.limit)
    rows = db.execute(q, params).fetchall()
    db.close()

    done = set()
    if OUT.exists():
        for line in OUT.read_text(encoding='utf-8').splitlines():
            try:
                done.add(json.loads(line)['id'])
            except Exception:  # noqa: BLE001
                pass
    todo = [r for r in rows if r[0] not in done]
    print(f'待生成 {len(todo)} 条（已完成 {len(done)}，服务商 {model}）', flush=True)

    fh = open(OUT, 'a', encoding='utf-8')
    ok = 0
    for i in range(0, len(todo), args.batch):
        chunk = todo[i:i + args.batch]
        items = [
            {'id': r[0], 'front': r[1], 'gloss': r[2], 'type': r[3], 'theme': r[4], 'stage': r[5]}
            for r in chunk
        ]
        try:
            result = call_api(base_url, model, key, PROMPT.replace('{items}', json.dumps(items, ensure_ascii=False)))
        except Exception as e:  # noqa: BLE001
            print(f'  批次 {i // args.batch + 1} 失败: {type(e).__name__} {e}', flush=True)
            continue
        by_id = {}
        for obj in result:
            if isinstance(obj, dict) and obj.get('id') and obj.get('en'):
                by_id[obj['id']] = obj
        for r in chunk:
            item_id, front = r[0], r[1]
            obj = by_id.get(item_id)
            if not obj:
                continue
            fh.write(json.dumps({
                'id': item_id, 'front': front,
                'en': str(obj['en']).strip(), 'cn': str(obj.get('cn', '')).strip(),
            }, ensure_ascii=False) + '\n')
            ok += 1
        fh.flush()
        print(f'  进度 {min(i + args.batch, len(todo))}/{len(todo)}  新增 {ok}', flush=True)
    fh.close()
    print(f'完成，累计新增 {ok} 条 -> {OUT}', flush=True)


if __name__ == '__main__':
    main()
