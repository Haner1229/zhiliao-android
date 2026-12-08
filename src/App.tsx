import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { convertFileSrc } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { api, TodayInfo, VocabItem, ReviewInfo, ContextQuiz, DefinitionQuiz } from './api';

type View = 'today' | 'learn' | 'train' | 'read' | 'output' | 'settings';
type TabKey = 'study' | 'apply' | 'mine';
type Appearance = 'auto' | 'light' | 'dark';

const TAB_OF_VIEW: Record<View, TabKey> = {
  today: 'study', learn: 'study', train: 'study',
  read: 'apply', output: 'apply', settings: 'mine',
};
const TAB_LABEL: Record<TabKey, string> = { study: '学习', apply: '应用', mine: '我的' };
const TAB_ICON: Record<TabKey, string> = {
  study: 'M4 5h16v14H4zM8 9h8M8 13h6',
  // 展开的书（book-open）：中缝 + 左右两页
  apply: 'M12 6.5C10.2 5.2 7.9 4.6 5 4.6v13.2c2.9 0 5.2.6 7 1.9 1.8-1.3 4.1-1.9 7-1.9V4.6c-2.9 0-5.2.6-7 1.9zM12 6.5v13.2',
  mine: 'M12 9a3 3 0 100 6 3 3 0 000-6zM19 12a7 7 0 00-.1-1l2-1.6-2-3.4-2.4 1a7 7 0 00-1.7-1L14.5 3h-5l-.3 2.9a7 7 0 00-1.7 1l-2.4-1-2 3.4 2 1.6a7 7 0 000 2l-2 1.6 2 3.4 2.4-1a7 7 0 001.7 1l.3 2.9h5l.3-2.9a7 7 0 001.7-1l2.4 1 2-3.4-2-1.6a7 7 0 00.1-1z',
};

// 品牌标记：定稿眨眼 logo 简化版
function BrandMark() {
  return (
    <div className="brand-mark" title="知了">
      <svg viewBox="0 0 512 512" xmlns="http://www.w3.org/2000/svg">
        <defs><linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#5B57D6"/><stop offset="1" stopColor="#3F3AA8"/>
        </linearGradient></defs>
        <rect width="512" height="512" fill="url(#bg)"/>
        <g transform="translate(256 256) scale(1.5) translate(-256 -283)">
          <rect x="138" y="176" width="80" height="92" rx="32" fill="#fff"/>
          <path d="M196 248 L222 288 L182 262 Z" fill="#fff"/>
          <path d="M300 230 Q334 198 368 230" stroke="#fff" strokeWidth="26" fill="none" strokeLinecap="round"/>
          <path d="M168 336 Q256 412 344 336" stroke="#fff" strokeWidth="24" fill="none" strokeLinecap="round"/>
        </g>
      </svg>
    </div>
  );
}

const icons: Record<string, string> = {
  today: 'M3 12l9-9 9 9M5 10v10h14V10',
  learn: 'M4 5h16v14H4zM8 9h8M8 13h6',
  train: 'M12 3v3M12 18v3M3 12h3M18 12h3M12 8a4 4 0 100 8 4 4 0 000-8z',
  read: 'M4 4h7a3 3 0 013 3v13a3 3 0 00-3-3H4zM20 4h-3a3 3 0 00-3 3v13a3 3 0 013-3h3z',
  output: 'M21 15a3 3 0 01-3 3H8l-5 3V6a3 3 0 013-3h12a3 3 0 013 3z',
  settings: 'M12 9a3 3 0 100 6 3 3 0 000-6zM19 12a7 7 0 00-.1-1l2-1.6-2-3.4-2.4 1a7 7 0 00-1.7-1L14.5 3h-5l-.3 2.9a7 7 0 00-1.7 1l-2.4-1-2 3.4 2 1.6a7 7 0 000 2l-2 1.6 2 3.4 2.4-1a7 7 0 001.7 1l.3 2.9h5l.3-2.9a7 7 0 001.7-1l2.4 1 2-3.4-2-1.6a7 7 0 00.1-1z',
  bank: 'M4 6h16v4H4zM4 12h16v4H4zM4 18h10v3H4z',
  target: 'M12 3a9 9 0 100 18 9 9 0 000-18zM12 7a5 5 0 100 10 5 5 0 000-10zM12 11a1 1 0 100 2 1 1 0 000-2z',
  chart: 'M4 20V10M10 20V4M16 20v-7M22 20H2',
};
function Icon({ name }: { name: string }) {
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round"><path d={icons[name]} /></svg>;
}

// 底部三栏导航（学习 / 应用 / 我的）
function TabBar({ active, onChange }: { active: TabKey; onChange: (t: TabKey) => void }) {
  const order: TabKey[] = ['study', 'apply', 'mine'];
  return (
    <nav className="tabbar">
      {order.map(t => (
        <button key={t} className={`tabbar-item ${active === t ? 'active' : ''}`} onClick={() => onChange(t)}>
          <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round"><path d={TAB_ICON[t]} /></svg>
          <span>{TAB_LABEL[t]}</span>
        </button>
      ))}
    </nav>
  );
}

// 顶部分段控件：在二级页面间切换
function SegBar<T extends string>({ options, value, onChange }: { options: [T, string][]; value: T; onChange: (v: T) => void }) {
  return (
    <div className="segbar">
      {options.map(([k, label]) => (
        <button key={k} className={value === k ? 'active' : ''} onClick={() => onChange(k)}>{label}</button>
      ))}
    </div>
  );
}

// Android 发音桥接：Rust 发 zhiliao-speak 事件，WebView 用 Audio / speechSynthesis 播放。
// 桌面端仍由原生 afplay/say 播放，不会发此事件。
let speakAudio: HTMLAudioElement | undefined;
let speakUnlisten: (() => void) | undefined;
function ensureSpeakListener() {
  if (speakUnlisten) return;
  listen<{ kind: 'audio' | 'tts'; url?: string; text?: string; rate: number }>('zhiliao-speak', (e) => {
    const p = e.payload;
    try {
      if (p.kind === 'audio' && p.url) {
        if (speakAudio) { speakAudio.pause(); speakAudio.currentTime = 0; }
        speakAudio = new Audio(p.url);
        speakAudio.playbackRate = Math.max(0.5, Math.min(2, p.rate || 1));
        void speakAudio.play().catch(() => fallbackTts(p.text || '', p.rate));
      } else {
        fallbackTts(p.text || '', p.rate);
      }
    } catch { /* 播放失败静默 */ }
  }).then(fn => { speakUnlisten = fn; }).catch(() => {});
}
function fallbackTts(text: string, rate: number) {
  if (!text || !('speechSynthesis' in window)) return;
  window.speechSynthesis.cancel();
  const u = new SpeechSynthesisUtterance(text);
  u.lang = 'en-US';
  u.rate = Math.max(0.5, Math.min(2, rate || 1));
  window.speechSynthesis.speak(u);
}

