#!/usr/bin/env python3
"""人工逐条审计后的修复（AI 额度用尽，改为我介入）：
  1. 3 条真实病句/搭配错误
  2. 61 条中文翻译的半角逗号 -> 全角逗号
同步三处：examples_ai.jsonl / vocab_seed.tsv / 本机数据库。
"""
import json
import re
import sqlite3
from pathlib import Path

HERE = Path(__file__).parent
AI = HERE / 'examples_ai.jsonl'
SEED = HERE.parent / 'src-tauri' / 'resources' / 'vocab_seed.tsv'
DB = Path.home() / 'Library/Application Support/com.zhiliao.app/zhiliao.db'

# (front, 修正英文, 修正中文) —— 仅真病句
REAL_FIXES = [
    ('to be thrown off guard', 'The alarm caught the guards off guard.', '警报响起时，警卫们猝不及防。'),
    ('to be knocked dead', 'The audience was knocked out by her performance.', '观众被她的表演深深震撼。'),
    ('to be vain', 'All our efforts to save the shop were in vain.', '我们为挽救这家店所做的努力都白费了。'),
]


def main():
    db = sqlite3.connect(DB)
    # 精确按 front 取 id
    fixes = {}
    for word, en, cn in REAL_FIXES:
        row = db.execute('SELECT id FROM vocab_items WHERE front=?', (word,)).fetchone()
        if row:
            fixes[row[0]] = (en, cn)
            print(f'病句修复: {word} ({row[0]})')
        else:
            print(f'警告: 未找到 {word}')

    # 半角逗号 -> 全角：从现有例句数据收集所有含半角逗号的中文
    # （以数据库当前值为准，避免 AI 源文件与库不一致）
    comma_rows = db.execute("SELECT id,example_cn FROM vocab_items WHERE example_cn LIKE '%,%'").fetchall()
    comma_fixes = {sid: cn.replace(',', '，') for sid, cn in comma_rows}
    print(f'半角逗号修正: {len(comma_fixes)} 条')

    all_fixes = {**comma_fixes, **fixes}  # 病句修复覆盖逗号修正

    # 1. AI 源
    lines = AI.read_text(encoding='utf-8').splitlines()
    out = []
    for line in lines:
        r = json.loads(line)
        v = all_fixes.get(r['id'])
        if v is not None:
            if isinstance(v, tuple):
                r['en'], r['cn'] = v
            else:
                r['cn'] = v
        out.append(json.dumps(r, ensure_ascii=False))
    AI.write_text('\n'.join(out) + '\n', encoding='utf-8')

    # 2. seed
    seed_lines = SEED.read_text(encoding='utf-8').splitlines()
    out = [seed_lines[0]]
    stage = ''
    for i, line in enumerate(seed_lines):
        if i == 0:
            continue
        c = line.split('\t')
        if len(c) < 7:
            out.append(line); continue
        st = c[2].strip()
        if st in ('A1', 'A2', 'B1', 'B2'):
            stage = st
        sid = f'{stage}-{i:04d}'
        if sid in all_fixes:
            v = all_fixes[sid]
            if isinstance(v, tuple):
                c[5], c[6] = v
            else:
                c[6] = v
        out.append('\t'.join(c))
    SEED.write_text('\n'.join(out) + '\n', encoding='utf-8')

    # 3. 本机库
    for sid, v in all_fixes.items():
        if isinstance(v, tuple):
            db.execute('UPDATE vocab_items SET example=?, example_cn=? WHERE id=?', (v[0], v[1], sid))
        else:
            db.execute('UPDATE vocab_items SET example_cn=? WHERE id=?', (v, sid))
    db.commit()
    left = db.execute("SELECT COUNT(*) FROM vocab_items WHERE example_cn LIKE '%,%'").fetchone()[0]
    db.close()
    print(f'三处数据源已同步；剩余半角逗号 {left} 条')


if __name__ == '__main__':
    main()
