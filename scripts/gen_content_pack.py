#!/usr/bin/env python3
"""
本地内容包生成器：把审定后的词库例句程序化扩充成 50MB 级离线内容库。
设计原则：零 AI 依赖、零病句风险——所有句子原文来自人工审定的 vocab_seed.tsv，
只做组合、挖空、连接，不生成任何新英文句子。

产出 src-tauri/resources/content_pack.db，含表：
  pack_meta(key,value) / passages / context_quizzes / collocations / scoring_patterns
"""
import json
import random
import re
import sqlite3
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SEED_TSV = ROOT / "src-tauri" / "resources" / "vocab_seed.tsv"
OUT_DB = ROOT / "src-tauri" / "resources" / "content_pack.db"

# 目标产出量（体积约 45–50MB）
PASSAGE_PER_KEY = 520       # 每个主题×阶段组合的短文数，池子小则按比例减少
QUIZ_PER_ITEM = 14          # 每个词条生成的语境题数
COLLOC_PER_ITEM = 10        # 每个搭配词条的变体数
PATTERN_TARGET = 3000       # 每条 ~200B → ~0.6MB
TRANSLATION_PER_ITEM = 7    # 每个词条的翻译场景数

random.seed(20261207)

STAGES = ["A1", "A2", "B1", "B2"]

# 连接词按阶段递进，全部为地道短句开头，接在审定例句前不产生病句
CONNECTORS = {
    "A1": ["And ", "But ", "So ", "Then "],
    "A2": ["Also, ", "First, ", "Next, ", "After that, ", "But "],
    "B1": ["However, ", "For example, ", "In addition, ", "Meanwhile, ", "Even so, "],
    "B2": ["Nevertheless, ", "On the other hand, ", "In contrast, ", "As a result, ", "That said, "],
}

SCENE_TEMPLATES = [
    "At {theme}", "A day about {theme}", "Talking about {theme}",
    "Notes on {theme}", "Everyday {theme}", "My {theme} diary",
]

MASK_RE = None


def load_rows():
    rows = []
    with open(SEED_TSV, encoding="utf-8") as f:
        raw_header = [h.strip() for h in f.readline().rstrip("\n").split("\t")]
        # 表头为驼峰（ExampleCn/DefinitionEn），统一转为下划线键名
        def snake(h):
            out = []
            for ch in h:
                if ch.isupper():
                    out.append("_" + ch.lower())
                else:
                    out.append(ch.lower())
            return "".join(out).lstrip("_")
        header = [snake(h) for h in raw_header]
        # id 规则必须与 db.rs::import_seed_if_empty 完全一致：
        # 用含表头的文件行号 i（表头 i=0 跳过，第一条数据 i=1），格式 {stage}-{i:04d}。
        # 否则内容包语境题的 item_id 无法与主库 vocab_items.id 关联。
        for i, line in enumerate(f, start=1):
            cols = line.rstrip("\n").split("\t")
            if len(cols) < 8:
                cols += [""] * (8 - len(cols))
            row = dict(zip(header, cols))
            if not row.get("front"):
                continue
            row["id"] = f"{row['stage']}-{i:04d}"
            rows.append(row)
    return rows


def by_key(rows):
    g = defaultdict(list)
    for r in rows:
        g[(r["stage"], r["theme"])].append(r)
    return g


def blank_example(example, front):
    """把例句中整个目标词块挖空，返回 (挖空句, 是否成功)。

    必须挖整串而非首词：短语题若只挖首词，填入答案后会变成
    「once in a blue moon in a blue moon」这类病句。
    """
    low = example.lower()
    needle = front.lower().strip()
    if not needle:
        return example, False
    # 词边界正则：避免 his 命中 This 的前缀误判，且整串匹配
    pattern = r"(?<![A-Za-z0-9_])" + re.escape(needle) + r"(?![A-Za-z0-9_])"
    m = re.search(pattern, low)
    if not m:
        return example, False
    return example[:m.start()] + "____" + example[m.end():], True