// 发音播放按钮：桌面由原生侧播放；Android 通过事件由 WebView 播放。
function WordImage({ itemId }: { itemId: string }) {
  const [path, setPath] = useState<string | null>(null);
  const [broken, setBroken] = useState(false);
  useEffect(() => {
    let alive = true;
    setPath(null); setBroken(false);
    api.getImagePath(itemId).then(p => { if (alive) setPath(p); })
      .catch(() => { if (alive) setBroken(true); });
    return () => { alive = false; };
  }, [itemId]);
  if (!path || broken) {
    return <div className="placeholder-img">抽象词或语块 · 不配图，用例句理解</div>;
  }
  // Android 后端直接返回 asset://localhost/... URI，无需（也不能）再经 convertFileSrc 二次编码
  const url = path.startsWith('asset://') ? path : convertFileSrc(path);
  return <img className="word-image" src={url} alt="词条配图" onError={() => setBroken(true)} />;
}

function SpeakButton({ itemId, word, mastery }: { itemId: string; word: string; mastery?: number }) {
  const [playing, setPlaying] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => { if (timer.current) window.clearTimeout(timer.current); }, []);
  const play = async () => {
    try {
      ensureSpeakListener();
      // 每次播放前读取当前语速设置，保证改设置后立即生效
      let rate = 0; // 0=自动（按掌握度）
      try {
        const s = await api.getSettings();
        if (s.speech_rate) rate = Number(s.speech_rate) || 0;
      } catch { /* 读不到则用自动 */ }
      await api.speak(itemId, word, mastery ?? 0, rate);
      setPlaying(true);
      if (timer.current) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setPlaying(false), 1400);
    } catch {
      setPlaying(false);
    }
  };
  return (
    <button className="speak-btn" onClick={play} title={`播放发音：${word}`}>
      <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
        <path d="M11 5L6 9H3v6h3l5 4V5z"/><path d="M15.5 8.5a5 5 0 010 7"/><path d="M18.5 5.5a9 9 0 010 13"/>
      </svg>
      {playing ? '播放中…' : '听发音'}
    </button>
  );
}

export default function App() {
  const [view, setView] = useState<View>('today');
  const [today, setToday] = useState<TodayInfo | null>(null);
  const [items, setItems] = useState<VocabItem[]>([]);
  const [pos, setPos] = useState(0);
  const [revealed, setRevealed] = useState(false);
  const [rating, setRating] = useState<ReviewInfo | null>(null);
  const [lastSubmitted, setLastSubmitted] = useState<string | null>(null);
  const [toast, setToast] = useState('');
  const [trainType, setTrainType] = useState<'cloze'|'definition'|'context'>('cloze');
  const [feedback, setFeedback] = useState(false);

  const showToast = useCallback((msg: string) => {
    setToast(msg); window.setTimeout(() => setToast(''), 2200);
  }, []);

  const loadToday = useCallback(async () => {
    try { setToday(await api.today()); } catch (e) { showToast('加载失败: ' + e); }
  }, [showToast]);

  useEffect(() => { loadToday(); }, [loadToday]);

  const loadItems = async () => {
    try {
      const list = await api.dueItems(20);
      setItems(list); setPos(0); setRevealed(false); setRating(null); setLastSubmitted(null);
    } catch (e) { showToast('加载词条失败: ' + e); }
  };

  const go = async (v: View) => {
    setView(v);
    if (v === 'learn' || v === 'train') await loadItems();
  };

  // 底部三栏切换：每栏记住上次所在的二级页面
  const [studySub, setStudySub] = useState<'today'|'learn'|'train'>('today');
  const [applySub, setApplySub] = useState<'read'|'output'>('read');
  const switchTab = (t: TabKey) => {
    if (t === 'study') go(studySub);
    else if (t === 'apply') go(applySub);
    else go('settings');
  };
  const selectStudy = (v: 'today'|'learn'|'train') => { setStudySub(v); go(v); };
  const selectApply = (v: 'read'|'output') => { setApplySub(v); go(v); };

  const current = items[pos];

  const submitBinary = async (answer: string) => {
    if (!current) return;
    try {
      const info = await api.submitBinary(current.id, answer);
      setRating(info);
      setLastSubmitted(current.id);
      showToast(`已记录「${answer}」· 系统评级由后续表现判定`);
      await loadToday();
    } catch (e) { showToast('提交失败: ' + e); }
  };

  const submitTrain = async (correct: boolean) => {
    if (!current) return;
    try {
      const info = await api.recordEvent(current.id, trainType, correct);
      setRating(info); setFeedback(true);
      if (!correct) await api.logError(current.id, trainType).catch(() => {});
      showToast(correct ? '正确 · 证据分已更新' : '已记入难点，将优先出现');
      await loadToday();
    } catch (e) { showToast('提交失败: ' + e); }
  };

  const nextItem = () => { setPos(p => p + 1); setRevealed(false); setRating(null); setFeedback(false); setLastSubmitted(null); };

  // 纠错：撤销刚提交的二元判断（精确回滚数据库），退回上一词重新选择
  const undoAndPrev = async () => {
    if (!lastSubmitted || pos <= 0) return;
    try {
      const info = await api.undoBinary(lastSubmitted);
      setRating(info);                 // 还原到提交前的评级；首学则回到 null
      setRevealed(false);
      setFeedback(false);
      setPos(p => Math.max(0, p - 1));
      setLastSubmitted(null);
      showToast('已撤销刚才的判断 · 请重新选择');
      await loadToday();
    } catch (e) { showToast('撤销失败: ' + e); }
  };

  // 外观：auto 跟随系统，light/dark 由用户强制指定；偏好持久化在本机
  const [appearance, setAppearanceState] = useState<Appearance>('auto');
  const changeAppearance = async (mode: Appearance) => {
    setAppearanceState(mode);
    try { await api.setAppearance(mode); } catch { showToast('外观设置保存失败'); }
  };
  useEffect(() => {
    api.appearance().then(m => setAppearanceState(m as Appearance)).catch(() => {});
  }, []);
  useEffect(() => {
    const m = window.matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      const dark = appearance === 'dark' || (appearance === 'auto' && m.matches);
      document.documentElement.dataset.theme = dark ? 'dark' : 'light';
    };
    apply(); m.addEventListener('change', apply);
    return () => m.removeEventListener('change', apply);
  }, [appearance]);

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="brand"><BrandMark /><span className="brand-name">知了</span></div>
        <div className="nav-group">学习</div>
        {(['today','learn','train','read','output'] as View[]).map(v => (
          <button key={v} className={`nav-item ${view===v?'active':''}`} onClick={() => go(v)}>
            <Icon name={v} />{{today:'今天',learn:'学习',train:'训练',read:'阅读',output:'输出',settings:'设置'}[v]}
          </button>
        ))}
        <div className="nav-group">更多</div>
        <button className="nav-item" onClick={() => go('settings')}><Icon name="settings" />设置</button>
        <div className="sidebar-foot">阶段 {today?.stage ?? 1}/4 · 本地存储</div>
      </aside>

      <div className="main">
        <div className="titlebar">
          <h1>{{today:'知了',learn:'卡片',train:'训练',read:'阅读',output:'输出',settings:'我的'}[view]}</h1>
          <div className="spacer" />
        </div>
        <div className="mobile-seg">
          {(view === 'today' || view === 'learn' || view === 'train') &&
            <SegBar value={view as 'today'|'learn'|'train'} onChange={selectStudy}
              options={[['today','今日'],['learn','卡片'],['train','训练']]} />}
          {(view === 'read' || view === 'output') &&
            <SegBar value={view as 'read'|'output'} onChange={selectApply}
              options={[['read','阅读'],['output','输出']]} />}
        </div>
        <div className="content">
          <div className="content-inner">
            {view === 'today' && <TodayView today={today} go={go} />}
            {view === 'learn' && <LearnView current={current} pos={pos} total={items.length} revealed={revealed}
              setRevealed={setRevealed} rating={rating} submitBinary={submitBinary} next={nextItem}
              prev={undoAndPrev} canPrev={!!lastSubmitted && pos > 0} />}
            {view === 'train' && <TrainView current={current} pos={pos} total={items.length} trainType={trainType}
              setTrainType={setTrainType} feedback={feedback} rating={rating} submit={submitTrain} next={nextItem} />}
            {view === 'read' && <ReadView showToast={showToast} />}
            {view === 'output' && <OutputView showToast={showToast} />}
            {view === 'settings' && <SettingsView showToast={showToast} appearance={appearance} changeAppearance={changeAppearance} />}
          </div>
        </div>
      </div>

      <aside className="inspector">
        <div className="insp-title">词条详情</div>
        <div className="insp-word">{current?.front ?? '—'}</div>
        <div className="insp-def">{current ? `${current.back} · ${current.type} · ${current.theme}` : '选择一个词条查看详情'}</div>
        <div className="insp-sec">
          <div className="kv"><span>系统评级</span><span>{rating?.mastery_label ?? '未学习'}</span></div>
          <div className="mastery-line" role="img" aria-label={`掌握度 ${rating?.mastery ?? 0} / 4：${rating?.mastery_label ?? '未学习'}`}>
            {[0,1,2,3].map(i => <i key={i} className={i < (rating?.mastery ?? 0) ? 'on' : ''} />)}
          </div>
          <div className="insp-card">
            {rating ? <>{rating.basis}<br /><span className="tiny">评级由系统判定，不可手动选择</span></> : '首次接触时评级从「陌生」起步。'}
          </div>
          <div className="kv"><span>出现节奏</span><span>{rating?.cadence ?? '当天首学'}</span></div>
          <div className="kv"><span>复习次数</span><span>{rating?.rep_count ?? 0}</span></div>
        </div>
      </aside>
      <TabBar active={TAB_OF_VIEW[view]} onChange={switchTab} />
      <div className={`toast ${toast ? 'show' : ''}`}>{toast}</div>
    </div>
  );
}

