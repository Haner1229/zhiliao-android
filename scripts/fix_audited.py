#!/usr/bin/env python3
"""修复语义审计确认为真问题的例句，同步三处数据源：
examples_ai.jsonl / vocab_seed.tsv / 本机数据库。
"""
import json
import re
import sqlite3
from pathlib import Path

HERE = Path(__file__).parent
AI = HERE / 'examples_ai.jsonl'
SEED = HERE.parent / 'src-tauri' / 'resources' / 'vocab_seed.tsv'
DB = Path.home() / 'Library/Application Support/com.zhiliao.app/zhiliao.db'

# id -> (修正后的英文, 修正后的中文)
FIXES = {
    'A1-0187': ('My brother is in Grade Five.', '我哥哥上五年级。'),      # grade 大写
    'A1-0476': ('Can you give me directions to the bank?', '你能告诉我去银行怎么走吗？'),  # directions
    'A1-0532': ('The cut on his arm got infected.', '他手臂上的伤口感染了。'),  # 地道表达
    'A2-0063': ('Pollution from the factory damaged the river badly.', '工厂的污染严重破坏了这条河。'),  # 拼写 damage d
    'A2-0195': ('Good news — the shoes are back in stock in your size.', '好消息——你的尺码的鞋又补货了。'),  # out of stock 语境
    'B1-0088': ('The road was blocked, so we arrived late.', '道路被堵了，所以我们迟到了。'),  # so consequently
    'B1-0142': ('He was so tired that he fell asleep at dinner.', '他太累了，晚饭时都睡着了。'),  # 嵌套 so...that
    'B1-0260': ('Speak of the devil — we were just talking about you!', '说曹操曹操到——我们刚才还说到你！'),  # 习语固定搭配
}


def clean(s):
    return re.sub(r'\s+', ' ', s).strip()


def main():
    # 按 front 反查 id，避免硬编码 id 记错
    db = sqlite3.connect(f'file:{DB}?mode=ro', uri=True)
    by_word = {}
    for word, in db.execute("SELECT front FROM vocab_items WHERE front IN ('grade','direction','infection','damage','out of stock','consequently','to the extent that','talk of the devil')"):
        by_word[word] = db.execute('SELECT id FROM vocab_items WHERE front=? LIMIT 1', (word,)).fetchone()[0]
    db.close()
    print('词 -> id:', by_word)

    fixes = {}
    mapping = {
        'grade': ('My brother is in Grade Five.', '我哥哥上五年级。'),
        'direction': ('Can you give me directions to the bank?', '你能告诉我去银行怎么走吗？'),
        'infection': ('The cut on his arm got infected.', '他手臂上的伤口感染了。'),
        'damage': ('Pollution from the factory damaged the river badly.', '工厂的污染严重破坏了这条河。'),
        'out of stock': ('Good news — the shoes are back in stock in your size.', '好消息——你的尺码的鞋又补货了。'),
        'consequently': ('The road was blocked, so we arrived late.', '道路被堵了，所以我们迟到了。'),
        'to the extent that': ('He was so tired that he fell asleep at dinner.', '他太累了，晚饭时都睡着了。'),
        'talk of the devil': ('Speak of the devil — we were just talking about you!', '说曹操曹操到——我们刚才还说到你！'),
    }
    for word, (en, cn) in mapping.items():
        if word in by_word:
            fixes[by_word[word]] = (en, cn)
    print(f'待修 {len(fixes)} 条')

    # 1. AI 源文件
    lines = AI.read_text(encoding='utf-8').splitlines()
    out = []
    for line in lines:
        r = json.loads(line)
        if r['id'] in fixes:
            r['en'], r['cn'] = fixes[r['id']]
        out.append(json.dumps(r, ensure_ascii=False))
    AI.write_text('\n'.join(out) + '\n', encoding='utf-8')

    # 2. seed（按行号算法定位）
    lines = SEED.read_text(encoding='utf-8').splitlines()
    out = [lines[0]]
    stage = ''
    for i, line in enumerate(lines):
        if i == 0:
            continue
        c = line.split('\t')
        if len(c) < 7:
            out.append(line); continue
        st = c[2].strip()
        if st in ('A1', 'A2', 'B1', 'B2'):
            stage = st
        sid = f'{stage}-{i:04d}'
        if sid in fixes:
            c[5], c[6] = clean(fixes[sid][0]), clean(fixes[sid][1])
        out.append('\t'.join(c))
    SEED.write_text('\n'.join(out) + '\n', encoding='utf-8')

    # 3. 本机库
    conn = sqlite3.connect(DB)
    for sid, (en, cn) in fixes.items():
        conn.execute('UPDATE vocab_items SET example=?, example_cn=? WHERE id=?', (clean(en), clean(cn), sid))
    conn.commit()
    conn.close()
    print('三处数据源已同步修复')


if __name__ == '__main__':
    main()
