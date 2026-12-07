#!/usr/bin/env python3
"""把 examples_ai.jsonl 的例句固化到两处：
  1. vocab_seed.tsv 扩展为 7 列（Front/Back/Stage/Type/Theme/Example/ExampleCn），供新装用户首次导入
  2. 本机现有数据库（按 id 更新 example/example_cn）

例句含 tab/换行会破坏 TSV，固化时做空白归一化。
"""
import json
import os
import re
import sqlite3
from pathlib import Path

HERE = Path(__file__).parent
SEED = HERE.parent / 'src-tauri' / 'resources' / 'vocab_seed.tsv'
AI = HERE / 'examples_ai.jsonl'
DB = Path.home() / 'Library/Application Support/com.zhiliao.app/zhiliao.db'


def clean(s):
    return re.sub(r'\s+', ' ', str(s)).strip()


def main():
    ai = {}
    for line in AI.read_text(encoding='utf-8').splitlines():
        try:
            r = json.loads(line)
            if r.get('en'):
                ai[r['id']] = (clean(r['en']), clean(r.get('cn', '')))
        except Exception:  # noqa: BLE001
            pass
    print(f'AI 例句 {len(ai)} 条')

    # --- 1. 固化到 seed（按 db.rs 相同的 id 算法定位行）---
    lines = SEED.read_text(encoding='utf-8').splitlines()
    out = [lines[0] + '\tExample\tExampleCn'] if lines else []
    stage = ''
    hit = 0
    for i, line in enumerate(lines):
        if i == 0:
            continue
        c = line.split('\t')
        if len(c) < 5:
            out.append(line)
            continue
        st = c[2].strip()
        if st in ('A1', 'A2', 'B1', 'B2'):
            stage = st
        sid = f'{stage}-{i:04d}'
        en, cn = ai.get(sid, ('', ''))
        if en:
            hit += 1
        # 已有 7 列时替换， otherwise 追加
        base = c[:5]
        out.append('\t'.join(base + [en, cn]))
    SEED.write_text('\n'.join(out) + '\n', encoding='utf-8')
    print(f'seed 写入例句 {hit}/{len(ai)} -> {SEED}')

    # --- 2. 更新本机数据库 ---
    conn = sqlite3.connect(DB)
    n = 0
    for sid, (en, cn) in ai.items():
        cur = conn.execute('UPDATE vocab_items SET example=?, example_cn=? WHERE id=?', (en, cn, sid))
        n += cur.rowcount
    conn.commit()
    left = conn.execute("SELECT COUNT(*) FROM vocab_items WHERE example LIKE '%meet or leave%' OR example LIKE 'This is a useful %' OR example LIKE 'We use \"%'").fetchone()[0]
    conn.close()
    print(f'本机数据库更新 {n} 条；残留模板例句 {left} 条')


if __name__ == '__main__':
    main()