function TodayView({ today, go }: { today: TodayInfo | null; go: (v: View) => void }) {
  const [stats, setStats] = useState<import('./api').Stats | null>(null);
  useEffect(() => { api.getStats().then(setStats).catch(() => {}); }, [today]);
  return (
    <>
      <h2 className="page-title">今天</h2>
      <p className="sub">按能力阶段递进 · 阶段代号不出现在学习界面</p>
      <div className="card">
        <div className="progress-head">
          <span className="progress-big">{Math.round((today?.progress ?? 0) * 100)}%</span>
          <span className="muted">阶段 {today?.stage ?? 1}/4 · 总进度</span>
        </div>
        <div className="progress-bar"><i style={{ width: `${(today?.progress ?? 0) * 100}%` }} /></div>
        <span className="tiny">理解及以上的词条占比 · 达 80% 解锁下一阶段</span>
        <div className="stat-grid">
          <div className="stat"><b>{today?.due_count ?? 0}</b><span>待复习</span></div>
          <div className="stat"><b>{today?.new_count ?? 20}</b><span>新词配额</span></div>
          <div className="stat"><b>{today?.output_count ?? 0}</b><span>输出任务</span></div>
          <div className="stat"><b>{today?.streak ?? 0}</b><span>连续天数</span></div>
        </div>
      </div>
      <h3 className="section">现在做一件</h3>
      <div className="mode-grid">
        <button className="mode-btn" onClick={() => go('learn')}><b>学习新词</b><span>看图听音，先猜后看</span></button>
        <button className="mode-btn" onClick={() => go('train')}><b>主动提取</b><span>填空与英文释义匹配</span></button>
        <button className="mode-btn" onClick={() => go('read')}><b>读一段</b><span>只用已掌握的词汇</span></button>
        <button className="mode-btn" onClick={() => go('output')}><b>说出来</b><span>把认识变成会用</span></button>
      </div>
      {stats && <>
        <h3 className="section">我的进度</h3>
        <div className="card">
          <div className="set-row"><div><label>已学条目</label><small>按词族去重后 {stats.families} 族</small></div><b>{stats.reviewed} / {stats.total}</b></div>
          <div className="set-row"><div><label>评级分布</label><small>由系统依据行为判定</small></div>
            <span className="tiny">{Object.entries(stats.distribution).map(([k,v]) => `${k} ${v}`).join(' · ')}</span></div>
          {stats.difficult.length > 0 && <div className="set-row"><div><label>顽固词块</label><small>答错次数最多，优先攻克</small></div>
            <span className="tiny">{stats.difficult.slice(0,3).map(d => d.front).join('、')}</span></div>}
        </div>
      </>}
    </>
  );
}

// 词族卡：同族成员默认折叠，展开后可见派生词与各自评级（headword 加标记）
function FamilyCard({ itemId }: { itemId: string }) {
  const [open, setOpen] = useState(false);
  const [info, setInfo] = useState<Awaited<ReturnType<typeof api.getFamily>> | null>(null);
  useEffect(() => {
    let alive = true; setInfo(null); setOpen(false);
    api.getFamily(itemId).then(v => { if (alive) setInfo(v); }).catch(() => {});
    return () => { alive = false; };
  }, [itemId]);
  const extra = info?.members.filter(m => !m.is_headword) ?? [];
  if (!info || extra.length === 0) return null;
  const label = ['陌生','认识','理解','熟练'];
  return (
    <div className="family-card">
      <button className="family-toggle" onClick={() => setOpen(!open)}>
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
          <circle cx="8" cy="8" r="3"/><circle cx="17" cy="9" r="2.5"/><path d="M3 20c0-3 2.2-5 5-5s5 2 5 5M15 20c0-2 0.8-3.6 2-4.5"/>
        </svg>
        {open ? '收起词族' : `同族派生词 ${extra.length}`}
      </button>
      {open && <div className="family-list">
        {extra.map(m => <div key={m.id} className="family-member">
          <span className="tiny">{label[m.mastery] ?? '陌生'}</span>
          <b>{m.front}</b><span className="muted">{m.back}</span>
        </div>)}
      </div>}
    </div>
  );
}

