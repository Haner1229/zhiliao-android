#!/usr/bin/env python3
"""校验 AI 例句质量：条数、模板残留、目标词命中、疑难词场景。"""
import json
import re
import sqlite3
from pathlib import Path

HERE = Path(__file__).parent
AI = HERE / 'examples_ai.jsonl'
DB = Path.home() / 'Library/Application Support/com.zhiliao.app/zhiliao.db'

BAD_PATTERNS = ['meet or leave', 'This is a useful', 'We use "', 'People say "', 'Try to use "']


def main():
    ex = {}
    for line in AI.read_text(encoding='utf-8').splitlines():
        try:
            r = json.loads(line)
            ex[r['id']] = r
        except Exception:  # noqa: BLE001
            pass
    db = sqlite3.connect(f'file:{DB}?mode=ro', uri=True)
    total = db.execute('SELECT COUNT(*) FROM vocab_items').fetchone()[0]
    print(f'词库 {total} 条 / 例句 {len(ex)} 条 / 覆盖 {len(ex)/total*100:.1f}%')

    missing = [r[0] for r in db.execute('SELECT id FROM vocab_items') if r[0] not in ex]
    print(f'缺失 {len(missing)} 条:', missing[:10])

    # 模板残留
    residue = [(r['front'], r['en']) for r in ex.values() if any(p in r['en'] for p in BAD_PATTERNS)]
    print(f'模板残留 {len(residue)} 条:', residue[:5])

    # 目标词命中（word/短语应出现在例句中，允许屈折变化做宽松匹配）
    nohit = []
    for r in ex.values():
        w = r['front'].lower().strip()
        s = r['en'].lower()
        if w in s:
            continue
        # 宽松：取短语首个实词 / 去词尾
        parts = [p for p in re.split(r'[\s\-]+', w) if len(p) > 2]
        if parts and any(p[:5] in s for p in parts):
            continue
        nohit.append((r['front'], r['en']))
    print(f'目标词未明显命中 {len(nohit)} 条:', nohit[:15])

    # 疑难场景抽查
    print('\n=== 问候/告别场景抽查 ===')
    rows = db.execute("SELECT id,front FROM vocab_items WHERE theme='问候与告别'").fetchall()
    for sid, front in rows:
        if sid in ex:
            print(f'  {front:22} | {ex[sid]["en"]}')
    db.close()


if __name__ == '__main__':
    main()
