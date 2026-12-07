#!/usr/bin/env python3
"""P0.3 英文释义重写（第一批）：把中文 back 翻译为英文释义。
AI 额度用尽时的离线替代路径：MyMemory 翻译 + 规则规范化 + 缓存。
输出 scripts/definitions_v2.jsonl，后续由 apply_definitions_v2.py 写回。
"""
import csv, json, sqlite3, time, urllib.parse, urllib.request
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

ROOT = Path('/Users/haner/WorkBuddy/2026-12-05-13-42-43')
DB = Path('/Users/haner/Library/Application Support/com.zhiliao.app/zhiliao.db')
OUT = ROOT / 'zhile-app/scripts/definitions_v2.jsonl'
CACHE = ROOT / 'zhile-app/scripts/translation_cache.json'

API = 'https://api.mymemory.translated.net/get?q={}&langpair=zh-CN|en'


def load_bad():
    conn = sqlite3.connect(DB)
    rows = conn.execute('SELECT id,front,back,definition_en,type FROM vocab_items').fetchall()
    conn.close()
    cnt = Counter(r[3] for r in rows)
    generic = {d for d, n in cnt.items() if n >= 2}
    return [r for r in rows if r[3] in generic or not r[3]]


def translate(text):
    url = API.format(urllib.parse.quote(text))
    req = urllib.request.Request(url, headers={'User-Agent': 'Mozilla/5.0 zhiliao-definitions/1.0'})
    with urllib.request.urlopen(req, timeout=12) as resp:
        data = json.load(resp)
    if data.get('responseStatus') != 200:
        raise RuntimeError(str(data.get('responseDetails')))
    return data['responseData']['translatedText'].strip()


def normalize(s):
    s = s.replace('\u3000', ' ').strip()
    for old in ['。', '.', '！', '？', '，']:
        if s.endswith(old):
            s = s[:-1].strip()
    s = s.replace('...', 'something').replace('…', 'something')
    s = ' '.join(s.split())
    return s


def main():
    bad = load_bad()
    backs = sorted({r[2] for r in bad})
    cache = json.loads(CACHE.read_text()) if CACHE.exists() else {}
    todo = [b for b in backs if b not in cache]
    print(f'need {len(bad)} rows, {len(backs)} unique backs, {len(todo)} to translate', flush=True)
    with ThreadPoolExecutor(max_workers=10) as ex:
        futs = {ex.submit(translate, b): b for b in todo}
        for i, fut in enumerate(as_completed(futs), 1):
            b = futs[fut]
            try:
                cache[b] = fut.result()
            except Exception as e:
                cache[b] = ''
                print(f'  fail {b}: {str(e)[:60]}', flush=True)
            if i % 200 == 0:
                print(f'  translated {i}/{len(todo)}', flush=True)
                CACHE.write_text(json.dumps(cache, ensure_ascii=False, indent=1))
    CACHE.write_text(json.dumps(cache, ensure_ascii=False, indent=1))

    count = 0
    with OUT.open('w', encoding='utf-8') as fh:
        for item_id, front, back, old, typ in bad:
            raw = normalize(cache.get(back, ''))
            if not raw:
                continue
            # 形如 "Drop Out" 与词条本身完全相同 => 没有新增信息，留给人工覆盖
            definition = raw
            fh.write(json.dumps({
                'id': item_id, 'front': front, 'back': back, 'type': typ,
                'old': old, 'definition': definition,
                'needs_review': definition.lower() == front.lower() or len(definition) < 6,
            }, ensure_ascii=False) + '\n')
            count += 1
    print(f'wrote {count} definitions to {OUT}', flush=True)
    flagged = sum(1 for _ in OUT.open() if json.loads(_).get('needs_review'))
    print(f'flagged for manual review: {flagged}', flush=True)


if __name__ == '__main__':
    main()