function LearnView({ current, pos, total, revealed, setRevealed, rating, submitBinary, next, prev, canPrev }: {
  current?: VocabItem; pos: number; total: number; revealed: boolean; setRevealed: (v: boolean) => void;
  rating: ReviewInfo | null; submitBinary: (a: string) => void; next: () => void;
  prev: () => void; canPrev: boolean;
}) {
  if (!current) return <div className="empty"><b>词库准备中</b>若首次启动，请稍候导入完成。</div>;
  return (
    <>
      <p className="sub">{pos + 1} / {total} · 认识一个语块</p>
      <div className="card learn-card">
        <div className="learn-body">
          <div className="word">{current.front}</div>
          <SpeakButton itemId={current.id} word={current.front} mastery={rating?.mastery} />
          <div className="meta">{current.type} · {current.theme} · {current.stage}</div>
          <FamilyCard itemId={current.id} />
          <WordImage itemId={current.id} />
          <div className="example">{current.example ? renderHighlight(current.example, current.front) : '例句生成中…'}</div>
          <button className="btn reveal" onClick={() => setRevealed(!revealed)}>{revealed ? '隐藏中文翻译' : '显示中文翻译'}</button>
          {revealed && <div className="translation show">{current.example_cn ?? current.back}</div>}
          <div className="binary-row">
            <button className="binary-btn" onClick={() => submitBinary('陌生')}>陌生</button>
            <button className="binary-btn know" onClick={() => submitBinary('认识')}>认识</button>
          </div>
          <p className="tiny" style={{ marginTop: 10 }}>只记录队列状态，评级由后续主动提取表现判定。</p>
          {rating && <div className="btn-row">
            <button className="btn" onClick={prev} disabled={!canPrev} title="撤销刚才的判断，退回上一词重新选择">← 上一个</button>
            <button className="btn primary" onClick={next}>下一个 →</button>
          </div>}
          {rating && <p className="tiny" style={{ marginTop: 6 }}>误点「认识」可点「上一个」撤销，退回后重新判断。</p>}
        </div>
      </div>
    </>
  );
}

// 在例句中定位目标词；词组找不到时退而求其次定位首个单词，避免整句无高亮/无空格。
function findTerm(text: string, word: string): { start: number; length: number } | null {
  const lower = text.toLowerCase();
  const target = word.trim().toLowerCase();
  if (!target) return null;
  let start = lower.indexOf(target);
  let length = target.length;
  if (start < 0) {
    const first = target.split(/\s+/)[0];
    start = lower.indexOf(first);
    length = first.length;
  }
  return start < 0 ? null : { start, length };
}

function renderHighlight(text: string, word: string): ReactNode {
  const hit = findTerm(text, word);
  if (!hit) return text;
  return <>{text.slice(0, hit.start)}<em>{text.slice(hit.start, hit.start + hit.length)}</em>{text.slice(hit.start + hit.length)}</>;
}

type TrainResult = { correct: boolean; answer: string; meaning?: string };

