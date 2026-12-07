#!/usr/bin/env python3
"""全量语义审计：让 AI 逐条判断例句是否有语法错误、语义错位、翻译不符。
只读，不修改例句。输出 audit_report.jsonl（仅记录有问题的条目）。
"""
import argparse
import json
import re
import sqlite3
import time
import urllib.request
from pathlib import Path

BASE = Path.home() / 'Library/Application Support/com.zhiliao.app'
DB = BASE / 'zhiliao.db'
KEYS = BASE / 'ai_keys.json'
HERE = Path(__file__).parent
OUT = HERE / 'audit_report.jsonl'

SYSTEM = (
    'You are a strict English-teaching quality reviewer. '
    'You check example sentences for grammar errors, wrong word sense, and mistranslation. '
    'Output ONLY valid JSON.'
)

PROMPT = '''Review each vocabulary item below. Its example sentence and Chinese translation were AI-generated.
For each item, decide if the example is CORRECT. Flag it ONLY if there is a real problem:

- GRAMMAR: the English sentence has a grammar/spelling error, or unnatural structure a native speaker would not say.
- SENSE: the English sentence uses a DIFFERENT meaning than the given Chinese gloss. (e.g. gloss "book=书" but sentence "book a ticket" = 预订 → wrong sense)
- TRANSLATION: the Chinese translation does not match the English sentence.
- NO_TARGET: the target word/phrase is absent or used incorrectly.

Do NOT flag: correct inflections (spend→spent, make up→made up), fine stylistic differences, or concise but natural sentences.

Return ONE JSON object with a key "results" — an array with ONE entry per item, in the SAME order:
{"id": "...", "ok": true/false, "issue": "<GRAMMAR|SENSE|TRANSLATION|NO_TARGET or short description>", "fix": "<corrected English sentence, or empty if ok>"}
Set "ok": true for correct items with empty issue/fix.

Items:
{items}

Output the JSON object now.'''


def load_config():
    db = sqlite3.connect(f'file:{DB}?mode=ro', uri=True)
    row = db.execute('SELECT id,base_url,model FROM ai_providers WHERE is_active=1 LIMIT 1').fetchone()
    db.close()
    pid, url, model = row
    return url.rstrip('/'), model, json.load(open(KEYS, encoding='utf-8'))[pid]


def call(url, model, key, prompt, retries=3):
    body = {'model': model,
            'messages': [{'role': 'system', 'content': SYSTEM}, {'role': 'user', 'content': prompt}],
            'temperature': 0.2, 'max_tokens': 3600, 'response_format': {'type': 'json_object'}}
    if 'volces.com' in url:
        body['thinking'] = {'type': 'disabled'}
    for a in range(retries):
        try:
            req = urllib.request.Request(url + '/chat/completions', data=json.dumps(body).encode(),
                                         headers={'Content-Type': 'application/json', 'Authorization': 'Bearer ' + key})
            raw = json.loads(urllib.request.urlopen(req, timeout=90).read())
            c = raw['choices'][0]['message'].get('content', '').strip()
            if c.startswith('```'):
                c = re.sub(r'^```(?:json)?\s*', '', c); c = re.sub(r'\s*```$', '', c)
            obj = json.loads(c)
            for v in obj.values():
                if isinstance(v, list):
                    return v
            raise ValueError('无数组')
        except Exception as e:  # noqa: BLE001
            if a == retries - 1:
                raise
            time.sleep(2 * (a + 1))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--batch', type=int, default=25)
    ap.add_argument('--limit', type=int, default=0)
    args = ap.parse_args()

    url, model, key = load_config()
    db = sqlite3.connect(f'file:{DB}?mode=ro', uri=True)
    rows = db.execute('SELECT id,front,back,example,example_cn,type,theme,stage FROM vocab_items').fetchall()
    db.close()
    if args.limit:
        rows = rows[:args.limit]

    # 已审计 id（含 ok 的）从 audit_done.json 读回，支持断点续传
    done_file = HERE / 'audit_done.json'
    audited = set(json.load(open(done_file, encoding='utf-8'))) if done_file.exists() else set()
    todo = [r for r in rows if r[0] not in audited]
    print(f'待审计 {len(todo)} 条 / 模型 {model}', flush=True)

    fh = open(OUT, 'a', encoding='utf-8')
    flagged = 0
    for i in range(0, len(todo), args.batch):
        chunk = todo[i:i + args.batch]
        items = [{'id': r[0], 'word': r[1], 'gloss': r[2], 'en': r[3], 'cn': r[4], 'type': r[5], 'stage': r[7]} for r in chunk]
        try:
            res = call(url, model, key, PROMPT.replace('{items}', json.dumps(items, ensure_ascii=False)))
        except Exception as e:  # noqa: BLE001
            print(f'  批次 {i // args.batch + 1} 失败: {type(e).__name__} {e}', flush=True)
            continue
        for obj in res:
            if not isinstance(obj, dict) or not obj.get('id') or obj.get('ok') is True:
                continue
            issue = str(obj.get('issue', ''))
            # 只记录非 ok 的；但要把 ok 项也记入 done —— 写一条 ok 标记
            rec = {'id': obj['id'], 'ok': False, 'issue': issue, 'fix': str(obj.get('fix', ''))}
            fh.write(json.dumps(rec, ensure_ascii=False) + '\n')
            flagged += 1
        # 把本批所有 id 记为已处理（无论 ok 与否），写轻量标记到单独文件
        fh.flush()
        with open(HERE / 'audit_done.json', 'w', encoding='utf-8') as df:
            json.dump(sorted(audited | {r[0] for r in chunk}), df)
        audited |= {r[0] for r in chunk}
        print(f'  进度 {min(i + args.batch, len(todo))}/{len(todo)}  累计疑似问题 {flagged}', flush=True)
    fh.close()
    print(f'审计完成，疑似问题 {flagged} 条 -> {OUT}', flush=True)


if __name__ == '__main__':
    main()