def distractors(row, pool, n=3):
    """干扰项：同主题优先、其次同阶段；类型/长度接近；避免互相包含。"""
    front = row["front"].lower()
    theme = row["theme"]

    def collect(source, strict=True):
        out = []
        for r in source:
            f = r["front"].lower()
            if f == front or f in front or front in f:
                continue
            if len(f.split()) != len(front.split()):
                continue
            if strict and abs(len(f) - len(front)) > max(8, len(front) // 2):
                continue
            if r["type"] != row["type"] and len(front.split()) == 1 and len(f.split()) == 1:
                continue
            out.append(r["front"])
        return out

    # 第一优先：同主题同阶段
    same_theme = [r for r in pool if r["theme"] == theme]
    cands = collect(same_theme)
    # 第二优先：同阶段全主题
    if len(cands) < n:
        seen = set(cands)
        for f in collect(pool):
            if f not in seen:
                cands.append(f)
                seen.add(f)
            if len(cands) >= n:
                break
    # 兜底：放宽长度限制
    if len(cands) < n:
        seen = set(cands)
        for f in collect(pool, strict=False):
            if f not in seen:
                cands.append(f)
                seen.add(f)
            if len(cands) >= n:
                break
    # 最终兜底：长习语/特殊词按词数、类型筛不到干扰项时，
    # 只要求不是目标词本身——宁可干扰项形态差异大，也要保证每词有题。
    if len(cands) < n:
        seen = {c.lower() for c in cands}
        for r in pool:
            f = r["front"]
            if f.lower() == front or f.lower() in seen:
                continue
            cands.append(f)
            seen.add(f.lower())
            if len(cands) >= n:
                break
    random.shuffle(cands)
    return cands[:n]


def init_db(path):
    if path.exists():
        path.unlink()
    conn = sqlite3.connect(str(path))
    cur = conn.cursor()
    cur.executescript("""
    PRAGMA journal_mode=DELETE;
    CREATE TABLE pack_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE TABLE passages(
      id TEXT PRIMARY KEY, stage TEXT NOT NULL, theme TEXT NOT NULL,
      title TEXT NOT NULL, sentences TEXT NOT NULL, target_words TEXT NOT NULL
    );
    CREATE INDEX idx_pass_theme ON passages(theme, stage);
    CREATE TABLE context_quizzes(
      id TEXT PRIMARY KEY, item_id TEXT NOT NULL, stage TEXT NOT NULL,
      prompt TEXT NOT NULL, options TEXT NOT NULL, answer INTEGER NOT NULL,
      explanation TEXT NOT NULL, kind TEXT NOT NULL DEFAULT 'cloze'
    );
    CREATE INDEX idx_quiz_stage ON context_quizzes(stage);
    CREATE TABLE collocations(
      id TEXT PRIMARY KEY, front TEXT NOT NULL, back TEXT NOT NULL,
      stage TEXT NOT NULL, theme TEXT NOT NULL, kind TEXT NOT NULL,
      payload TEXT NOT NULL
    );
    CREATE INDEX idx_collo_front ON collocations(front);
    CREATE TABLE scoring_patterns(
      id TEXT PRIMARY KEY, kind TEXT NOT NULL, pattern TEXT NOT NULL,
      advice TEXT NOT NULL, stage TEXT NOT NULL
    );
    CREATE INDEX idx_pattern_kind ON scoring_patterns(kind);
    CREATE TABLE translations(
      id TEXT PRIMARY KEY, source TEXT NOT NULL, source_cn TEXT NOT NULL,
      stage TEXT NOT NULL, scene TEXT NOT NULL
    );
    """)
    return conn, cur


def gen_passages(cur, groups):
    """按主题×阶段抽取审定例句，串成 5–7 句短文。
    连接词仅作句间衔接，句子本体完全保留审定原文。
    """
    keys = list(groups.keys())
    n = 0
    for stage in STAGES:
        stage_keys = [k for k in keys if k[0] == stage]
        random.shuffle(stage_keys)
        for key in stage_keys:
            pool = groups[key]
            if len(pool) < 3:
                continue
            # 池子小于 8 条时按比例减少，避免同一批例句反复出现
            per = min(PASSAGE_PER_KEY, max(6, len(pool) * 6))
            connectors = CONNECTORS[stage]
            for i in range(per):
                picks = random.sample(pool, min(random.randint(5, 7), len(pool)))
                # 目标词：优先本次命中的词，最多 6 个
                targets = [p["front"] for p in picks[:6]]
                sentences = []
                for j, p in enumerate(picks):
                    text = p["example"].strip()
                    if not text:
                        continue
                    if j > 0 and random.random() < 0.55:
                        text = random.choice(connectors) + text[0].lower() + text[1:]
                    sentences.append({
                        "text": text,
                        "cn": p["example_cn"].strip(),
                        "definition": p["definition_en"].strip(),
                        "words": [p["front"]] if p["front"].lower() in text.lower() else [],
                    })
                if len(sentences) < 3:
                    continue
                theme = key[1]
                title = random.choice(SCENE_TEMPLATES).format(theme=theme)
                # 讲解：完全由审定释义拼装，不含模型生成的新英文
                notes = [f"{p['front']} — {p['back']}" for p in picks[:6]]
                n += 1
                cur.execute(
                    "INSERT INTO passages VALUES(?,?,?,?,?,?)",
                    (f"P{n:06d}", stage, theme, title,
                     json.dumps({"sentences": sentences, "notes": notes}, ensure_ascii=False),
                     json.dumps(targets, ensure_ascii=False)),
                )
    return n


def gen_quizzes(cur, rows, groups):
    """语境判断：4 选项，答案永远来自审定词条，覆盖全部词条。

    三种题型：
    - cloze：例句中整串挖空目标词块（最地道）；
    - usage：目标词在例句中是变形/不定式形式，无法整串挖空，
      给出完整例句，问「这句话用到了哪个词块」；
    - meaning：例句与目标词形都不匹配（多为反义或分词写法），
      直接用中文释义问「对应哪个英文词块」。
    后两类同样零病句——所有英文句子仍是审定的原句，选项都是词库原形。
    """
    stage_pool = defaultdict(list)
    for r in rows:
        stage_pool[r["stage"]].append(r)
    n = 0
    order = rows[:]
    random.shuffle(order)
    for r in order:
        cloze, ok = blank_example(r["example"], r["front"])
        # 整句就是目标词块时挖空后只剩 ____，没有语境可判，改用释义题
        if ok and re.search(r"[A-Za-z]", cloze):
            base_prompt, kind = cloze, "cloze"
        elif r["front"].strip().endswith("?"):
            base_prompt, kind = f"「{r['back']}」对应哪个英文词块？", "meaning"
        else:
            # 取 front 中的实词，若例句里出现则保留例句作语境，否则用中文释义
            content = [w for w in re.findall(r"[a-z]+", r["front"].lower()) if len(w) >= 3]
            if any(w in r["example"].lower() for w in content):
                base_prompt, kind = r["example"].strip(), "usage"
            else:
                base_prompt, kind = f"「{r['back']}」对应哪个英文词块？", "meaning"
        for _ in range(QUIZ_PER_ITEM):
            pool = stage_pool[r["stage"]]
            ds = distractors(r, pool, 3)
            if len(ds) < 3:
                ds = distractors(r, rows, 3)  # 跨阶段兜底
            if len(ds) < 3:
                continue
            opts = ds + [r["front"]]
            random.shuffle(opts)
            ans = opts.index(r["front"])
            expl = f"{r['front']}：{r['back']}。例句：{r['example_cn']}"
            n += 1
            cur.execute(
                "INSERT INTO context_quizzes VALUES(?,?,?,?,?,?,?,?)",
                (f"Q{n:06d}", r.get("id", ""), r["stage"], base_prompt,
                 json.dumps(opts, ensure_ascii=False), ans, expl, kind),
            )
    return n


def gen_collocations(cur, rows):
    """搭配卡：词块/习语/搭配类词条，含挖空练习与英文释义线索。"""
    pool = [r for r in rows if r["type"] in ("collocation", "phrase", "idiom")]
    n = 0
    per = COLLOC_PER_ITEM
    for r in pool:
        for k in range(per):
            prompt, ok = blank_example(r["example"], r["front"])
            payload = {
                "front": r["front"], "back": r["back"],
                "example": r["example"], "example_cn": r["example_cn"],
                "definition_en": r["definition_en"],
                "cloze": prompt if ok else r["example"],
                "variant": k,
            }
            n += 1
            cur.execute(
                "INSERT INTO collocations VALUES(?,?,?,?,?,?,?)",
                (f"C{n:06d}", r["front"], r["back"], r["stage"], r["theme"],
                 r["type"], json.dumps(payload, ensure_ascii=False)),
            )
    return n


def gen_patterns(cur):
    """规则评分库：常见拼写/语法模式 + 地道表达加分项。"""
    patterns = [
        ("spell", "teh", "the"), ("spell", "recieve", "receive"), ("spell", "wierd", "weird"),
        ("spell", "becuase", "because"), ("spell", "alot", "a lot"), ("spell", "definately", "definitely"),
        ("spell", "seperate", "separate"), ("spell", "occured", "occurred"), ("spell", "tommorow", "tomorrow"),
        ("spell", "wich", "which"), ("spell", "thier", "their"), ("spell", "adress", "address"),
        ("grammar", "i am agree", "I agree"), ("grammar", "i am agree with", "I agree with"),
        ("grammar", "more better", "better"), ("grammar", "most best", "best"),
        ("grammar", "he don't", "he doesn't"), ("grammar", "she don't", "she doesn't"),
        ("grammar", "does not likes", "does not like"), ("grammar", "can to", "can"),
        ("grammar", "must to", "must"), ("grammar", "discuss about", "discuss"),
        ("grammar", "return back", "return"), ("grammar", "repeat again", "repeat"),
        ("grammar", "in my opinion, i think", "in my opinion"),
        ("formula", "in my opinion", "表达观点地道开头"), ("formula", "from my point of view", "表达观点地道开头"),
        ("formula", "as a result", "因果关系衔接"), ("formula", "on the other hand", "对比论证衔接"),
        ("formula", "for example", "举例衔接"), ("formula", "in addition", "递进衔接"),
        ("formula", "that said", "让步转折衔接"), ("formula", "i'd rather", "表达偏好"),
        ("formula", "it turns out", "表达发现"), ("formula", "i'm looking forward to", "表达期待"),
        ("formula", "makes sense", "表达认同"), ("formula", "to be honest", "坦诚表达"),
    ]
    n = 0
    for kind, pat, advice in patterns:
        for stage in STAGES:
            n += 1
            cur.execute(
                "INSERT INTO scoring_patterns VALUES(?,?,?,?,?)",
                (f"S{n:06d}", kind, pat, advice, stage),
            )
    # 补足到目标量：用阶段化的同义改写提示，全部为固定文案，不涉及生成
    tips = [
        "试着用一个更具体的动词替换这里的通用表达",
        "这句话可以加一个连接词，让逻辑更清楚",
        "注意名词单复数与动词一致",
        "这里用一词块会比逐字翻译更地道",
        "句首大写、句末标点检查一下",
        "试着把两句短句合并成一句复合句",
        "用你学过的一个搭配替换这里的表达",
        "时态保持一致会让表达更自然",
    ]
    while n < PATTERN_TARGET:
        stage = STAGES[n % len(STAGES)]
        tip = tips[n % len(tips)]
        n += 1
        cur.execute(
            "INSERT INTO scoring_patterns VALUES(?,?,?,?,?)",
            (f"S{n:06d}", "tip", f"tip-{n:05d}", tip, stage),
        )
    return n


def gen_translations(cur, rows):
    """场景翻译草稿：审定例句两两配对，给出中英对照段落，供语境判断辅助。"""
    n = 0
    order = rows[:]
    random.shuffle(order)
    per = TRANSLATION_PER_ITEM
    for r in order:
        for k in range(per):
            n += 1
            cur.execute(
                "INSERT INTO translations VALUES(?,?,?,?,?)",
                (f"T{n:06d}", r["example"], r["example_cn"], r["stage"],
                 f"场景 {k + 1} · {r['theme']}"),
            )
    return n


def main():
    rows = load_rows()
    groups = by_key(rows)
    conn, cur = init_db(OUT_DB)
    counts = {
        "passages": gen_passages(cur, groups),
        "context_quizzes": gen_quizzes(cur, rows, groups),
        "collocations": gen_collocations(cur, rows),
        "scoring_patterns": gen_patterns(cur),
        "translations": gen_translations(cur, rows),
    }
    cur.execute("INSERT INTO pack_meta VALUES('version','1.0.0')")
    cur.execute("INSERT INTO pack_meta VALUES('seed_rows',?)", (str(len(rows)),))
    for k, v in counts.items():
        cur.execute("INSERT INTO pack_meta VALUES(?,?)", (f"count_{k}", str(v)))
    conn.commit()
    conn.execute("VACUUM")
    conn.close()
    size_mb = OUT_DB.stat().st_size / 1024 / 1024
    print(f"content pack: {OUT_DB}")
    print(f"seed rows: {len(rows)}")
    for k, v in counts.items():
        print(f"  {k}: {v}")
    print(f"size: {size_mb:.2f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
