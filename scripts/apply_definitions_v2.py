#!/usr/bin/env python3
"""把人工审定的英文释义写回 SQLite 与词库种子（新增 DefinitionEn 列）。"""
import csv, sqlite3, sys
from pathlib import Path

ROOT = Path('/Users/haner/WorkBuddy/2026-12-05-13-42-43')
DB = Path('/Users/haner/Library/Application Support/com.zhiliao.app/zhiliao.db')
OVERRIDES = ROOT / 'zhile-app/scripts/definition_overrides.tsv'
SEED = ROOT / 'zhile-app/src-tauri/resources/vocab_seed.tsv'
BACKUP = ROOT / 'zhile-app/src-tauri/resources/vocab_seed.bak.tsv'


def load_overrides():
    out = {}
    for line in OVERRIDES.read_text(encoding='utf-8').splitlines():
        if not line.strip():
            continue
        parts = line.split('\t')
        if len(parts) != 2:
            raise SystemExit(f'malformed override line: {line[:80]}')
        item_id, definition = parts
        if item_id in out:
            raise SystemExit(f'duplicate id: {item_id}')
        out[item_id] = definition.strip()
    return out


def validate(overrides):
    bad = []
    for item_id, d in overrides.items():
        if not d or len(d) < 8 or len(d) > 220:
            bad.append((item_id, 'length', d))
        if any('\u4e00' <= ch <= '\u9fff' for ch in d):
            bad.append((item_id, 'chinese', d))
        if '<' in d or '>' in d or '&' in d or '\t' in d:
            bad.append((item_id, 'markup', d))
        if d.endswith(('.', '!', '?', ',', ';')):
            bad.append((item_id, 'trailing punctuation', d))
    if bad:
        for row in bad[:20]:
            print('BAD', row, file=sys.stderr)
        raise SystemExit(f'{len(bad)} invalid definitions')


def main():
    overrides = load_overrides()
    validate(overrides)
    conn = sqlite3.connect(DB)
    ids = {r[0] for r in conn.execute('SELECT id FROM vocab_items')}
    missing = set(overrides) - ids
    if missing:
        raise SystemExit(f'override ids not in DB: {sorted(missing)[:10]}')
    for item_id, definition in overrides.items():
        conn.execute('UPDATE vocab_items SET definition_en=? WHERE id=?', (definition, item_id))
    conn.commit()
    # 全量释义快照，用于写种子
    definitions = dict(conn.execute('SELECT id,definition_en FROM vocab_items'))
    empty = [k for k, v in definitions.items() if not v]
    if empty:
        raise SystemExit(f'empty definitions remain: {len(empty)}')
    conn.close()

    if not BACKUP.exists():
        BACKUP.write_bytes(SEED.read_bytes())
    lines = SEED.read_text(encoding='utf-8-sig').splitlines()
    header = lines[0].rstrip('\n')
    cols = header.split('\t')
    if 'DefinitionEn' not in cols:
        cols.append('DefinitionEn')
        header = '\t'.join(cols)
    out = [header]
    stage = ''
    seen = set()
    for line in lines[1:]:
        if not line.strip():
            continue
        parts = line.split('\t')
        while len(parts) < 7:
            parts.append('')
        if parts[2] in ('A1', 'A2', 'B1', 'B2'):
            stage = parts[2]
        item_id = f'{stage}-{len(seen) + 1:04d}'  # 与 db.rs 的导入编号规则一致
        seen.add(item_id)
        definition = definitions.get(item_id)
        if not definition:
            raise SystemExit(f'no definition for seed row {item_id}: {parts[0]}')
        parts = parts[:7] + [definition]
        out.append('\t'.join(parts))
    SEED.write_text('\n'.join(out) + '\n', encoding='utf-8')
    print(f'applied {len(overrides)} overrides; seed rows={len(out)-1} cols={len(cols)}')


if __name__ == '__main__':
    main()
