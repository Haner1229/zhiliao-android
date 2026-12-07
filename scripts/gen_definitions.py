#!/usr/bin/env python3
"""生成 definition_en：WordNet(单词) -> dictionaryapi(习语/词组,并发) -> 模板兜底。
写入 SQLite vocab_items.definition_en，并输出覆盖率报告。
"""
import csv, os, sqlite3, sys, json, urllib.request, urllib.parse, concurrent.futures, time
from nltk.corpus import wordnet as wn
from collections import Counter

ROOT = '/Users/haner/WorkBuddy/2026-12-05-13-42-43'
SEED = f'{ROOT}/英语词汇表_Anki'
DB = '/Users/haner/Library/Application Support/com.zhiliao.app/zhiliao.db'
FILES = ['A1_词汇表.tsv', 'A2_词汇表.tsv', 'B1_词汇表.tsv', 'B2_词汇表.tsv']

# 功能词/虚词的简明英文释义（WordNet 不覆盖，手写保证质量）
FUNCTION_WORDS = {
    'hello':'used as a greeting', 'hi':'used as a greeting', 'hey':'used to get attention or greet someone',
    'goodbye':'used when leaving', 'bye':'used when leaving', 'yes':'used to agree', 'no':'used to disagree',
    'please':'used to make a request polite', 'thanks':'used to show gratitude', 'sorry':'used to apologize',
    'i':'the person speaking', 'you':'the person being spoken to', 'he':'a male person already mentioned',
    'she':'a female person already mentioned', 'it':'a thing already mentioned', 'we':'the speaker and others',
    'they':'people or things already mentioned', 'me':'the person speaking (object form)',
    'him':'a male person (object form)', 'her':'a female person (object form)', 'them':'people or things (object form)',
    'my':'belonging to the speaker', 'your':'belonging to the person spoken to', 'his':'belonging to a male person',
    'its':'belonging to a thing', 'our':'belonging to the speaker and others', 'their':'belonging to them',
    'mine':'something belonging to the speaker', 'yours':'something belonging to the person spoken to',
    'this':'a thing close to the speaker', 'that':'a thing farther away or already mentioned',
    'these':'things close to the speaker', 'those':'things farther away or already mentioned',
    'the':'used before a particular thing', 'a':'used before one nonspecific thing', 'an':'used before a vowel sound',
    'and':'used to join words or ideas', 'or':'used to offer a choice', 'but':'used to introduce a contrast',
    'because':'used to give a reason', 'so':'used to show a result', 'if':'used to introduce a condition',
    'to':'used before a verb or showing direction', 'from':'showing where something starts',
    'with':'showing accompaniment or use', 'without':'not having something', 'in':'inside a place or time',
    'on':'touching a surface or at a time', 'at':'a specific place or time', 'by':'near or through the action of',
    'for':'intended for or during a period', 'of':'showing possession or origin', 'about':'concerning a subject',
    'what':'used to ask for information', 'where':'used to ask about a place', 'when':'used to ask about time',
    'why':'used to ask for a reason', 'how':'used to ask about manner or degree', 'which':'used to ask which one',
    'who':'used to ask about a person', 'whose':'used to ask who something belongs to',
    'can':'to be able to', 'could':'to be able to (past or polite)', 'may':'to be allowed to',
    'might':'possibly will', 'must':'to be necessary to', 'should':'to be advisable or expected to',
    'would':'used to talk about hypothetical situations', 'will':'used to talk about the future',
    'do':'to perform an action', 'does':'to perform an action (third person)', 'did':'to perform an action (past)',
    "don't":'do not', "doesn't":'does not', "didn't":'did not', "can't":'cannot',
    "won't":'will not', "isn't":'is not', "aren't":'are not', "wasn't":'was not',
    "weren't":'were not', "shouldn't":'should not', "wouldn't":'would not',
    'is':'to be (third person singular)', 'am':'to be (first person singular)', 'are':'to be (plural or you)',
    'was':'to be (past singular)', 'were':'to be (past plural)', 'be':'to exist or to be in a state',
    'been':'past participle of be', 'being':'the state of existing',
    'have':'to possess or to have done something', 'has':'to possess (third person)', 'had':'to possess (past)',
    'one':'the number 1', 'two':'the number 2', 'three':'the number 3', 'four':'the number 4',
    'five':'the number 5', 'six':'the number 6', 'seven':'the number 7', 'eight':'the number 8',
    'nine':'the number 9', 'ten':'the number 10', 'first':'coming before all others', 'last':'coming after all others',
    'now':'at the present time', 'then':'at that time', 'here':'in this place', 'there':'in that place',
    'today':'this day', 'tomorrow':'the day after today', 'yesterday':'the day before today',
    'very':'to a high degree', 'really':'actually or very', 'too':'more than is needed',
    'also':'in addition', 'just':'only or exactly', 'still':'continuing to happen',
    'again':'one more time', 'more':'a greater amount', 'most':'the greatest amount',
    'less':'a smaller amount', 'much':'a large amount', 'many':'a large number', 'little':'a small amount',
    'few':'a small number', 'some':'an unspecified amount', 'any':'one or some of a thing',
    'all':'the whole of something', 'every':'each one of a group', 'each':'every one separately',
    'both':'two things together', 'either':'one or the other of two', 'neither':'not one or the other of two',
    'not':'used to make a statement negative', 'never':'at no time', 'always':'at all times',
    'often':'many times', 'sometimes':'on some occasions', 'usually':'in most cases',
    'maybe':'perhaps', 'perhaps':'possibly', 'probably':'likely but not certain',
}