function TrainView({ current, pos, total, trainType, setTrainType, feedback, rating, submit, next }: {
  current?: VocabItem; pos: number; total: number; trainType: 'cloze'|'definition'|'context';
  setTrainType: (t: 'cloze'|'definition'|'context') => void; feedback: boolean;
  rating: ReviewInfo | null; submit: (ok: boolean) => void; next: () => void;
}) {
  const [answer, setAnswer] = useState('');
  const [defQuiz, setDefQuiz] = useState<DefinitionQuiz | null>(null);
  const [quiz, setQuiz] = useState<ContextQuiz | null>(null);
  const [quizFailed, setQuizFailed] = useState(false);
  const [picked, setPicked] = useState<number | null>(null);
  const [result, setResult] = useState<TrainResult | null>(null);
  const [showTranslation, setShowTranslation] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);

  // 切题 / 换题型时重置并重新抽题；alive 防止旧请求覆盖新题
  useEffect(() => {
    let alive = true;
    setAnswer(''); setPicked(null); setResult(null); setShowTranslation(false); setDefQuiz(null); setQuiz(null);
    setQuizFailed(false);
    if (!current) return;
    if (trainType === 'context') {
      // 优先用内容包的 2.8 万道预置题（每词 14 道，随机取，重复率低）；
      // 该词无预置题或数据异常时回退到主库动态生成的挖空题。
      const fallback = () => api.contextQuiz(current.id)
        .then(q => { if (alive) setQuiz(q); })
        .catch(() => { if (alive) { setQuiz(null); setQuizFailed(true); } });
      api.packContextQuiz(current.id)
        .then(pq => {
          if (!alive) return;
          if (pq && pq.front.toLowerCase() === current.front.toLowerCase()) setQuiz(pq);
          else fallback();
        })
        .catch(() => { if (alive) fallback(); });
    } else if (trainType === 'definition') {
      api.definitionQuiz(current.id).then(q => { if (alive) setDefQuiz(q); }).catch(() => { if (alive) setDefQuiz(null); });
    }
    return () => { alive = false; };
  }, [current?.id, trainType, reloadKey]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!current) return <div className="empty"><b>词库准备中</b></div>;

  const finish = (correct: boolean, correctAnswer: string, meaning?: string) => {
    setResult({ correct, answer: correctAnswer, meaning });
    submit(correct);
  };
  const checkCloze = () => {
    if (result) return;
    finish(answer.trim().toLowerCase() === current.front.toLowerCase(), current.front, current.back);
  };
  const checkDefinition = (idx: number) => {
    if (!defQuiz || picked !== null || result) return;
    setPicked(idx);
    finish(idx === defQuiz.answer, defQuiz.options[defQuiz.answer], defQuiz.meaning);
  };
  const checkContext = (idx: number) => {
    if (!quiz || picked !== null || result) return;
    setPicked(idx);
    finish(idx === quiz.answer, quiz.options[quiz.answer], current.back);
  };
  const choiceClass = (i: number, correctIdx: number) => {
    if (!result) return 'choice';
    if (i === correctIdx) return 'choice correct';
    if (picked === i) return 'choice wrong';
    return 'choice';
  };
  const retry = <button className="btn" onClick={() => setReloadKey(k => k + 1)}>重试</button>;
  // 预置题有三种题型（挖空/例句选词/释义选词）；动态回退题无 kind，按挖空处理。
  const qKind = quiz?.kind ?? 'cloze';
  const qTitle = qKind === 'meaning' ? '选出对应的英文词块'
    : qKind === 'usage' ? '这句话用到了哪个词块？' : '根据语境，选出填入空白的词块';
  const qHint = qKind === 'meaning' ? '根据中文释义选择，答案唯一'
    : qKind === 'usage' ? '审定例句中的词块，答案唯一' : '从审定例句中挖空，答案唯一';

  return (
    <>
      <p className="sub">{pos + 1} / {total} · 主动提取 · 先作答再看反馈</p>
      <div className="segmented">
        <button className={trainType==='cloze'?'active':''} onClick={() => setTrainType('cloze')}>填空</button>
        <button className={trainType==='definition'?'active':''} onClick={() => setTrainType('definition')}>英文释义</button>
        <button className={trainType==='context'?'active':''} onClick={() => setTrainType('context')}>语境判断</button>
      </div>
      <div className="card" style={{ marginTop: 14 }}>
        {trainType === 'cloze' && <>
          <h3 className="section" style={{ marginTop: 0 }}>补全例句</h3>
          <div className="example">{current.example ? renderBlank(current.example, current.front) : '例句生成中…'}</div>
          <input className="field" placeholder="输入目标词块" value={answer}
            onChange={e => setAnswer(e.target.value)} onKeyDown={e => { if (e.key === 'Enter' && !result) checkCloze(); }} disabled={!!result} />
          <div className="btn-row"><button className="btn primary" onClick={checkCloze} disabled={!!result || !answer.trim()}>提交</button></div>
        </>}
        {trainType === 'definition' && <>
          <h3 className="section" style={{ marginTop: 0 }}>选出对应的英语表达</h3>
          {defQuiz ? <>
            <p className="tiny">{defQuiz.prompt_kind === 'definition' ? '英文释义' : '根据挖空例句推断'}</p>
            <div className="example" style={{ fontSize: 15 }}>{defQuiz.prompt}</div>
            <div className="choice-grid">
              {defQuiz.options.map((o, i) => <button key={i} className={choiceClass(i, defQuiz.answer)} disabled={!!result}
                onClick={() => checkDefinition(i)}>{String.fromCharCode(65+i)}. {o}</button>)}
            </div>
          </> : <div className="empty"><b>题目生成中…</b>{retry}</div>}
        </>}
        {trainType === 'context' && <>
          <h3 className="section" style={{ marginTop: 0 }}>{qTitle}</h3>
          <p className="tiny">{qHint}
            {qKind !== 'meaning' && <button className="inline-toggle" onClick={() => setShowTranslation(v => !v)}>{showTranslation ? '隐藏翻译' : '翻译'}</button>}
          </p>
          {quiz ? <>
            <div className="example" style={{ fontSize: 15 }}>{quiz.prompt}</div>
            {showTranslation && qKind !== 'meaning' && <p className="tiny translation-note">{quiz.meaning || current.back}</p>}
            <div className="choice-grid">
              {quiz.options.map((o, i) => <button key={i} className={choiceClass(i, quiz.answer)} disabled={!!result}
                onClick={() => checkContext(i)}>{String.fromCharCode(65+i)}. {o}</button>)}
            </div>
          </> : <div className="empty">
            <b>{quizFailed ? '本词暂无语境题，可切换题型或进入下一个' : '题目生成中…'}</b>
            {!quizFailed && retry}
          </div>}
        </>}
        {result && <div className={`answer-result ${result.correct ? 'ok' : 'no'}`} role="status" aria-live="polite">
          <b>{result.correct ? '回答正确' : '回答错误'}</b>
          <span>正确答案：{result.answer}{result.meaning ? `（${result.meaning}）` : ''}</span>
        </div>}
        {feedback && rating && <p className="tiny">已记录 · 证据分 {rating.evidence_score} · 系统评级 {rating.mastery_label}</p>}
        {result && <div className="btn-row"><button className="btn primary" onClick={next}>下一个 →</button></div>}
      </div>
    </>
  );
}

// 短文高亮：词块按长度降序一次性扫描，长词组优先命中，互不嵌套。
// 用 React 节点渲染而非 innerHTML 拼接，避免词组与单词互相覆盖、也避免注入风险。
function highlightWords(text: string, words: string[], onWord: (w: string) => void): ReactNode {
  const sorted = [...words].filter(w => w.length >= 2).sort((a, b) => b.length - a.length);
  if (!sorted.length) return text;
  const pattern = sorted.map(w => w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|');
  // \\b 词边界：避免 "so" 命中 "also" 这类碎片高亮
  const re = new RegExp(`\\b(?:${pattern})\\b`, 'ig');
  const nodes: ReactNode[] = [];
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) nodes.push(text.slice(last, m.index));
    const hit = m[0];
    nodes.push(<span key={`${m.index}-${hit}`} className="hl" onClick={() => onWord(hit)}>{hit}</span>);
    last = m.index + hit.length;
  }
  if (last < text.length) nodes.push(text.slice(last));
  return nodes;
}

// 用 React 节点渲染空格，不能返回 HTML 字符串：React 会把标签当普通文本转义显示。
function renderBlank(text: string, word: string): ReactNode {
  const hit = findTerm(text, word);
  if (!hit) return text;
  return <>{text.slice(0, hit.start)}<span className="blank">?</span>{text.slice(hit.start + hit.length)}</>;
}

