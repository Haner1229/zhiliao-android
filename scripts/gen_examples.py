#!/usr/bin/env python3
"""回填词库例句与中文翻译（数据源优先级）。

数据源：
  1. examples_ai.jsonl（AI 生成的自然例句，权威数据源）
  2. 种子 vocab_seed.tsv 的第 6/7 列（预生成例句，从 AI 结果固化而来）

设计原则：不再使用规则模板兜底。规则模板会生成病句（a clothes / The sunny）
和语义错位句（问候语当成见面或告别），宁可留空并报错，也不生成错误内容。
新增词条必须先跑 scripts/gen_examples_ai.py 生成例句，再回填。

用法：python3 scripts/gen_examples.py [db路径]
"""
import json
import sqlite3
import sys
from pathlib import Path

HERE = Path(__file__).parent
AI_FILE = HERE / 'examples_ai.jsonl'
SEED_FILE = HERE.parent / 'src-tauri' / 'resources' / 'vocab_seed.tsv'


def load_ai():
    d = {}
    if AI_FILE.exists():
        for line in AI_FILE.read_text(encoding='utf-8').splitlines():
            try:
                r = json.loads(line)
                if r.get('en'):
                    d[r['id']] = (r['en'], r.get('cn', ''))
            except Exception:  # noqa: BLE001
                pass
    return d


def load_seed():
    """从 7 列种子读取 (id -> (example, example_cn))，id 用与 db.rs 相同的行号算法。"""
    d = {}
    if not SEED_FILE.exists():
        return d
    stage = ''
    for i, line in enumerate(SEED_FILE.read_text(encoding='utf-8').splitlines()):
        if i == 0:
            continue
        c = line.split('\t')
        if len(c) < 5:
            continue
        st = c[2].strip()
        if st in ('A1', 'A2', 'B1', 'B2'):
            stage = st
        sid = f'{stage}-{i:04d}'
        if len(c) >= 7 and c[5].strip():
            d[sid] = (c[5].strip(), c[6].strip())
    return d


def main():
    db = Path(sys.argv[1]) if len(sys.argv) > 1 else Path.home() / 'Library/Application Support/com.zhiliao.app/zhiliao.db'
    conn = sqlite3.connect(db)
    ai = load_ai()
    seed = load_seed()
    rows = conn.execute('SELECT id,front,back,type,theme FROM vocab_items').fetchall()
    n_ai = n_seed = 0
    missing = []
    for item_id, front, back, typ, theme in rows:
        if item_id in ai:
            en, cn = ai[item_id]
            n_ai += 1
        elif item_id in seed:
            en, cn = seed[item_id]
            n_seed += 1
        else:
            missing.append((item_id, front))
            continue
        conn.execute('UPDATE vocab_items SET example=?, example_cn=? WHERE id=?', (en, cn, item_id))
    conn.commit()
    print(f'例句回填完成: AI {n_ai} / 种子 {n_seed} / 缺失 {len(missing)}')
    if missing:
        print('以下词条缺少例句，请先运行 scripts/gen_examples_ai.py：')
        for item_id, front in missing[:40]:
            print(f'  {item_id}  {front}')
        if len(missing) > 40:
            print(f'  ... 另有 {len(missing) - 40} 条')
        sys.exit(2)


if __name__ == '__main__':
    main()