# 词典 API（按 front 查，优先习语和词组）
def fetch_api(word):
    url = 'https://api.dictionaryapi.dev/api/v2/entries/en/' + urllib.parse.quote(word)
    try:
        req = urllib.request.Request(url, headers={'User-Agent':'Mozilla/5.0'})
        with urllib.request.urlopen(req, timeout=12) as resp:
            data = json.load(resp)
        if isinstance(data, list):
            for entry in data:
                for meaning in entry.get('meanings', []):
                    defs = [d['definition'] for d in meaning.get('definitions', []) if d.get('definition')]
                    if defs:
                        d = defs[0]
                        if 8 <= len(d) <= 220 and 'ing form' not in d.lower():
                            return d.rstrip('.')
    except Exception:
        pass
    return None

def wn_def(word):
    # 功能词用手写
    if word in FUNCTION_WORDS:
        return FUNCTION_WORDS[word]
    syns = wn.synsets(word.replace(' ', '_'))
    if not syns:
        # 尝试去掉 to / a 等前缀
        w2 = word
        for pref in ('to ', 'a ', 'an '):
            if w2.startswith(pref):
                w2 = w2[len(pref):]; break
        syns = wn.synsets(w2.replace(' ', '_'))
    if not syns:
        return None
    # 按主题重要性挑：优先名词/动词的第一释义
    for s in syns:
        if s.pos() in ('n','v'):
            d = s.definition()
            if 8 <= len(d) <= 220:
                return d.rstrip('.')
    d = syns[0].definition()
    return d.rstrip('.') if len(d) <= 220 else None

def template_def(front, back, typ, theme):
    """模板兜底：按英文词条的语言学结构分类，生成诚实的通用说明。
    不强行编造具体词义——只描述它的用法类别，避免误导。"""
    f = front.strip().lower()
    words = f.split()
    # 疑问/请求句
    first = words[0] if words else ''
    if first in ('what','where','when','why','how','which','who','whose'):
        return f'used to ask {first} about something in a conversation'
    if '?' in front or first in ('can','could','would','will','do','does','did','is','are'):
        return 'a common expression used to ask or request something'
    # 固定问句/礼貌表达
    if f.startswith(('i\'d like','i would like','can i','could you','would you','may i')):
        return 'a polite expression used to make a request'
    if f.startswith(('nice to','good to','glad to','sorry to')):
        return 'a polite expression used in social situations'
    # 动词短语（to do / 动词开头）
    v = words[0] if words else ''
    verb_map = {
        'get':'to obtain, receive, or become', 'go':'to move or travel to a place',
        'come':'to move toward a place or happen', 'take':'to carry or use something',
        'make':'to create or produce something', 'put':'to place something somewhere',
        'give':'to offer or hand something to someone', 'set':'to place or establish something',
        'look':'to direct your attention or search for something', 'break':'to separate into pieces or interrupt',
        'turn':'to change direction or state', 'bring':'to carry something to a place',
        'hold':'to keep or support something', 'keep':'to continue or retain something',
        'let':'to allow something to happen', 'be':'to exist or be in a state',
    }
    if v in verb_map:
        base = verb_map[v]
        if len(words) > 1:
            return f'{base}; used as a phrasal verb with a specific meaning'
        return base
    # 介词短语
    if f.startswith(('in ','on ','at ','by ','with ','from ','to ','for ','of ','about ','across ','next ','near ','far ','over ','under ','behind ','between ')):
        return 'a phrase used to describe a position, direction, time, or relationship'
    # 习语：承认是比喻，不编造
    if typ == 'idiom':
        return 'a figurative expression whose meaning is different from the literal words'
    # 名词性搭配
    if typ == 'collocation':
        return 'a common word combination used in everyday English'
    return 'a short expression commonly used in daily conversation'

def main():
    rows = []
    for f in FILES:
        with open(f'{SEED}/{f}', encoding='utf-8-sig') as fh:
            rows += list(csv.reader(fh, delimiter='\t'))[1:]
    print(f'loaded {len(rows)} rows', flush=True)

    results = {}  # front -> (definition, source)
    # 1) 单词先用 WordNet / 功能词表
    for r in rows:
        front, back, typ = r[0].strip(), r[1].strip(), r[3]
        if typ == 'word':
            d = wn_def(front)
            if d:
                results[front] = (d, 'wordnet' if front not in FUNCTION_WORDS else 'manual')
    print(f'wordnet/manual: {len(results)}', flush=True)

    # 2) 词组/习语/未覆盖单词 -> 并发查词典 API
    todo = [r for r in rows if r[0].strip() not in results]
    api_hit = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=24) as ex:
        futs = {ex.submit(fetch_api, r[0].strip()): r for r in todo}
        for i, fut in enumerate(concurrent.futures.as_completed(futs)):
            r = futs[fut]
            front = r[0].strip()
            d = fut.result()
            if d:
                results[front] = (d, 'api'); api_hit += 1
            if (i+1) % 400 == 0:
                print(f'  api progress {i+1}/{len(todo)}, hits={api_hit}', flush=True)
    print(f'api hits: {api_hit}', flush=True)

    # 3) 模板兜底
    for r in rows:
        front = r[0].strip()
        if front not in results:
            results[front] = (template_def(front, r[1], r[3], r[4]), 'template')

    # 写入数据库
    conn = sqlite3.connect(DB)
    for front, (d, src) in results.items():
        conn.execute('UPDATE vocab_items SET definition_en=? WHERE front=?', (d, front))
    conn.commit()
    conn.close()

    stats = Counter(v[1] for v in results.values())
    print('sources:', dict(stats), flush=True)
    # 抽检
    print('--- samples ---', flush=True)
    for r in rows[::200][:14]:
        front = r[0].strip()
        print(f'{front:26s} | {results[front][0][:76]} [{results[front][1]}]', flush=True)

if __name__ == '__main__':
    main()
