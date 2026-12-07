#!/usr/bin/env python3
"""生成 family_id 与 pos：WordNet 词族归并 + 词性标注。
- 单词：用 WordNet lemma 的 family（同 stem 的派生词归为一族），pos 取首选词性
- 词组/搭配/习语：按核心词派生族，或按 front 规范化哈希
"""
import re, sqlite3, hashlib
from nltk.corpus import wordnet as wn

DB = '/Users/haner/Library/Application Support/com.zhiliao.app/zhiliao.db'

# 不规则/文献派生映射：把 analyze/analysis/analyst 这类同族词归一化到同一词根
IRREGULAR = {
    'analysis':'analy', 'analyses':'analy', 'analyst':'analy', 'analyze':'analy', 'analysed':'analy', 'analyzed':'analy',
    'decision':'decid', 'decide':'decid', 'decides':'decid', 'decided':'decid',
    'production':'produc', 'produce':'produc', 'product':'produc', 'productive':'produc',
    'information':'inform', 'inform':'inform', 'informed':'inform', 'informative':'inform',
    'communication':'communicat', 'communicate':'communicat', 'communication':'communicat',
    'success':'succeed', 'successful':'succeed', 'successfully':'succeed',
    'difference':'differ', 'different':'differ', 'differently':'differ',
    'importance':'important', 'importantly':'important',
    ' preparation':'prepar', 'prepare':'prepar', 'preparation':'prepar',
    'description':'describ', 'describe':'describ', 'descriptive':'describ',
    'political':'polit', 'politics':'polit', 'politician':'polit',
    'science':'scien', 'scientific':'scien', 'scientist':'scien',
    'technology':'techn', 'technical':'techn', 'technician':'techn',
}

def stem(w):
    """词干归一：不规则映射优先，再剥常见派生后缀。"""
    w = w.lower().strip()
    if w in IRREGULAR:
        return IRREGULAR[w]
    for suf, rep in [('ies','y'), ('ingly',''), ('edly',''), ('ments','ment'), ('ment',''),
                     ('ations','ation'), ('ation',''), ('ities','ity'), ('ity',''),
                     ('ously','ous'), ('ous',''), ('fully','ful'), ('ful',''),
                     ('ization','ize'), ('ise',''), ('ize',''),
                     ('less',''), ('ness',''), ('ing',''), ('ed',''), ('es',''), ('s','')]:
        if w.endswith(suf) and len(w) - len(suf) >= 3:
            return w[:-len(suf)] + rep
    return w

def get_pos(word):
    syns = wn.synsets(word.replace(' ', '_'))
    if not syns:
        # 按词形启发式
        if word.endswith(('ly',)): return 'adv'
        if word.endswith(('tion','ment','ness','ity','ance','ence','ship','hood')): return 'n'
        if word.endswith(('ous','ful','less','able','ible','ive','al')): return 'adj'
        if word.endswith(('ize','ise','ify','ate')): return 'v'
        return 'x'  # 功能词/未知
    m = {'n':'n','v':'v','a':'adj','s':'adj','r':'adv'}
    return m.get(syns[0].pos(), 'x')

def family_id(front, typ, pos):
    words = re.findall(r"[a-zA-Z']+", front.lower())
    if not words:
        return 'fam-' + hashlib.md5(front.encode()).hexdigest()[:8]
    # 取最长实词的 stem 作为族键（避免 the/a 等虚词）
    content = [w for w in words if w not in ('to','a','an','the','of','in','on','at','for','with','and','or','be','is','are')]
    if not content: content = words
    key = stem(max(content, key=len))
    return 'fam-' + hashlib.md5(key.encode()).hexdigest()[:8]

def main():
    conn = sqlite3.connect(DB)
    rows = conn.execute('SELECT id, front, type from vocab_items').fetchall()
    npos = nfam = 0
    fams = set()
    for iid, front, typ in rows:
        pos = get_pos(front)
        fid = family_id(front, typ, pos)
        fams.add(fid)
        conn.execute('UPDATE vocab_items SET pos=?, family_id=? WHERE id=?', (pos, fid, iid))
        npos += 1; nfam += 1
    conn.commit()
    print(f'tagged pos/family for {npos} items, {len(fams)} unique families')
    # 抽检
    for r in conn.execute('SELECT front,pos,family_id FROM vocab_items WHERE front IN ("analyze","analysis","analyst","beautiful","beautifully")'):
        print(' ', r)
    conn.close()

if __name__ == '__main__':
    main()
