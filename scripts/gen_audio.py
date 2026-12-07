#!/usr/bin/env python3
"""用 Edge TTS 为 2968 条生成发音 mp3，缓存到 src-tauri/resources/audio/。
音频文件名用 item id（stage-index），避免特殊字符问题。支持断点续跑。
"""
import asyncio, csv, os, sqlite3, sys

# 相对本脚本定位，便于 CI 复现（不依赖本机绝对路径）
HERE = os.path.dirname(os.path.abspath(__file__))
APP = os.path.dirname(HERE)                       # zhile-app/
WORKSPACE = os.path.dirname(APP)                  # 工作区根
SEED_TSV = os.path.join(APP, 'src-tauri', 'resources', 'vocab_seed.tsv')
AUDIO_DIR = os.path.join(APP, 'src-tauri', 'resources', 'audio')
DB = os.path.expanduser('~/Library/Application Support/com.zhiliao.app/zhiliao.db')
VOICE = 'en-US-JennyNeural'
RATE = '-8%'  # 略慢，适合学习者
BATCH = 40     # 每批并发数，避免被限流

def load_items():
    """优先从种子 TSV 读取（CI 可用）；回退到本机数据库。
    id 规则与 db::import_seed 一致：{stage}-{序号4位}，序号按阶段内顺序从 1 开始。
    """
    if os.path.exists(SEED_TSV):
        with open(SEED_TSV, encoding='utf-8-sig') as fh:
            rows = list(csv.reader(fh, delimiter='\t'))[1:]
        counters = {}
        items = []
        for r in rows:
            if len(r) < 2: continue
            stage = r[2]
            counters[stage] = counters.get(stage, 0) + 1
            items.append((f'{stage}-{counters[stage]:04d}', r[0]))
        return items
    conn = sqlite3.connect(DB)
    items = conn.execute('SELECT id, front FROM vocab_items ORDER BY id').fetchall()
    conn.close()
    return items

async def synth_one(sem, idx, item_id, text, retries=3):
    path = f'{AUDIO_DIR}/{item_id}.mp3'
    if os.path.exists(path) and os.path.getsize(path) > 500:
        return True
    async with sem:
        for attempt in range(retries):
            try:
                communicate = __import__('edge_tts').Communicate(text, VOICE, rate=RATE)
                await communicate.save(path)
                if os.path.getsize(path) > 500:
                    return True
            except Exception:
                if attempt < retries - 1:
                    await asyncio.sleep(1.5 * (attempt + 1))
        return False

async def main():
    os.makedirs(AUDIO_DIR, exist_ok=True)
    items = load_items()
    print(f'total {len(items)} items', flush=True)
    sem = asyncio.Semaphore(6)
    ok = fail = 0
    for start in range(0, len(items), BATCH):
        batch = items[start:start+BATCH]
        results = await asyncio.gather(*[
            synth_one(sem, i, iid, text) for i, (iid, text) in enumerate(batch)
        ])
        ok += sum(results); fail += len(results) - sum(results)
        done = min(start + BATCH, len(items))
        if done % 200 == 0 or done == len(items):
            print(f'  {done}/{len(items)}  ok={ok} fail={fail}', flush=True)
    print(f'DONE ok={ok} fail={fail}', flush=True)
    # 写回数据库 audio_path
    conn = sqlite3.connect(DB)
    written = 0
    for iid, _ in items:
        p = f'{AUDIO_DIR}/{iid}.mp3'
        if os.path.exists(p) and os.path.getsize(p) > 500:
            conn.execute('UPDATE vocab_items SET audio_path=? WHERE id=?', (f'audio/{iid}.mp3', iid))
            written += 1
    conn.commit(); conn.close()
    print(f'db audio_path written: {written}', flush=True)

if __name__ == '__main__':
    asyncio.run(main())