function ReadView({ showToast }: { showToast: (m: string) => void }) {
  const [passage, setPassage] = useState<import('./api').ReadingPassage | null>(null);
  const [loading, setLoading] = useState(false);
  const [lookup, setLookup] = useState<Record<string, string> | null>(null);
  const [theme, setTheme] = useState('');
  const [showTranslation, setShowTranslation] = useState(false);

  const load = useCallback((useAi = false) => {
    setLoading(true); setLookup(null); setShowTranslation(false);
    api.getReading(theme || null, useAi)
      .then(setPassage)
      .catch(() => showToast('生成短文失败，请稍后重试'))
      .finally(() => setLoading(false));
  }, [theme, showToast]);
  useEffect(() => { load(false); }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const clickWord = async (w: string) => {
    try {
      const r = await api.lookupWord(w);
      if (r) setLookup(r); else showToast(`词库中暂无「${w}」`);
    } catch { showToast('查询失败'); }
  };

  return (
    <>
      <h2 className="page-title">阅读</h2>
      <p className="sub">优先用已掌握的词汇 · 点击高亮词查询</p>
      <div className="card">
        <div className="read-toolbar">
          <input className="field" style={{ width: 200 }} placeholder="主题（可选，中英文均可）" value={theme}
            onChange={e => setTheme(e.target.value)} />
          <button className="btn" disabled={loading} onClick={() => load(false)}>换一篇</button>
          <button className="btn" disabled={loading} onClick={() => load(true)} title="需配置 AI 服务，失败自动降级本地">AI 生成</button>
          <span className="tiny">{loading ? '生成中…' : passage?.source === 'ai' ? 'AI 生成' : passage?.source === 'pack' ? '本地内容库' : '本地词库'}</span>
        </div>
        {passage?.notice && <p className="notice">{passage.notice}</p>}
        {loading ? <p className="muted">正在组织短文…</p> : passage ? <>
          <h3 className="section">{passage.title}</h3>
          <div className="article">
            {passage.sentences.map((s, i) => <span key={i}>{highlightWords(s.text, s.words, clickWord)}{i < passage.sentences.length - 1 ? ' ' : ''}</span>)}
          </div>
          <div className="article-translation">
            <button className="inline-toggle" onClick={() => setShowTranslation(v => !v)}>
              {showTranslation ? '隐藏全文翻译' : '显示全文翻译'}
            </button>
            {showTranslation && <div className="article-body">
              {passage.sentences.map((s, i) => <p key={i}>{s.cn || '—'}</p>)}
            </div>}
          </div>
          <p className="tiny" style={{ marginTop: 20 }}>高亮词可点击查看释义；短文由{passage.source === 'ai' ? 'AI 按掌握度' : passage.source === 'pack' ? '本地内容库（审定例句）' : '本地词库按评级'}组织。</p>
        </> : <p className="muted">暂无可用短文，先去学习几个词吧。</p>}
      </div>
      {lookup && <div className="lookup-card">
        <div className="btn-row" style={{ marginTop: 0, justifyContent: 'flex-end' }}>
          <button className="btn" onClick={() => setLookup(null)}>关闭</button>
        </div>
        <div className="word" style={{ fontSize: 20 }}>{lookup.front}</div>
        <p>{lookup.back}</p>
        <p className="tiny">{lookup.definition_en}</p>
        <p className="example">{lookup.example}</p>
        <p className="tiny">{lookup.example_cn}</p>
      </div>}
    </>
  );
}

const SITUATIONS = [
  '你想约朋友周末见面，但临时有事要改期。',
  '在咖啡店点一杯你常喝的饮料，并询问价格。',
  '你感冒了，打电话向老师请假。',
  '向新同事介绍你自己，并说明你的工作。',
];

function OutputView({ showToast }: { showToast: (m: string) => void }) {
  const [idx, setIdx] = useState(0);
  const [text, setText] = useState('');
  const [ev, setEv] = useState<import('./api').OutputEvaluation | null>(null);
  const [busy, setBusy] = useState(false);
  const [due, setDue] = useState<[string,string,string][]>([]);
  useEffect(() => { api.dueSentences(5).then(setDue).catch(() => {}); }, []);
  const situation = SITUATIONS[idx];

  const submit = async (useAi: boolean) => {
    if (text.trim().length < 3) { showToast('请先写一句英文'); return; }
    setBusy(true);
    try {
      const result = await api.evaluateOutput(situation, text.trim(), useAi);
      setEv(result);
      // 正确输出自动入句子银行，进入间隔复习
      await api.saveOutput(text.trim(), situation, result.used_words);
      showToast('已评分并存入句子银行');
    } catch (e) { showToast('评分失败：' + String(e)); }
    finally { setBusy(false); }
  };
  const nextSituation = () => { setIdx(i => (i + 1) % SITUATIONS.length); setText(''); setEv(null); };

  return (
    <>
      <h2 className="page-title">输出</h2>
      <p className="sub">用英文回应 · 把认识变成会用</p>
      <div className="card">
        <div className="read-toolbar">
          <span className="tiny">情境 {idx + 1}/{SITUATIONS.length}</span>
          <button className="btn" onClick={nextSituation}>换一个情境</button>
        </div>
        <h3 className="section" style={{ marginTop: 8 }}>情境</h3>
        <p>{situation}</p>
        <textarea className="field" style={{ height: 90, padding: 12, marginTop: 12, width: '100%' }}
          placeholder="用英文说出你的回应…" value={text} onChange={e => setText(e.target.value)} />
        <p className="tiny" style={{ margin: '8px 0 0', padding: '8px 10px', background: 'var(--surface-2)', borderRadius: 8 }}>
          使用手机输入法的语音输入功能更方便。
        </p>
        <div className="btn-row">
          <button className="btn" disabled={busy} onClick={() => submit(false)}>本地评分</button>
          <button className="btn primary" disabled={busy} onClick={() => submit(true)} title="需配置 AI 服务，失败自动降级本地">AI 评分</button>
        </div>
        {ev?.notice && <p className="notice">{ev.notice}</p>}
        {ev && <div className="feedback show">
          <div className="score-row"><div className="score-ring">{ev.total}</div>
            <div>
              <b>{ev.source === 'ai' ? 'AI 三维评分' : ev.source === 'pack' ? '本地规则评分' : '本地词块评分'}</b> · 相关 {ev.relevance} / 词汇 {ev.vocabulary} / 流畅 {ev.fluency}
              <p>{ev.feedback}</p>
            </div>
          </div>
        </div>}
      </div>
      <div className="card" style={{ marginTop: 14 }}>
        <h3 className="section" style={{ marginTop: 0 }}>句子银行 · 到期复习</h3>
        {due.length === 0 ? <p className="tiny" style={{ marginBottom: 0 }}>你写过的句子会在一天后回到这里复习（间隔重复）。</p> :
          due.map(([id, sentence, scene]) => <div key={id} className="api-item">
            <span className="grow"><b>{sentence}</b><small>{scene}</small></span>
          </div>)}
      </div>
    </>
  );
}

function SettingsView({ showToast, appearance, changeAppearance }: {
  showToast: (m: string) => void; appearance: Appearance; changeAppearance: (m: Appearance) => void;
}) {
  const [limit, setLimit] = useState(20);
  const [speechRate, setSpeechRate] = useState('0');
  const [familyDedupe, setFamilyDedupe] = useState(false);
  const [contentMode, setContentModeState] = useState<'local' | 'ai'>('local');
  const [packInfo, setPackInfo] = useState<import('./api').ContentPackInfo | null>(null);
  const [providers, setProviders] = useState<import('./api').AiProvider[]>([]);
  const [presets, setPresets] = useState<import('./api').AiPreset[]>([]);
  const [sheet, setSheet] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [form, setForm] = useState({ preset:'deepseek', name:'', url:'', key:'', model:'', caps:['generate','evaluate'], priority:0 });
  const [busy, setBusy] = useState(false);
  const [confirmDel, setConfirmDel] = useState<import('./api').AiProvider | null>(null);
  const [modelList, setModelList] = useState<{ ids: string[]; forId: string } | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  const refresh = useCallback(() => {
    api.aiListProviders().then(setProviders).catch(() => showToast('读取 AI 服务列表失败'));
  }, [showToast]);
  useEffect(() => {
    refresh();
    api.aiPresets().then(setPresets).catch(() => {});
    api.getSettings().then(s => {
      if (s.daily_new_limit) setLimit(Number(s.daily_new_limit));
      if (s.speech_rate) setSpeechRate(s.speech_rate);
      setFamilyDedupe(s.family_dedupe === '1');
    }).catch(() => {});
    api.getContentMode().then(m => setContentModeState(m === 'ai' ? 'ai' : 'local')).catch(() => {});
    api.getContentPackInfo().then(setPackInfo).catch(() => {});
  }, [refresh]);

  const applyPreset = (id: string) => {
    const p = presets.find(x => x.id === id);
    if (p) setForm(f => ({ ...f, preset:id, name:f.name || p.name, url:p.url, model:p.model }));
    else setForm(f => ({ ...f, preset:id }));
  };
  const openAdd = () => {
    setEditingId(null);
    setForm({ preset:'deepseek', name:'', url:'https://api.deepseek.com', key:'', model:'deepseek-v4-pro', caps:['generate','evaluate'], priority:0 });
    if (presets.length) applyPreset('deepseek');
    setSheet(true);
  };
  const openEdit = (p: import('./api').AiProvider) => {
    setEditingId(p.id);
    setForm({ preset:p.preset_id, name:p.display_name, url:p.base_url, key:'', model:p.model, caps:p.capabilities, priority:p.priority });
    setSheet(true);
  };
  const save = async () => {
    if (!form.name.trim() || !form.url.trim() || !form.model.trim()) { showToast('请填写名称、URL 与模型'); return; }
    if (!editingId && form.preset !== 'ollama' && !form.key.trim()) { showToast('请填写 API Key'); return; }
    const editing = providers.find(p => p.id === editingId);
    if (editingId && editing?.key_mask.includes('不可读') && !form.key.trim()) {
      showToast('本机密钥文件读不到，请重新粘贴 API Key'); return;
    }
    setBusy(true);
    try {
      const payload = { preset:form.preset, name:form.name.trim(), url:form.url.trim(), key:form.key, model:form.model.trim(), capabilities:form.caps, priority:form.priority, set_active:providers.length===0 };
      if (editingId) await api.aiUpdateProvider(editingId, payload);
      else await api.aiAddProvider(payload);
      setSheet(false); refresh();
      showToast(editingId ? '服务商已更新' : '服务商已添加');
    } catch (e) { showToast('保存失败：' + String(e)); }
    finally { setBusy(false); }
  };
  const test = async (id?: string) => {
    setBusy(true);
    try {
      // 未保存时先用表单值临时新增再测（简化：仅对已保存项测试）
      if (!id) { showToast('请先保存服务商再测试连接'); return; }
      const [ok, ms, err] = await api.aiTestProvider(id);
      showToast(ok ? `连接成功 · ${ms}ms` : `连接失败 · ${err || '请检查密钥与网络'}`);
      refresh();
    } catch (e) { showToast('测试失败：' + String(e)); }
    finally { setBusy(false); }
  };
  const setActive = async (id: string) => {
    try { await api.aiSetActive(id); refresh(); showToast('已切换当前调用方'); }
    catch (e) { showToast('切换失败：' + String(e)); }
  };
  const pickModel = async (p: import('./api').AiProvider) => {
    setBusy(true);
    try {
      const ids = await api.aiListModels(p.id);
      setModelList({ ids, forId: p.id });
      if (!ids.length) showToast('这个密钥没有可见模型，请检查密钥或控制台项目');
    } catch (e) { showToast('拉取模型列表失败：' + String(e)); }
    finally { setBusy(false); }
  };
  // Tauri 的 WKWebView 里 window.confirm 不弹窗，点删除会直接返回 false，导致“删不掉”
  const doDelete = async () => {
    const p = confirmDel;
    if (!p) return;
    setBusy(true);
    try { await api.aiDeleteProvider(p.id); setConfirmDel(null); refresh(); showToast('服务商已删除'); }
    catch (e) { showToast('删除失败：' + String(e)); }
    finally { setBusy(false); }
  };
  const statusText = (p: import('./api').AiProvider) =>
    p.last_test_ok === null ? '未测试' : p.last_test_ok ? `已连通${p.last_latency ? ` · ${p.last_latency}ms` : ''}` : '测试失败';

  return (
    <>
      <h2 className="page-title">设置</h2>
      <p className="sub">偏好与 AI 服务库</p>
      <div className="card">
        <div className="set-row"><div><label>每日新词上限</label><small>先还清到期复习卡，再注入新词</small></div>
          <div className="stepper"><button onClick={() => { const v=Math.max(5,limit-5); setLimit(v); api.setSetting('daily_new_limit', String(v)).catch(()=>{}); }}>−</button><span>{limit}</span><button onClick={() => { const v=Math.min(50,limit+5); setLimit(v); api.setSetting('daily_new_limit', String(v)).catch(()=>{}); }}>+</button></div></div>
        <div className="set-row"><div><label>同族词调度</label><small>默认「独立学习」：所有词单独进队列；「按族合并」可让同族只取一个词（词族卡始终保留）</small></div>
          <div className="segmented">
            {([['0','独立学习'],['1','按族合并']] as [string,string][]).map(([v,label]) =>
              <button key={v} className={familyDedupe===(v==='1')?'active':''} onClick={() => {
                setFamilyDedupe(v==='1'); api.setSetting('family_dedupe', v).catch(() => showToast('词族设置保存失败'));
              }}>{label}</button>)}
          </div>
        </div>
        <div className="set-row"><div><label>发音语速</label><small>自动按掌握度调速，也可固定为 0.75/1/1.25 倍</small></div>
          <div className="segmented">
            {([['0','自动'],['0.75','0.75×'],['1','1×'],['1.25','1.25×']] as [string,string][]).map(([v,label]) =>
              <button key={v} className={speechRate===v?'active':''} onClick={() => {
                setSpeechRate(v); api.setSetting('speech_rate', v).catch(() => showToast('语速设置保存失败'));
              }}>{label}</button>)}
          </div>
        </div>
        <div className="set-row"><div><label>内容模式</label><small>
          {packInfo?.version
            ? `本地库 v${packInfo.version} · 短文 ${packInfo.passages ?? 0} · 语境题 ${packInfo.quizzes ?? 0} · 搭配 ${packInfo.collocations ?? 0}（离线可用）`
            : '本地内容库未挂载，当前用词库实时组织'}
        </small></div>
          <div className="segmented">
            {([['local','本地库'],['ai','AI 增强']] as ['local'|'ai',string][]).map(([v,label]) =>
              <button key={v} className={contentMode===v?'active':''} onClick={() => {
                setContentModeState(v);
                api.setContentMode(v).then(() => showToast(v==='local'?'已切换到本地内容库（离线可用）':'已切换到 AI 增强，未配置时自动降级本地')).catch(() => showToast('内容模式保存失败'));
              }}>{label}</button>)}
          </div>
        </div>
        <div className="set-row"><div><label>外观</label><small>自动跟随系统，也可固定浅色或深色</small></div>
          <div className="segmented">
            {([['auto','自动'],['light','浅色'],['dark','深色']] as [Appearance,string][]).map(([mode,label]) =>
              <button key={mode} className={appearance===mode?'active':''} onClick={() => changeAppearance(mode)}>{label}</button>)}
          </div>
        </div>
        <div className="set-row"><div><label>数据</label><small>学习记录全部保存在本机 · 导出不含任何密钥 · 导入将覆盖同 ID 记录</small></div>
          <div className="btn-row">
            <input ref={fileRef} type="file" accept="application/json,.json" style={{ display: 'none' }}
              onChange={async e => {
                const f = e.target.files?.[0];
                e.target.value = '';
                if (!f) return;
                try {
                  const json = await f.text();
                  const r = await api.importData(json);
                  showToast(`导入完成：复习 ${r.reviews_imported} 条、句子 ${r.sentences_imported} 条${r.reviews_skipped ? `，跳过 ${r.reviews_skipped} 条无效` : ''}`);
                } catch (err) { showToast('导入失败：' + String(err)); }
              }} />
            <button className="btn" onClick={() => fileRef.current?.click()}>导入备份</button>
            <button className="btn" onClick={async () => {
              try {
                const json = await api.exportData();
                const blob = new Blob([json], {type:'application/json'});
                const url = URL.createObjectURL(blob);
                const a = document.createElement('a');
                a.href = url; a.download = `zhiliao-backup-${new Date().toISOString().slice(0,10)}.json`;
                a.click(); URL.revokeObjectURL(url);
                showToast('备份已导出');
              } catch { showToast('导出失败'); }
            }}>导出备份</button>
          </div></div>
      </div>
      <h3 className="section">AI 服务库</h3>
      <div className="card">
        {providers.length === 0 && <p className="muted">尚未添加服务商。添加一个以启用阅读与输出评分；学习、训练、复习不需要 AI 即可使用。</p>}
        {providers.map(p => (
          <div className="api-item" key={p.id}>
            <i className={`api-dot ${p.last_test_ok === true ? '' : 'fail'}`} />
            <span className="grow"><b>{p.display_name}</b> · {p.model}<small>{statusText(p)} · {p.key_mask}</small></span>
            {p.is_active && <span className="api-tag">使用中</span>}
            <button className="btn" disabled={busy} onClick={() => test(p.id)}>测试</button>
            <button className="btn" disabled={busy} onClick={() => pickModel(p)}>模型</button>
            <button className="btn" onClick={() => openEdit(p)}>编辑</button>
            {!p.is_active && <button className="btn" onClick={() => setActive(p.id)}>设为当前</button>}
            <button className="btn" onClick={() => setConfirmDel(p)}>删除</button>
          </div>
        ))}
        <div className="btn-row"><button className="btn primary" onClick={openAdd}>+ 新增服务商</button></div>
        <p className="tiny" style={{ marginBottom: 0 }}>密钥存本机私有文件（权限 600，不随备份导出）· 8 种预设与自定义端点 · 不内置任何密钥</p>
      </div>

      {sheet && <div className="sheet-mask" onMouseDown={e => { if (e.target === e.currentTarget) setSheet(false); }}>
        <div className="sheet" onMouseDown={e => e.stopPropagation()} onClick={e => e.stopPropagation()}>
          <h3>{editingId ? '编辑服务商' : '新增 AI 服务'}</h3>
          <label>预设模板</label>
          <select value={form.preset} onChange={e => applyPreset(e.target.value)}>
            {presets.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
          </select>
          <label>显示名称</label>
          <input value={form.name} onChange={e => setForm({...form, name:e.target.value})} placeholder="我的 DeepSeek" />
          <label>Base URL</label>
          <input value={form.url} onChange={e => setForm({...form, url:e.target.value})} placeholder="https://api.deepseek.com" />
          <label>API Key {form.preset==='ollama' && <span className="tiny">（本地模型无需密钥）</span>}</label>
          <input type="password" value={form.key} disabled={form.preset==='ollama'}
            onChange={e => setForm({...form, key:e.target.value})} placeholder={editingId ? '留空表示保持原密钥' : 'sk-...'} />
          <label>模型</label>
          <input value={form.model} onChange={e => setForm({...form, model:e.target.value})} placeholder="deepseek-v4-pro" />
          <label>用途</label>
          <div className="tiny">
            <label><input type="checkbox" checked={form.caps.includes('generate')} onChange={e => setForm({...form, caps: e.target.checked ? [...form.caps,'generate'] : form.caps.filter(x=>x!=='generate')})} /> 内容生成</label>
            <label><input type="checkbox" checked={form.caps.includes('evaluate')} onChange={e => setForm({...form, caps: e.target.checked ? [...form.caps,'evaluate'] : form.caps.filter(x=>x!=='evaluate')})} /> 输出评分</label>
          </div>
          <div className="btn-row">
            <button className="btn" onClick={() => setSheet(false)}>取消</button>
            <button className="btn primary" disabled={busy} onClick={save}>{busy ? '保存中…' : '保存'}</button>
          </div>
        </div>
      </div>}

      {modelList && <div className="sheet-mask" onMouseDown={e => { if (e.target === e.currentTarget) setModelList(null); }}>
        <div className="sheet" onMouseDown={e => e.stopPropagation()} onClick={e => e.stopPropagation()} style={{ width: 520 }}>
          <h3>密钥可见的模型</h3>
          <p className="muted tiny">这些是该密钥能看到的所有 Model ID。“可见”不等于“已开通”，能否调用请以「测试」结果为准。点一个可直接填入并保存。</p>
          <div style={{ maxHeight: '50vh', overflowY: 'auto', display: 'flex', flexWrap: 'wrap', gap: 6, marginTop: 12 }}>
            {modelList.ids.map(m => (
              <button key={m} className="btn" style={{ fontSize: 11 }} onClick={() => {
                const p = providers.find(x => x.id === modelList.forId);
                if (!p) return;
                api.aiUpdateProvider(p.id, {
                  preset: p.preset_id, name: p.display_name, url: p.base_url,
                  key: '', model: m, capabilities: p.capabilities, priority: p.priority,
                }).then(() => { refresh(); setModelList(null); showToast('模型已更新为 ' + m); })
                  .catch(e => showToast('保存失败：' + String(e)));
              }}>{m}</button>
            ))}
          </div>
          <div className="btn-row"><button className="btn" onClick={() => setModelList(null)}>关闭</button></div>
        </div>
      </div>}

      {confirmDel && <div className="sheet-mask" onMouseDown={e => { if (e.target === e.currentTarget) setConfirmDel(null); }}>
        <div className="sheet" onMouseDown={e => e.stopPropagation()} onClick={e => e.stopPropagation()} style={{ width: 380 }}>
          <h3>删除服务商</h3>
          <p className="muted">确定删除「{confirmDel.display_name}」？将同时删除本机保存的密钥，此操作不可撤销。</p>
          <div className="btn-row">
            <button className="btn" onClick={() => setConfirmDel(null)}>取消</button>
            <button className="btn primary" disabled={busy} onClick={doDelete}>删除</button>
          </div>
        </div>
      </div>}
    </>
  );
}
