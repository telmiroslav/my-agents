'use strict';
/* My Agents — мобильное веб-приложение. Данные демонстрационные, агент симулируется. */

/* ============================== утилиты ============================== */
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const esc = s => String(s ?? '').replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
const sleep = ms => new Promise(r => setTimeout(r, ms));
const uid = () => Math.random().toString(36).slice(2, 9);
const plural = (n, [a, b, c]) => { const m = n % 100, d = n % 10; return (m > 10 && m < 20) ? c : d === 1 ? a : (d > 1 && d < 5) ? b : c; };
const ago = ts => {
  const s = (Date.now() - ts) / 1000;
  if (s < 60) return 'сейчас';
  if (s < 3600) return Math.floor(s / 60) + ' мин';
  if (s < 86400) return Math.floor(s / 3600) + ' ч';
  if (s < 172800) return 'вчера';
  return Math.floor(s / 86400) + ' дн';
};
const vib = (n = 8) => { try { navigator.vibrate && navigator.vibrate(n); } catch (e) {} };

const ICONS = {
  menu: '<path d="M4 7h16M4 12h10M4 17h16"/>',
  edit: '<path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 013 3L7 19l-4 1 1-4z"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  up: '<path d="M12 19V5M5 12l7-7 7 7"/>',
  down: '<path d="M12 5v14M19 12l-7 7-7-7"/>',
  chevD: '<path d="M6 9l6 6 6-6"/>',
  chevR: '<path d="M9 6l6 6-6 6"/>',
  back: '<path d="M15 6l-6 6 6 6"/>',
  folder: '<path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z"/>',
  pin: '<path d="M12 17v5M9 3h6l-1 7 3 3v2H7v-2l3-3z"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="M20 20l-3.5-3.5"/>',
  check: '<path d="M5 12.5l4.5 4.5L19 7.5"/>',
  x: '<path d="M6 6l12 12M18 6L6 18"/>',
  copy: '<rect x="9" y="9" width="11" height="11" rx="2.5"/><path d="M5 15V6a2 2 0 012-2h9"/>',
  gear: '<path d="M12 15.2a3.2 3.2 0 100-6.4 3.2 3.2 0 000 6.4z"/><path d="M19.4 13.5c.05-.5.05-1 0-1.5l1.9-1.5a.5.5 0 00.12-.64l-1.8-3.1a.5.5 0 00-.6-.22l-2.25.9a7.4 7.4 0 00-1.3-.76l-.34-2.4a.5.5 0 00-.5-.42h-3.6a.5.5 0 00-.5.42l-.34 2.4c-.47.2-.9.46-1.3.76l-2.25-.9a.5.5 0 00-.6.22l-1.8 3.1a.5.5 0 00.12.64l1.9 1.5c-.05.5-.05 1 0 1.5l-1.9 1.5a.5.5 0 00-.12.64l1.8 3.1c.13.22.4.3.6.22l2.25-.9c.4.3.83.56 1.3.76l.34 2.4c.04.24.25.42.5.42h3.6c.25 0 .46-.18.5-.42l.34-2.4c.47-.2.9-.46 1.3-.76l2.25.9c.22.08.47 0 .6-.22l1.8-3.1a.5.5 0 00-.12-.64z"/>',
  image: '<rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="9" cy="9" r="2"/><path d="M21 15l-5-5L5 21"/>',
  camera: '<path d="M21 19a2 2 0 01-2 2H5a2 2 0 01-2-2V8a2 2 0 012-2h3l2-3h4l2 3h3a2 2 0 012 2z"/><circle cx="12" cy="13" r="4"/>',
  file: '<path d="M14 3H7a2 2 0 00-2 2v14a2 2 0 002 2h10a2 2 0 002-2V8z"/><path d="M14 3v5h5"/>',
  trash: '<path d="M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14"/>',
  bolt: '<path d="M13 2L4 14h7l-1 8 9-12h-7z"/>',
  term: '<path d="M4 17l6-5-6-5M12 19h8"/>',
  spark: '<path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z"/><path d="M19 17v4M17 19h4"/>',
  faceid: '<path d="M4 8V6a2 2 0 012-2h2M16 4h2a2 2 0 012 2v2M20 16v2a2 2 0 01-2 2h-2M8 20H6a2 2 0 01-2-2v-2"/><path d="M9 10v1.5M15 10v1.5M12 10v4h-1M9 16.5c1.7 1.3 4.3 1.3 6 0"/>',
  qr: '<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><path d="M14 14h3v3h-3zM20 14v.01M14 20h3M20 17v4"/>',
  bell: '<path d="M18 8a6 6 0 10-12 0c0 7-3 9-3 9h18s-3-2-3-9M13.7 21a2 2 0 01-3.4 0"/>',
  lock: '<rect x="5" y="11" width="14" height="10" rx="2.5"/><path d="M8 11V7a4 4 0 018 0v4"/>',
  dots: '<circle cx="5" cy="12" r="1.3"/><circle cx="12" cy="12" r="1.3"/><circle cx="19" cy="12" r="1.3"/>',
  alert: '<circle cx="12" cy="12" r="9"/><path d="M12 8v5M12 16.5v.01"/>',
  list: '<path d="M9 6h11M9 12h11M9 18h11M4 6h.01M4 12h.01M4 18h.01"/>',
  go: '<path d="M7 17L17 7M8 7h9v9"/>',
  shield: '<path d="M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z"/>',
  globe: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 010 18M12 3a14 14 0 000 18"/>',
  phone: '<rect x="7" y="2" width="10" height="20" rx="2.5"/><path d="M11 18h2"/>',
  type: '<path d="M5 7V5h14v2M12 5v14M9 19h6"/>',
  sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>',
  gauge: '<path d="M4 17a8 8 0 1116 0"/><path d="M12 17l4-5"/>',
  unlink: '<path d="M10 14a4 4 0 005.7 0l3-3a4 4 0 00-5.7-5.7l-1 1M14 10a4 4 0 00-5.7 0l-3 3a4 4 0 005.7 5.7l1-1"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8v.01"/>',
  refresh: '<path d="M20 11a8 8 0 00-14-4L4 9M4 4v5h5M4 13a8 8 0 0014 4l2-2M20 20v-5h-5"/>',
  stopsq: '<rect x="6" y="6" width="12" height="12" rx="3"/>',
};
const ic = (n, c = '') => `<svg class="ico ${c}" viewBox="0 0 24 24">${ICONS[n] || ''}</svg>`;

/* ============================== справочники ============================== */
const PROVIDERS = {
  claude: { name: 'Claude', cli: 'Claude Code', icon: 'img/claude.png' },
  codex: { name: 'GPT', cli: 'Codex CLI', icon: 'img/codex.png' },
  gemini: { name: 'Gemini', cli: 'Antigravity CLI', icon: 'img/agy.png' },
};
const CATALOG = {
  claude: [
    { id: 'sonnet-5-5', name: 'Sonnet 5.5', desc: 'Быстрый и точный, для большинства задач', efforts: ['low', 'medium', 'high'], def: 'high' },
    { id: 'opus-5-5', name: 'Opus 5.5', desc: 'Максимум качества для сложного кода', efforts: ['low', 'medium', 'high', 'max'], def: 'high' },
    { id: 'fable-5-2', name: 'Fable 5.2', desc: 'Самая мощная модель, медленнее', efforts: ['medium', 'high', 'max'], def: 'high', fast: true },
    { id: 'haiku-5-5', name: 'Haiku 5.5', desc: 'Мгновенные ответы на простые задачи', efforts: [], def: null },
  ],
  codex: [
    { id: 'gpt-5-5', name: 'GPT-5.5', desc: 'Универсальная флагманская модель', efforts: ['low', 'medium', 'high'], def: 'medium' },
    { id: 'gpt-5-5-codex', name: 'GPT-5.5 Codex', desc: 'Заточена под работу с кодом', efforts: ['low', 'medium', 'high'], def: 'high', fast: true },
    { id: 'gpt-5-mini', name: 'GPT-5 mini', desc: 'Лёгкая и дешёвая', efforts: [], def: null },
  ],
  gemini: [
    { id: 'gemini-4-neon', name: 'Gemini 4 Neon', desc: 'Основная модель Antigravity', efforts: ['low', 'high'], def: 'high' },
    { id: 'gemini-4-flash', name: 'Gemini 4 Flash', desc: 'Быстрая, большой контекст', efforts: [], def: null },
  ],
};
const MODES = {
  Ask: { t: 'Спрашивать', h: 'Спрашивать перед правками файлов и командами' },
  Edits: { t: 'Правки сам', h: 'Правки файлов без вопросов, команды по запросу' },
  Auto: { t: 'Авто', h: 'Агент сам решает, спрашивает только о рискованном' },
  Plan: { t: 'План', h: 'Только планирование, без изменений' },
};
const EFF = { low: 'Низкий', medium: 'Средний', high: 'Высокий', max: 'Макс' };
const LIMITS = [
  { provider: 'claude', accounts: [
    { label: 'claude-2', who: 'me@example.com', plan: 'Max 5×', exhausted: false, limits: [{ label: '5 часов', pct: 42, reset: 'через 2 ч 14 мин' }, { label: 'Неделя', pct: 18, reset: 'через 4 дн' }] },
    { label: 'claude-1', who: 'work@example.com', plan: 'Pro', exhausted: true, limits: [{ label: '5 часов', pct: 100, reset: 'через 1 ч 05 мин' }, { label: 'Неделя', pct: 71, reset: 'через 2 дн' }] },
  ] },
  { provider: 'codex', accounts: [
    { label: 'codex', who: 'me@example.com', plan: 'Plus', exhausted: false, limits: [{ label: '5 часов', pct: 64, reset: 'через 3 ч 40 мин' }, { label: 'Неделя', pct: 33, reset: 'через 5 дн' }] },
  ] },
  { provider: 'gemini', accounts: [
    { label: 'antigravity', who: 'me@example.com', plan: 'AI Pro', exhausted: false, limits: [{ label: 'Сутки', pct: 12, reset: 'через 9 ч' }] },
  ] },
];
const SERVER = { name: 'my-laptop', url: 'https://sample-words-here.trycloudflare.com', version: '0.2.0' };
const SUGGEST = [
  { ic: 'term', t: 'Проверить статус репозитория', s: 'git status и сводка правок', p: 'Проверь статус репозитория' },
  { ic: 'edit', t: 'Внести правку в файл', s: 'Покажет карточку подтверждения', p: 'Внеси правку в файл chat.rs' },
  { ic: 'spark', t: 'Спроси меня, как лучше', s: 'Вопрос агента с вариантами ответа', p: 'Спроси меня, как лучше сделать кэш' },
  { ic: 'list', t: 'Составить план работ', s: 'План с прогрессом по шагам', p: 'Составь план работ по переносу в SwiftUI' },
  { ic: 'bolt', t: 'Собрать проект и тесты', s: 'Сборка с ошибкой и автоисправлением', p: 'Собери проект и прогони тесты' },
];

/* ============================== состояние ============================== */
const KEY = 'ma-web-v2';
const now = Date.now();
const MIN = 60e3, HOUR = 3600e3;

function seed() {
  const pick = (provider, model, effort = null, mode = 'Ask') => ({ provider, model, effort, mode, ultra: false, fast: false });
  const u = (text, images) => ({ id: uid(), type: 'user', text, images: images || [] });
  const tx = text => ({ id: uid(), type: 'text', text });
  return {
    v: 2, paired: false, faceId: false, theme: 'dark', size: 'm',
    notif: { approvals: true, done: true }, col: {}, cur: 'c1', draftFolder: 'my-agents',
    folders: ['my-agents', 'work/landing', 'work/blog', 'Документы'],
    pick: pick('claude', 'sonnet-5-5', 'high', 'Ask'),
    chats: [
      { id: 'c1', title: 'IOS клиент my agents', folder: 'my-agents', updated: now - 2 * MIN, pin: true, ctx: 42, pick: pick('claude', 'sonnet-5-5', 'high', 'Ask'), queue: [], items: [
        u('Переделай экран чата под чистый iOS-стиль — убери лишние рамки, сделай композер плавающим.', [{ fake: true, name: 'screenshot.png' }]),
        { id: uid(), type: 'think', secs: 9, open: false, text: 'Нужно посмотреть, как сейчас устроены ChatView и ComposerView. Рамки в основном на карточках сообщений — их можно заменить слоями фона. Композер объединю в одну капсулу: поле, кнопка вложений, чип модели и кнопка отправки.' },
        { id: uid(), type: 'tools', open: false, tools: [
          { name: 'Read', arg: 'ios/MyAgents/Views/ChatView.swift', status: 'ok', out: '348 строк' },
          { name: 'Read', arg: 'ios/MyAgents/Views/ComposerView.swift', status: 'ok', out: '407 строк' },
          { name: 'Edit', arg: 'ios/MyAgents/Views/ComposerView.swift', status: 'ok', out: '@@ -41,12 +41,18 @@\n-    .overlay(RoundedRectangle(cornerRadius: 12).stroke(Theme.border))\n+    .background(Theme.surface, in: RoundedRectangle(cornerRadius: 26))\n+    .shadow(color: .black.opacity(0.25), radius: 12, y: 6)', diff: true },
          { name: 'Bash', arg: 'xcodebuild -scheme MyAgents build', status: 'ok', out: '** BUILD SUCCEEDED **' },
        ] },
        tx('Готово. Что изменил:\n\n- **Лента** без рамок: слои фона вместо обводок, ответ агента идёт прямо по странице\n- **Композер** — одна плавающая капсула с вложениями и выбором модели\n- **Топ-бар** стал стеклянным, кольцо контекста переехало под заголовок\n\nКлючевое место в `ComposerView.swift`:\n\n```swift\nHStack(spacing: 8) {\n    AttachButton()\n    ModelChip(pick: store.pick)\n    Spacer()\n    SendButton(state: store.sendState)\n}\n.padding(6)\n.background(Theme.surface, in: Capsule())\n```'),
        { id: uid(), type: 'plan', title: 'План переноса дизайна', items: [{ t: 'Сайдбар и поиск', s: 'done' }, { t: 'Лента сообщений', s: 'done' }, { t: 'Композер и шит модели', s: 'done' }, { t: 'Лимиты и настройки', s: 'doing' }, { t: 'Анимации и haptics', s: 'pending' }] },
        u('А карточку подтверждения тоже поправь, она слишком громоздкая'),
        { id: uid(), type: 'approval', state: 'pending', tool: 'Edit', arg: 'ios/MyAgents/Views/MessageViews.swift', desc: 'Агент хочет изменить файл', body: '@@ -612,9 +612,7 @@\n-    VStack(spacing: 16) {\n-        header\n-        Divider()\n-        details\n-        buttons\n-    }\n+    VStack(alignment: .leading, spacing: 12) {\n+        header\n+        details\n+        buttons\n+    }', diff: true },
      ] },
      { id: 'c2', title: 'Рефакторинг remote/tunnel.rs', folder: 'my-agents', updated: now - 14 * MIN, pin: false, ctx: 27, pick: pick('codex', 'gpt-5-5-codex', 'high', 'Ask'), queue: [], items: [
        u('Вынеси перезапуск cloudflared в отдельную функцию'),
        { id: uid(), type: 'ask', state: 'pending', q: 'Как перезапускать туннель при обрыве?', opts: [{ t: 'С экспоненциальной паузой', d: '1, 2, 4, 8… секунд, максимум минута' }, { t: 'Сразу, без паузы', d: 'Быстрее, но может зациклиться' }, { t: 'Только по команде', d: 'Автоперезапуск отключён' }], answer: null },
      ] },
      { id: 'c3', title: 'Fix scroll jitter', folder: 'my-agents', updated: now - 3 * HOUR, pin: false, ctx: 61, pick: pick('gemini', 'gemini-4-neon', 'high', 'Auto'), queue: [], items: [
        u('Лента дёргается, когда приходит новый кусок текста'), tx('Причина — пересчёт высоты ячейки при каждом чанке. Решение: накапливать текст в буфере и обновлять не чаще, чем раз в 50 мс.\n\n```swift\nlet throttled = chunks.throttle(for: .milliseconds(50), latest: true)\n```') ] },
      { id: 'c4', title: 'Лендинг для кофейни', folder: 'work/landing', updated: now - 20 * HOUR, pin: false, ctx: 35, pick: pick('claude', 'opus-5-5', 'high', 'Edits'), queue: [], items: [
        u('Набросай структуру лендинга для кофейни'), tx('Структура лендинга:\n\n1. **Первый экран** — название, фото зала и кнопка «Забронировать»\n2. **Меню** — три популярных напитка\n3. **Как нас найти** — карта и часы работы\n\nЦвета — тёплые, шрифт — без засечек.') ] },
      { id: 'c5', title: 'Пост для блога', folder: 'work/blog', updated: now - 30 * HOUR, pin: false, ctx: 12, pick: pick('claude', 'sonnet-5-5', 'high', 'Ask'), queue: [], items: [
        u('Напиши короткий анонс поста про Rust'), tx('**Почему мы переписали десктоп на Rust** — меньше памяти, быстрый старт и ни одного падения за месяц. Рассказываем, что получилось и что нет.') ] },
      { id: 'c6', title: 'Заметки по английскому', folder: '', updated: now - 4 * 86400e3, pin: false, ctx: 8, pick: pick('codex', 'gpt-5-5', 'medium', 'Ask'), queue: [], items: [
        u('Дай 5 collocations для Writing Task 2'), tx('1. **raise awareness** of an issue\n2. **pose a serious threat** to\n3. **take drastic measures**\n4. **bear the brunt** of\n5. **spark a debate** about') ] },
    ],
  };
}

function load() {
  try {
    const s = JSON.parse(localStorage.getItem(KEY));
    if (s && s.v === 2) { s.chats.forEach(c => { c.running = false; c.items.forEach(i => { i.live = false; if (i.type === 'tools') i.tools.forEach(t => { if (t.status === 'running') t.status = 'failed'; }); }); }); return s; }
  } catch (e) {}
  return seed();
}
let S = load();
let saveT;
function save() {
  clearTimeout(saveT);
  saveT = setTimeout(() => {
    try { localStorage.setItem(KEY, JSON.stringify(S, (k, v) => (k === 'running' ? undefined : v))); }
    catch (e) { try { S.chats.forEach(c => c.items.forEach(i => { if (i.type === 'user') i.images = (i.images || []).map(m => ({ fake: true, name: m.name })); })); localStorage.setItem(KEY, JSON.stringify(S)); } catch (e2) {} }
  }, 250);
}

const T = { atts: [], stick: true, search: '', runs: {}, narrow: false, longFired: false };
const chat = () => S.chats.find(c => c.id === S.cur) || null;
const pendingOf = c => c.items.filter(i => (i.type === 'approval' || i.type === 'ask') && i.state === 'pending').length;
const model = () => (CATALOG[S.pick.provider].find(m => m.id === S.pick.model) || CATALOG[S.pick.provider][0]);

/* ============================== разметка текста ============================== */
function inline(s) {
  return s.replace(/`([^`\n]+)`/g, '<code>$1</code>').replace(/\*\*([^*\n]+)\*\*/g, '<strong>$1</strong>');
}
function md(src) {
  const blocks = [];
  src = String(src).replace(/```(\w*)\n([\s\S]*?)(```|$)/g, (m, lang, code) => { blocks.push({ lang, code: code.replace(/\n$/, '') }); return `\n\u0000${blocks.length - 1}\u0000\n`; });
  const lines = esc(src).split('\n');
  let out = '', para = [], list = null;
  const flushP = () => { if (para.length) { out += `<p>${inline(para.join('<br>'))}</p>`; para = []; } };
  const flushL = () => { if (list) { out += `<${list.t}>${list.items.map(i => `<li>${inline(i)}</li>`).join('')}</${list.t}>`; list = null; } };
  for (const ln of lines) {
    let m;
    if ((m = ln.match(/^\u0000(\d+)\u0000$/))) { flushP(); flushL(); const b = blocks[+m[1]]; out += `<div class="codeblock"><div class="ch"><span>${esc(b.lang || 'код')}</span><button class="cp" data-a="copycode">${ic('copy', 'xs')}Копировать</button></div><pre>${esc(b.code)}</pre></div>`; }
    else if ((m = ln.match(/^\s*[-*•]\s+(.*)/))) { flushP(); if (!list || list.t !== 'ul') { flushL(); list = { t: 'ul', items: [] }; } list.items.push(m[1]); }
    else if ((m = ln.match(/^\s*\d+[.)]\s+(.*)/))) { flushP(); if (!list || list.t !== 'ol') { flushL(); list = { t: 'ol', items: [] }; } list.items.push(m[1]); }
    else if ((m = ln.match(/^#{1,3}\s+(.*)/))) { flushP(); flushL(); out += `<h3>${inline(m[1])}</h3>`; }
    else if (!ln.trim()) { flushP(); flushL(); }
    else { flushL(); para.push(ln); }
  }
  flushP(); flushL();
  return out;
}

/* ============================== отрисовка ленты ============================== */
function imgHTML(m) {
  if (m.fake) return `<div class="im"><div class="fake-shot"><div style="display:flex;gap:4px"><i style="width:7px;height:7px;border-radius:50%;background:#e8705f"></i><i style="width:7px;height:7px;border-radius:50%;background:#e8b650"></i><i style="width:7px;height:7px;border-radius:50%;background:#6ccb8d"></i></div><i style="width:60%;background:#4b7bec"></i><i style="width:80%;background:#555"></i><i style="width:70%;background:#3d9a5c"></i><i style="width:50%;background:#c44"></i></div><em>${esc(m.name)}</em></div>`;
  if (m.file) return `<div class="im" style="display:grid;place-items:center;color:var(--text-2)">${ic('file')}<em>${esc(m.name)}</em></div>`;
  return `<div class="im" style="background-image:url('${m.src}')"><em>${esc(m.name || '')}</em></div>`;
}
function stIcon(s) { return s === 'running' ? '<span class="st"><span class="spin"></span></span>' : s === 'ok' ? `<span class="st ok">${ic('check', 'sm')}</span>` : `<span class="st failed">${ic('x', 'sm')}</span>`; }

function itemHTML(it) {
  const id = `data-id="${it.id}"`;
  switch (it.type) {
    case 'user':
      return `<div class="msg-user" ${id}>${it.images && it.images.length ? `<div class="imgs">${it.images.map(imgHTML).join('')}</div>` : ''}${it.text ? `<div class="bubble">${esc(it.text)}</div>` : ''}</div>`;
    case 'think':
      return `<div class="fold ${it.open ? 'open' : ''}" ${id}><button class="fold-h" data-a="fold" data-id="${it.id}">${ic('spark', 'sm')}<span class="${it.live ? 'shimmer' : ''}">${it.live ? 'Думаю…' : 'Размышления'}</span>${it.live ? '' : `<span class="meta">· ${it.secs} с</span>`}${ic('chevR', 'sm chev')}</button><div class="fold-b"><div class="think-text">${esc(it.text)}</div></div></div>`;
    case 'tools': {
      const run = it.tools.some(t => t.status === 'running');
      const n = it.tools.length;
      return `<div class="fold ${it.open ? 'open' : ''}" ${id}><button class="fold-h" data-a="fold" data-id="${it.id}">${ic('term', 'sm')}<span class="${run ? 'shimmer' : ''}">${run ? 'Работаю…' : 'Ход работы'}</span><span class="meta">· ${n} ${plural(n, ['шаг', 'шага', 'шагов'])}</span>${ic('chevR', 'sm chev')}</button><div class="fold-b">${it.tools.map((t, i) => `<div class="tool ${t.open ? 'open' : ''} ${t.diff ? 'diff' : ''}"><button class="tool-r" data-a="tool" data-id="${it.id}" data-i="${i}">${stIcon(t.status)}<span class="tool-n">${esc(t.name)}</span><span class="tool-a">${esc(t.arg)}</span></button>${t.out ? `<div class="tool-o">${t.diff ? esc(t.out).split('\n').map(l => l[0] === '+' ? `<span class="a">${l}</span>` : l[0] === '-' ? `<span class="d">${l}</span>` : l).join('\n') : esc(t.out)}</div>` : ''}</div>`).join('')}</div></div>`;
    }
    case 'text':
      return `<div class="msg-text" ${id}>${md(it.text)}${it.live ? '<span class="caret"></span>' : ''}</div>`;
    case 'plan': {
      const done = it.items.filter(i => i.s === 'done').length;
      return `<div class="card plan" ${id}><div class="card-h"><span class="badge info">${ic('list', 'sm')}</span>${esc(it.title)}<small>${done}/${it.items.length}</small></div><div class="prog"><i style="width:${done / it.items.length * 100}%"></i></div>${it.items.map(i => `<div class="plan-i ${i.s}"><span class="pc">${i.s === 'done' ? ic('check', 'xs') : ''}</span><span>${esc(i.t)}</span></div>`).join('')}</div>`;
    }
    case 'approval':
      if (it.state !== 'pending') return `<div class="card done" ${id}><div class="card-h">${it.state === 'allowed' ? `<span class="st ok">${ic('check', 'sm')}</span>Разрешено` : `<span class="st failed">${ic('x', 'sm')}</span>Отклонено`} · ${esc(it.tool)} <span style="color:var(--text-3);font-family:var(--mono);font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(it.arg)}</span></div></div>`;
      return `<div class="card" ${id}><div class="card-h"><span class="badge warn">${ic('shield', 'sm')}</span>Нужно подтверждение<small>${esc(it.tool)}</small></div><p>${esc(it.desc)}: <b style="color:var(--text);font-weight:600">${esc(it.arg)}</b></p>${it.body ? `<div class="code-mini diff">${it.diff ? esc(it.body).split('\n').map(l => l[0] === '+' ? `<span class="a">${l}</span>` : l[0] === '-' ? `<span class="d">${l}</span>` : l).join('\n') : esc(it.body)}</div>` : ''}<div class="btns"><button class="btn dng" data-a="approve" data-id="${it.id}" data-v="deny">Отклонить</button><button class="btn pri" data-a="approve" data-id="${it.id}" data-v="allow">Разрешить</button></div><button data-a="approve" data-id="${it.id}" data-v="always" style="display:block;margin:10px auto 0;font-size:13px;color:var(--text-3);font-weight:500">Разрешать всё в этом чате</button></div>`;
    case 'ask':
      if (it.state !== 'pending') return `<div class="card done" ${id}><div class="card-h"><span class="st ok">${ic('check', 'sm')}</span>${esc(it.q)} · <span style="color:var(--text)">${esc(it.answer || '')}</span></div></div>`;
      return `<div class="card" ${id}><div class="card-h"><span class="badge info">${ic('spark', 'sm')}</span>Вопрос агента</div><p style="color:var(--text);font-size:15px">${esc(it.q)}</p><div class="opts">${it.opts.map((o, i) => `<button class="opt" data-a="askopt" data-id="${it.id}" data-i="${i}"><span class="n">${i + 1}</span><div><b>${esc(o.t)}</b>${o.d ? `<span>${esc(o.d)}</span>` : ''}</div></button>`).join('')}</div><div class="ask-in"><input placeholder="Свой вариант…" data-askin="${it.id}" enterkeyhint="send" /><button data-a="asksend" data-id="${it.id}">${ic('up', 'sm')}</button></div></div>`;
    case 'notice':
      return `<div class="notice" ${id}>${ic('alert')}<div>${esc(it.text)}${it.action ? `<button data-a="${it.action.a}" data-id="${it.id}">${esc(it.action.t)}</button>` : ''}</div></div>`;
    case 'stopped':
      return `<div class="stopped" ${id}>Остановлено</div>`;
  }
  return '';
}

function emptyHTML() {
  const f = S.draftFolder;
  return `<div class="empty"><img class="logo" src="img/logo.svg" alt=""><h2>Чем займёмся?</h2><p>Выбери рабочую папку на ПК<br>и отправь задачу агенту</p><button class="chip" data-a="folderpick">${ic('folder', 'sm')}${esc(f ? f.split('/').pop() : 'Без папки')}${ic('chevD', 'xs')}</button><div class="sugg">${SUGGEST.map((s, i) => `<button class="sg" data-a="sugg" data-i="${i}"><span class="si">${ic(s.ic, 'sm')}</span><div><b>${esc(s.t)}</b><span>${esc(s.s)}</span></div><span class="go">${ic('go', 'sm')}</span></button>`).join('')}</div></div>`;
}

/* ============================== каркас ============================== */
function renderShell() {
  $('#app').innerHTML = `
    <div class="topbar">
      <button class="tb-btn" data-a="menu" id="b-menu" aria-label="Чаты">${ic('menu')}</button>
      <button class="tb-title" data-a="chatmenu" id="b-title"></button>
      <button class="tb-btn" data-a="newchat" aria-label="Новый чат">${ic('edit')}</button>
    </div>
    <div id="scroll"><div id="feed"></div></div>
    <button id="down" data-a="down" aria-label="Вниз">${ic('down', 'sm')}</button>
    <div class="composer">
      <div id="qbox"></div>
      <div class="cbox">
        <div class="atts" id="atts" hidden></div>
        <textarea id="inp" rows="1" placeholder="Написать агенту…" enterkeyhint="send"></textarea>
        <div class="crow">
          <button class="cbtn" data-a="attach" aria-label="Вложить">${ic('plus')}</button>
          <button class="pick" data-a="model" id="pick"></button>
          <button class="send off" data-a="send" id="send" aria-label="Отправить"></button>
        </div>
      </div>
    </div>`;
  const sc = $('#scroll');
  sc.addEventListener('scroll', () => { T.stick = sc.scrollHeight - sc.scrollTop - sc.clientHeight < 90; $('#down').classList.toggle('show', !T.stick && sc.scrollHeight > sc.clientHeight + 200); }, { passive: true });
  const inp = $('#inp');
  inp.addEventListener('input', () => { autosize(); renderSend(); });
  inp.addEventListener('keydown', e => { if (e.key === 'Enter' && !e.shiftKey && !T.narrow) { e.preventDefault(); sendMessage(); } });
}
function autosize() { const i = $('#inp'); i.style.height = 'auto'; i.style.height = Math.min(i.scrollHeight, 150) + 'px'; }

function renderTop() {
  const c = chat();
  const folder = c ? c.folder : S.draftFolder;
  const ctx = c ? c.ctx : 0;
  const circ = 2 * Math.PI * 5;
  $('#b-title').innerHTML = `<b>${esc(c ? c.title : 'Новый чат')}</b><span>${esc(folder ? folder.split('/').pop() : 'без папки')}${c ? ` · <svg class="ring" viewBox="0 0 14 14"><circle class="bg" cx="7" cy="7" r="5"/><circle class="fg" cx="7" cy="7" r="5" stroke-dasharray="${circ}" stroke-dashoffset="${circ * (1 - ctx / 100)}"/></svg>${ctx}%` : ''}</span>`;
  const other = S.chats.some(x => x.id !== S.cur && pendingOf(x) > 0);
  $('#b-menu').innerHTML = ic('menu') + (other ? '<i class="dot"></i>' : '');
}
function renderFeed(keepScroll) {
  const c = chat();
  const feed = $('#feed');
  if (!c || !c.items.length) { feed.innerHTML = emptyHTML(); feed.style.padding = '0'; $('#scroll').scrollTop = 0; $('#down').classList.remove('show'); return; }
  feed.style.padding = '';
  feed.innerHTML = c.items.map(itemHTML).join('');
  if (!keepScroll) { T.stick = true; scrollEnd(); }
}
function scrollEnd(smooth) { const sc = $('#scroll'); if (smooth) sc.scrollTo({ top: sc.scrollHeight, behavior: 'smooth' }); else sc.scrollTop = sc.scrollHeight; }
function appendItem(c, it) {
  if (c.id !== S.cur) return;
  const feed = $('#feed');
  if (feed.querySelector('.empty')) { feed.innerHTML = ''; feed.style.padding = ''; }
  feed.insertAdjacentHTML('beforeend', itemHTML(it));
  if (T.stick) scrollEnd();
}
function updItem(c, it) {
  if (c.id !== S.cur) return;
  const el = $(`#feed [data-id="${it.id}"]`);
  if (!el) return;
  const wasOpen = el.querySelector('.tool-o') && null;
  el.outerHTML = itemHTML(it);
  if (T.stick) scrollEnd();
}
function renderPick() {
  const p = PROVIDERS[S.pick.provider], m = model();
  $('#pick').innerHTML = `<img src="${p.icon}" alt=""><span class="nm">${esc(m.name)}</span><span class="md">· ${MODES[S.pick.mode].t}</span>${ic('chevD', 'xs')}`;
}
function renderSend() {
  const c = chat(), b = $('#send');
  const has = $('#inp').value.trim() || T.atts.length;
  const running = c && c.running;
  b.className = 'send' + (running && !has ? ' stop' : !has ? ' off' : '');
  b.innerHTML = running && !has ? '<span class="sq"></span>' : ic('up');
  b.setAttribute('aria-label', running && !has ? 'Остановить' : running ? 'В очередь' : 'Отправить');
}
function renderAtts() {
  const a = $('#atts');
  a.hidden = !T.atts.length;
  a.innerHTML = T.atts.map((x, i) => `<div class="att" style="${x.src ? `background-image:url('${x.src}')` : ''}">${x.src ? '' : ic('file', 'sm')}<button class="rm" data-a="rmatt" data-i="${i}">${ic('x', 'xs')}</button></div>`).join('');
  renderSend();
}
function renderQueue() {
  const c = chat(), q = $('#qbox');
  q.style.cssText = 'display:flex;flex-direction:column;gap:8px;margin-bottom:' + ((c && c.queue.length) ? '8px' : '0');
  q.innerHTML = c ? c.queue.map(m => `<div class="queued"><div class="qh">${ic('refresh', 'xs')}В очереди</div>${esc(m.text || 'Вложение')}<div class="qa"><button data-a="qsteer" data-id="${m.id}">Отправить сейчас</button><button class="x" data-a="qdel" data-id="${m.id}">Убрать</button></div></div>`).join('') : '';
}
function renderAll() { renderTop(); renderFeed(); renderPick(); renderQueue(); renderSend(); }

function openChat(id) {
  const c = S.chats.find(x => x.id === id); if (!c) return;
  S.cur = id; S.pick = { ...c.pick };
  closeSidebar(); renderAll(); save();
}
function newChat() {
  const c = chat();
  S.cur = null; S.draftFolder = c ? c.folder : S.draftFolder;
  closeSidebar(); renderAll(); save(); $('#inp').focus();
}

/* ============================== тосты / диалоги ============================== */
let toastT;
function toast(msg, icon = 'check') {
  const t = $('#toast'); t.innerHTML = ic(icon, 'sm') + esc(msg); t.classList.add('show');
  clearTimeout(toastT); toastT = setTimeout(() => t.classList.remove('show'), 2000);
}
function dialog({ title, msg, input, ok = 'ОК', cancel = 'Отмена', danger }) {
  return new Promise(res => {
    const w = $('#dlg-wrap');
    w.innerHTML = `<div class="dlg"><div class="in"><h4>${esc(title)}</h4>${msg ? `<p>${esc(msg)}</p>` : ''}${input !== undefined ? `<input id="dlg-in" value="${esc(input)}" />` : ''}</div><div class="ac">${cancel ? `<button data-d="0">${esc(cancel)}</button>` : ''}<button data-d="1" class="${danger ? 'dng' : ''}">${esc(ok)}</button></div></div>`;
    w.classList.add('show');
    const inp = $('#dlg-in'); if (inp) { inp.focus(); inp.select(); }
    const done = v => { w.classList.remove('show'); w.onclick = null; res(v); };
    w.onclick = e => { const b = e.target.closest('[data-d]'); if (b) done(b.dataset.d === '1' ? (inp ? inp.value.trim() : true) : null); else if (e.target === w) done(null); };
    if (inp) inp.onkeydown = e => { if (e.key === 'Enter') done(inp.value.trim()); };
  });
}
function copyText(t) {
  const fallback = () => { const a = document.createElement('textarea'); a.value = t; document.body.appendChild(a); a.select(); try { document.execCommand('copy'); } catch (e) {} a.remove(); };
  try { navigator.clipboard ? navigator.clipboard.writeText(t).catch(fallback) : fallback(); } catch (e) { fallback(); }
  toast('Скопировано');
}

/* ============================== шиты ============================== */
let sheetFn = null, sheetEl = null;
function openSheet(fn) {
  sheetFn = fn;
  const wrap = $('#sheet-wrap');
  if (sheetEl) sheetEl.remove();
  sheetEl = document.createElement('div');
  sheetEl.className = 'sheet';
  wrap.appendChild(sheetEl);
  sheetEl.innerHTML = fn();
  wrap.classList.add('show');
  setTimeout(() => sheetEl && sheetEl.classList.add('show'), 30);
}
function refreshSheet() { if (sheetEl && sheetFn) { const b = $('.sheet-b', sheetEl); const st = b ? b.scrollTop : 0; sheetEl.innerHTML = sheetFn(); const nb = $('.sheet-b', sheetEl); if (nb) nb.scrollTop = st; } }
function closeSheet() {
  const el = sheetEl; if (!el) return;
  sheetEl = null; sheetFn = null;
  el.classList.remove('show'); el.style.transform = '';
  $('#sheet-wrap').classList.remove('show');
  setTimeout(() => el.remove(), 400);
}
const sheetHead = (title, extra = '') => `<div class="grab"><i></i></div><div class="sheet-h"><h3>${title}</h3>${extra}<button class="x" data-a="closesheet">${ic('x', 'sm')}</button></div>`;

/* — модель и режим — */
function modelSheet() {
  const p = S.pick, ms = CATALOG[p.provider], m = model();
  return sheetHead('Агент и режим') + `<div class="sheet-b">
    <div class="seg">${Object.entries(PROVIDERS).map(([k, v]) => `<button class="${p.provider === k ? 'on' : ''}" data-a="prov" data-v="${k}"><img src="${v.icon}" alt="">${v.name}</button>`).join('')}</div>
    <div class="lbl">Модель · ${PROVIDERS[p.provider].cli}</div>
    <div class="list">${ms.map(x => `<button class="li" data-a="mdl" data-v="${x.id}"><div class="tx"><b>${esc(x.name)}</b><span>${esc(x.desc)}</span></div>${x.id === p.model ? `<span class="ck">${ic('check')}</span>` : ''}</button>`).join('')}</div>
    ${m.efforts.length ? `<div class="lbl">Глубина размышлений</div><div class="eff">${m.efforts.map(e => `<button class="${p.effort === e ? 'on' : ''}" data-a="eff" data-v="${e}">${EFF[e]}</button>`).join('')}</div>` : ''}
    <div class="lbl">Режим</div>
    <div class="list">${Object.entries(MODES).map(([k, v]) => `<button class="li" data-a="mode" data-v="${k}"><div class="tx"><b>${v.t}</b><span>${v.h}</span></div>${p.mode === k ? `<span class="ck">${ic('check')}</span>` : ''}</button>`).join('')}</div>
    ${(m.fast || p.provider === 'claude') ? `<div class="lbl">Дополнительно</div><div class="list">
      ${p.provider === 'claude' ? `<button class="li" data-a="togopt" data-v="ultra"><div class="tx"><b>Ultra think</b><span>Максимум токенов на размышления</span></div><span class="tog ${p.ultra ? 'on' : ''}"></span></button>` : ''}
      ${m.fast ? `<button class="li" data-a="togopt" data-v="fast"><div class="tx"><b>Быстрый режим</b><span>Быстрее ответы, расход лимита выше</span></div><span class="tog ${p.fast ? 'on' : ''}"></span></button>` : ''}
    </div>` : ''}
  </div>`;
}
function setPick(patch) {
  S.pick = { ...S.pick, ...patch };
  const c = chat(); if (c) c.pick = { ...S.pick };
  renderPick(); save();
}

/* — лимиты — */
function limitsSheet() {
  const cls = p => p >= 90 ? 'b' : p >= 65 ? 'w' : '';
  return sheetHead('Лимиты') + `<div class="sheet-b">${LIMITS.map(pr => pr.accounts.map(a => `<div class="lim-card"><div class="lim-h"><img src="${PROVIDERS[pr.provider].icon}" alt=""><div><b>${esc(a.label)}</b><span>${esc(a.who)}</span></div><span class="pl ${a.exhausted ? 'x' : ''}">${a.exhausted ? 'Исчерпан' : esc(a.plan)}</span></div>${a.limits.map(l => `<div class="lim-r"><div class="t"><b style="font-weight:500">${l.label}</b><span>${l.pct}% · сброс ${l.reset}</span></div><div class="bar"><i class="${cls(l.pct)}" style="width:${l.pct}%"></i></div></div>`).join('')}</div>`).join('')).join('')}<div class="foot">Данные обновляются с ПК каждые 30 секунд</div></div>`;
}

/* — вложения — */
function attachSheet() {
  return sheetHead('Добавить') + `<div class="sheet-b"><div class="list">
    <button class="li" data-a="pickimg"><span class="lead b">${ic('image', 'sm')}</span><div class="tx"><b>Фото из галереи</b></div></button>
    <button class="li" data-a="pickcam"><span class="lead g">${ic('camera', 'sm')}</span><div class="tx"><b>Снять фото</b></div></button>
    <button class="li" data-a="pickfile"><span class="lead o">${ic('file', 'sm')}</span><div class="tx"><b>Файл</b></div></button>
  </div></div>`;
}

/* — выбор папки — */
function folderSheet() {
  const cur = S.draftFolder || '';
  return sheetHead('Рабочая папка') + `<div class="sheet-b"><div class="list">
    ${S.folders.map(f => `<button class="li" data-a="setfolder" data-v="${esc(f)}"><span class="lead">${ic('folder', 'sm')}</span><div class="tx"><b>${esc(f.split('/').pop())}</b>${f.includes('/') ? `<span>${esc(f)}</span>` : ''}</div>${cur === f ? `<span class="ck">${ic('check')}</span>` : ''}</button>`).join('')}
    <button class="li" data-a="setfolder" data-v=""><span class="lead">${ic('x', 'sm')}</span><div class="tx"><b>Без папки</b></div>${cur === '' ? `<span class="ck">${ic('check')}</span>` : ''}</button>
  </div><div class="list" style="margin-top:12px"><button class="li" data-a="addfolder"><span class="lead g">${ic('plus', 'sm')}</span><div class="tx"><b>Добавить папку…</b></div></button></div></div>`;
}

/* — меню чата — */
function chatSheet(id) {
  const c = S.chats.find(x => x.id === id); if (!c) return '';
  return sheetHead(esc(c.title).slice(0, 40)) + `<div class="sheet-b"><div class="list">
    <button class="li" data-a="c-pin" data-id="${id}"><span class="lead">${ic('pin', 'sm')}</span><div class="tx"><b>${c.pin ? 'Открепить' : 'Закрепить'}</b></div></button>
    <button class="li" data-a="c-ren" data-id="${id}"><span class="lead">${ic('edit', 'sm')}</span><div class="tx"><b>Переименовать</b></div></button>
    <button class="li" data-a="c-copy" data-id="${id}"><span class="lead">${ic('copy', 'sm')}</span><div class="tx"><b>Скопировать диалог</b></div></button>
    <button class="li dng" data-a="c-del" data-id="${id}"><span class="lead r">${ic('trash', 'sm')}</span><div class="tx"><b>Удалить чат</b></div></button>
  </div></div>`;
}

/* ============================== сайдбар ============================== */
function chatRow(c) {
  const pn = pendingOf(c), p = PROVIDERS[c.pick.provider];
  return `<button class="row ${c.id === S.cur ? 'cur' : ''}" data-a="openchat" data-id="${c.id}"><img src="${p.icon}" alt=""><div class="tx"><b>${esc(c.title)}</b><span>${esc(c.folder ? c.folder.split('/').pop() : 'без папки')} · ${ago(c.updated)}</span></div>${c.running ? '<span class="spin"></span>' : pn ? `<span class="bd">${pn}</span>` : c.pin ? `<span class="pn">${ic('pin', 'xs')}</span>` : ''}</button>`;
}
function buildTree() {
  const root = { name: '', path: '', chats: [], children: [] };
  const get = path => { let n = root; let acc = ''; for (const part of path.split('/')) { acc = acc ? acc + '/' + part : part; let ch = n.children.find(x => x.name === part); if (!ch) { ch = { name: part, path: acc, chats: [], children: [] }; n.children.push(ch); } n = ch; } return n; };
  S.folders.forEach(f => get(f));
  S.chats.filter(c => !c.pin && c.folder).forEach(c => get(c.folder).chats.push(c));
  return root;
}
function nodeHTML(n, depth) {
  const total = n => n.chats.length + n.children.reduce((a, c) => a + total(c), 0);
  const col = S.col[n.path];
  const body = col ? '' : n.chats.sort((a, b) => b.updated - a.updated).map(chatRow).join('') + n.children.map(c => nodeHTML(c, depth + 1)).join('');
  return `<button class="sec-h ${col ? 'col' : ''}" data-a="sec" data-v="${esc(n.path)}">${ic('chevD', 'xs chev')}${ic('folder', 'xs')}<span>${esc(n.name)}</span><span class="cnt">${total(n) || ''}</span></button>${body ? `<div class="${depth ? '' : ''}folder-l">${body}</div>` : ''}`;
}
function renderSidebar() {
  const q = T.search.trim().toLowerCase();
  let list = '';
  if (q) {
    const r = S.chats.filter(c => (c.title + ' ' + c.folder).toLowerCase().includes(q)).sort((a, b) => b.updated - a.updated);
    list = r.length ? `<div class="sec-h" style="pointer-events:none">Результаты</div>` + r.map(chatRow).join('') : `<div class="sb-empty">Ничего не найдено</div>`;
  } else {
    const pins = S.chats.filter(c => c.pin).sort((a, b) => b.updated - a.updated);
    const root = buildTree();
    const loose = S.chats.filter(c => !c.pin && !c.folder).sort((a, b) => b.updated - a.updated);
    list = (pins.length ? `<div class="sec-h" style="pointer-events:none">${ic('pin', 'xs')}Закреплённые</div>` + pins.map(chatRow).join('') : '')
      + root.children.map(n => nodeHTML(n, 0)).join('')
      + (loose.length ? `<div class="sec-h" style="pointer-events:none">Без папки</div>` + loose.map(chatRow).join('') : '');
  }
  const lim = LIMITS.map(pr => { const a = pr.accounts.find(x => !x.exhausted) || pr.accounts[0]; const l = a.limits[0]; return `<div class="mini"><img src="${PROVIDERS[pr.provider].icon}" alt=""><div class="bar"><i class="${l.pct >= 90 ? 'b' : l.pct >= 65 ? 'w' : ''}" style="width:${l.pct}%"></i></div><em>${l.pct}%</em></div>`; }).join('');
  const keep = $('#sb-q'); const val = keep ? keep.value : T.search;
  $('#sidebar').innerHTML = `<div class="sb-top"><label class="search">${ic('search', 'sm')}<input id="sb-q" placeholder="Поиск по чатам" value="${esc(val)}" autocomplete="off" /></label><button class="sb-new" data-a="newchat" aria-label="Новый чат">${ic('edit', 'sm')}</button></div><div class="sb-list">${list}</div><div class="dock"><button class="dock-lim" data-a="limits">${lim}</button><button class="dock-gear" data-a="settings" aria-label="Настройки">${ic('gear')}<i></i></button></div>`;
  const inp = $('#sb-q'); inp.oninput = () => { T.search = inp.value; const pos = inp.selectionStart; renderSidebar(); const n = $('#sb-q'); n.focus(); n.setSelectionRange(pos, pos); };
}
function openSidebar() { renderSidebar(); $('#sidebar').style.transition = ''; $('#sidebar').style.transform = ''; $('#sidebar').classList.add('open'); $('#scrim').classList.add('show'); $('#scrim').style.opacity = ''; $('#inp').blur(); }
function closeSidebar() { const s = $('#sidebar'); s.style.transition = ''; s.style.transform = ''; s.classList.remove('open'); $('#scrim').classList.remove('show'); $('#scrim').style.opacity = ''; }

/* ============================== настройки (страница) ============================== */
function settingsHTML() {
  const sw = (k, on) => `<span class="tog ${on ? 'on' : ''}" data-tog="${k}"></span>`;
  return `<div class="page-top"><button class="tb-btn" data-a="closepage" aria-label="Назад">${ic('back')}</button><h3>Настройки</h3><span class="sp"></span></div><div class="page-b">
    <div class="srv"><img src="img/logo.svg" alt=""><div><b>${SERVER.name}</b><span><i class="sdot"></i>Туннель активен</span></div></div>
    <div class="lbl">Подключение</div>
    <div class="list">
      <div class="li"><span class="lead g">${ic('globe', 'sm')}</span><div class="tx"><b>Адрес</b><span style="font-family:var(--mono);word-break:break-all">${SERVER.url}</span></div></div>
      <button class="li" data-a="ping"><span class="lead b">${ic('refresh', 'sm')}</span><div class="tx"><b>Проверить соединение</b></div></button>
      <div class="li"><span class="lead">${ic('phone', 'sm')}</span><div class="tx"><b>Это устройство</b></div><span class="val">iPhone</span></div>
      <div class="li"><span class="lead">${ic('info', 'sm')}</span><div class="tx"><b>Версия сервера</b></div><span class="val">${SERVER.version}</span></div>
    </div>
    <div class="lbl">Безопасность</div>
    <div class="list">
      <button class="li" data-a="tog" data-v="faceId"><span class="lead p">${ic('faceid', 'sm')}</span><div class="tx"><b>Блокировка Face ID</b><span>Спрашивать при открытии приложения</span></div>${sw('faceId', S.faceId)}</button>
      ${S.faceId ? `<button class="li" data-a="lockNow"><span class="lead">${ic('lock', 'sm')}</span><div class="tx"><b>Заблокировать сейчас</b></div></button>` : ''}
    </div>
    <div class="lbl">Уведомления</div>
    <div class="list">
      <button class="li" data-a="tog" data-v="notif.approvals"><span class="lead r">${ic('bell', 'sm')}</span><div class="tx"><b>Нужно подтверждение</b><span>Агент ждёт разрешения или ответа</span></div>${sw('notif.approvals', S.notif.approvals)}</button>
      <button class="li" data-a="tog" data-v="notif.done"><span class="lead g">${ic('check', 'sm')}</span><div class="tx"><b>Задача завершена</b><span>Когда агент закончил работу</span></div>${sw('notif.done', S.notif.done)}</button>
    </div>
    <div class="lbl">Внешний вид</div>
    <div class="list" style="padding:12px 14px;display:flex;flex-direction:column;gap:14px">
      <div><div style="font-size:13px;color:var(--text-3);margin-bottom:8px">Тема</div><div class="seg">${[['dark', 'Тёмная'], ['light', 'Светлая'], ['auto', 'Системная']].map(([k, t]) => `<button class="${S.theme === k ? 'on' : ''}" data-a="theme" data-v="${k}">${t}</button>`).join('')}</div></div>
      <div><div style="font-size:13px;color:var(--text-3);margin-bottom:8px">Размер текста</div><div class="seg">${[['s', 'Мелкий'], ['m', 'Обычный'], ['l', 'Крупный']].map(([k, t]) => `<button class="${S.size === k ? 'on' : ''}" data-a="size" data-v="${k}">${t}</button>`).join('')}</div></div>
    </div>
    <div class="lbl">Аккаунт</div>
    <div class="list">
      <button class="li" data-a="limits2"><span class="lead o">${ic('gauge', 'sm')}</span><div class="tx"><b>Лимиты аккаунтов</b></div>${ic('chevR', 'sm')}</button>
      <button class="li" data-a="reset"><span class="lead">${ic('refresh', 'sm')}</span><div class="tx"><b>Сбросить демо-данные</b></div></button>
      <button class="li dng" data-a="unpair"><span class="lead r">${ic('unlink', 'sm')}</span><div class="tx"><b>Отвязать устройство</b></div></button>
    </div>
    <div class="foot">My Agents для iOS · веб-прототип<br>Все данные в этом приложении демонстрационные</div>
  </div>`;
}
function openSettings() {
  closeSidebar();
  let pg = $('#pg-settings');
  if (!pg) { pg = document.createElement('div'); pg.className = 'page'; pg.id = 'pg-settings'; $('#pages').appendChild(pg); }
  pg.innerHTML = settingsHTML();
  setTimeout(() => pg.classList.add('show'), 30);
}
function closePage() { const pg = $('#pg-settings'); if (pg) pg.classList.remove('show'); }
function refreshSettings() { const pg = $('#pg-settings'); if (pg) { const b = $('.page-b', pg), st = b.scrollTop; pg.innerHTML = settingsHTML(); $('.page-b', pg).scrollTop = st; } }

function applyTheme() {
  const t = S.theme === 'auto' ? (matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark') : S.theme;
  document.documentElement.dataset.theme = t;
  document.documentElement.style.setProperty('--fs', { s: '14.5px', m: '15.5px', l: '17px' }[S.size]);
  const m = $('meta[name=theme-color]'); if (m) m.content = t === 'light' ? '#f7f5ef' : '#1b1b19';
}

/* ============================== привязка и Face ID ============================== */
function renderPair() {
  const w = $('#pair');
  w.innerHTML = `<img class="logo" src="img/logo.svg" alt=""><h1>Привязка к ПК</h1><p>Открой My Agents на компьютере → Настройки → Удалённый доступ и отсканируй QR-код</p>
    <div class="viewfinder" id="vf"><div class="qr"></div><i class="c tl"></i><i class="c tr"></i><i class="c bl"></i><i class="c br"></i><div class="scan"></div></div>
    <button class="btn pri block" style="max-width:300px" data-a="scan" id="scanbtn">${ic('qr', 'sm')}Сканировать QR</button>
    <div style="margin:22px 0 10px;color:var(--text-3);font-size:13px">или введи код вручную</div>
    <div class="pin-in"><input id="pin" maxlength="8" placeholder="• • • • • •" autocomplete="off" /><button class="btn sec" style="flex:none;width:96px" data-a="pincode">Войти</button></div>`;
  w.classList.add('show');
}
async function doPair(via) {
  const vf = $('#vf'), b = $('#scanbtn');
  if (via === 'scan') { vf.classList.add('ok'); b.innerHTML = '<span class="spin" style="border-top-color:var(--on-accent);border-color:rgba(0,0,0,.2)"></span>Подключаюсь…'; vib(15); await sleep(1100); }
  else { await sleep(500); }
  S.paired = true; save();
  $('#pair').classList.remove('show');
  toast(`Подключено к ${SERVER.name}`);
  if (S.faceId) showLock();
}
function showLock() {
  const w = $('#lock');
  w.innerHTML = `<img class="logo" src="img/logo.svg" alt=""><h1>My Agents</h1><p>Приложение заблокировано</p><div style="flex:1"></div><svg class="ico fid" id="fid" viewBox="0 0 24 24" style="stroke-width:1.1">${ICONS.faceid}</svg><button class="btn pri block" style="max-width:300px" data-a="unlock">Разблокировать с Face ID</button>`;
  w.classList.add('show');
}
async function doUnlock() {
  const f = $('#fid'); f.classList.add('go'); vib(15); await sleep(900);
  $('#lock').classList.remove('show');
}

/* ============================== вложения ============================== */
function shrink(file) {
  return new Promise(res => {
    const r = new FileReader();
    r.onload = () => {
      const img = new Image();
      img.onload = () => { const k = Math.min(1, 900 / Math.max(img.width, img.height)); const c = document.createElement('canvas'); c.width = img.width * k; c.height = img.height * k; c.getContext('2d').drawImage(img, 0, 0, c.width, c.height); res(c.toDataURL('image/jpeg', .78)); };
      img.onerror = () => res(null); img.src = r.result;
    };
    r.onerror = () => res(null); r.readAsDataURL(file);
  });
}
async function addFiles(files) {
  for (const f of files) {
    if (T.atts.length >= 6) { toast('Максимум 6 вложений', 'alert'); break; }
    if (f.type.startsWith('image/')) { const src = await shrink(f); if (src) T.atts.push({ src, name: f.name || 'фото.jpg' }); }
    else T.atts.push({ file: true, name: f.name });
  }
  renderAtts();
}

/* ============================== симулятор агента ============================== */
function pickScenario(text, mode) {
  const t = text.toLowerCase();
  if (mode === 'Plan' || /план/.test(t)) return 'plan';
  if (/лимит/.test(t)) return 'limit';
  if (/спроси|вопрос|как лучше|выбер/.test(t)) return 'ask';
  if (/собер|сборк|тест|build/.test(t)) return 'build';
  if (/правк|исправ|измени|поправ|файл|edit/.test(t)) return 'edit';
  if (/статус|git|репозитор/.test(t)) return 'status';
  return 'default';
}
function needsApproval(kind, mode) { return mode === 'Ask' ? (kind === 'edit' || kind === 'cmd') : mode === 'Edits' ? kind === 'cmd' : false; }

const DIFF = '@@ -88,7 +88,9 @@ fn render_chat(&mut self) {\n     let width = ui.available_width();\n-    ui.add(Frame::group(ui.style()));\n+    ui.add(Frame::none().fill(theme.surface));\n+    ui.add_space(6.0);\n     self.draw_messages(ui);';

function scenarioSteps(sc, text) {
  const q = text.length > 60 ? text.slice(0, 57) + '…' : text;
  switch (sc) {
    case 'status': return [
      { t: 'think', text: 'Нужно посмотреть состояние рабочей копии: git status и сводку по изменённым файлам.' },
      { t: 'tool', name: 'Bash', arg: 'git status --short', kind: 'read', out: ' M Cargo.toml\n M src/app.rs\n M src/config.rs\n M src/remote/mod.rs\n?? src/remote/tunnel.rs\n?? ios/design-prototype/' },
      { t: 'tool', name: 'Bash', arg: 'git diff --stat', kind: 'read', out: ' src/app.rs        | 142 ++++++++---\n src/config.rs     |  38 +++\n src/remote/mod.rs | 211 +++++++++----\n 3 files changed, 331 insertions(+), 60 deletions(-)' },
      { t: 'text', text: 'В рабочей копии **3 изменённых** и **2 новых файла**:\n\n- `src/app.rs` — запуск и остановка туннеля вместе с приложением\n- `src/config.rs` — настройки удалённого доступа\n- `src/remote/mod.rs` — адрес туннеля в QR\n- новые: `src/remote/tunnel.rs`, `ios/design-prototype/`\n\nКоммитов поверх `96a2e30` пока нет. Закоммитить?' },
    ];
    case 'edit': return [
      { t: 'think', text: 'Нужно открыть файл, найти место с рамкой группы и заменить её слоем фона.' },
      { t: 'tool', name: 'Read', arg: 'src/ui/chat.rs', kind: 'read', out: '812 строк' },
      { t: 'tool', name: 'Grep', arg: 'Frame::group', kind: 'read', out: 'src/ui/chat.rs:92: ui.add(Frame::group(ui.style()));' },
      { t: 'tool', name: 'Edit', arg: 'src/ui/chat.rs', kind: 'edit', body: DIFF, diff: true, out: DIFF, desc: 'Агент хочет изменить файл' },
      { t: 'text', text: 'Готово: заменил рамку группы на заливку цветом поверхности и добавил отступ `6.0` под сообщениями.\n\n```rust\nui.add(Frame::none().fill(theme.surface));\nui.add_space(6.0);\n```' },
    ];
    case 'ask': return [
      { t: 'think', text: 'Есть два разумных подхода к кэшу, выбор зависит от того, что важнее — простота или скорость.' },
      { t: 'ask', q: 'Где хранить кэш адресов туннеля?', opts: [{ t: 'В памяти', d: 'Проще, сбрасывается при перезапуске' }, { t: 'В файле на диске', d: 'Переживает перезапуск приложения' }, { t: 'В Keychain на iPhone', d: 'Безопаснее, но только на стороне телефона' }] },
      { t: 'text', fn: c => `Принял: **${c.answer}**. Делаю так — кэш обновляется при каждом новом адресе туннеля, а старый значение остаётся запасным, пока новый не проверен.` },
    ];
    case 'plan': return [
      { t: 'think', text: 'Разобью перенос на независимые шаги, чтобы каждый можно было проверить отдельно на симуляторе.' },
      { t: 'plan', title: 'План переноса в SwiftUI', items: ['Тема и цвета', 'Сайдбар и поиск', 'Лента сообщений и карточки', 'Композер и шит модели', 'Лимиты и настройки'] },
      { t: 'text', text: 'План готов, **изменений в файлах не вносил**. Если порядок подходит, переключи режим на «Авто» — и я начну с темы.' },
    ];
    case 'build': return [
      { t: 'think', text: 'Запущу сборку, посмотрю ошибки, поправлю и прогоню тесты.' },
      { t: 'tool', name: 'Bash', arg: 'cargo build --release', kind: 'cmd', fail: true, out: 'error[E0382]: borrow of moved value: `url`\n  --> src/remote/tunnel.rs:57:24\n   |\n55 |     let url = parse(line);\n56 |     self.set(url);\n57 |     log::info!("{}", url);\n   |                      ^^^ value borrowed after move' },
      { t: 'tool', name: 'Edit', arg: 'src/remote/tunnel.rs', kind: 'edit', body: '@@ -56,1 +56,1 @@\n-    self.set(url);\n+    self.set(url.clone());', diff: true, out: '@@ -56,1 +56,1 @@\n-    self.set(url);\n+    self.set(url.clone());', desc: 'Агент хочет исправить ошибку сборки' },
      { t: 'tool', name: 'Bash', arg: 'cargo build --release', kind: 'cmd', out: '   Compiling my-agents v0.2.0\n    Finished release [optimized] target(s) in 41.3s' },
      { t: 'tool', name: 'Bash', arg: 'cargo test', kind: 'cmd', out: 'running 18 tests\n......................\ntest result: ok. 18 passed; 0 failed' },
      { t: 'text', text: 'Сборка заработала после правки в `tunnel.rs` (значение использовалось после перемещения — добавил `.clone()`). Все **18 тестов** проходят.' },
    ];
    case 'limit': return [
      { t: 'think', text: 'Проверяю доступный лимит на аккаунте.' },
      { t: 'notice', text: 'Достигнут лимит аккаунта claude-1 — 5-часовое окно исчерпано. Сброс через 1 ч 05 мин.', action: { a: 'switchgpt', t: 'Переключить на GPT' } },
    ];
    default: return [
      { t: 'think', text: `Задача: «${q}». Сначала посмотрю структуру проекта и найду нужные места.` },
      { t: 'tool', name: 'Glob', arg: 'src/**/*.rs', kind: 'read', out: '41 файл' },
      { t: 'tool', name: 'Read', arg: 'PLAN.md', kind: 'read', out: '214 строк' },
      { t: 'text', text: `Посмотрел проект по запросу «${q}».\n\nМогу сделать это несколькими способами. Подскажи, что приоритетнее:\n\n1. **Быстро** — минимальная правка в одном файле\n2. **Аккуратно** — с тестами и обновлением документации\n\nПопробуй также подсказки на пустом экране: *статус репозитория*, *правка файла*, *вопрос*, *план*, *сборка*.` },
    ];
  }
}

function getRun(c) { return T.runs[c.id]; }
async function startRun(c, text) {
  const run = { abort: false, always: false, waiters: {}, abortP: null };
  run.abortP = new Promise(r => { run.abortFn = r; });
  T.runs[c.id] = run;
  c.running = true; c.updated = Date.now();
  if (c.id === S.cur) { renderSend(); }
  refreshSidebarIfOpen();
  const sc = pickScenario(text, c.pick.mode);
  const steps = scenarioSteps(sc, text);
  const ctx = {};
  const w = ms => Promise.race([sleep(ms), run.abortP]);
  const push = it => { it.id = uid(); c.items.push(it); appendItem(c, it); return it; };
  const upd = it => updItem(c, it);
  let denied = false;
  try {
    for (const st of steps) {
      if (run.abort) break;
      if (st.t === 'think') {
        const it = push({ type: 'think', text: '', live: true, open: true, secs: 0 });
        const t0 = Date.now();
        const words = st.text.split(' ');
        for (let i = 0; i < words.length && !run.abort; i++) { it.text += (i ? ' ' : '') + words[i]; const el = $(`#feed [data-id="${it.id}"] .think-text`); if (el && c.id === S.cur) { el.textContent = it.text; if (T.stick) scrollEnd(); } await w(38); }
        it.live = false; it.open = false; it.secs = Math.max(2, Math.round((Date.now() - t0) / 1000) + 4);
        upd(it);
      } else if (st.t === 'tool') {
        if (needsApproval(st.kind, c.pick.mode) && !run.always) {
          const ap = push({ type: 'approval', state: 'pending', tool: st.name, arg: st.arg, desc: st.desc || 'Агент хочет выполнить команду', body: st.body || st.arg, diff: !!st.diff });
          refreshSidebarIfOpen(); renderTop(); notifyPending(c);
          const dec = await new Promise(r => { run.waiters[ap.id] = r; run.abortP.then(() => r('deny')); });
          delete run.waiters[ap.id];
          ap.state = dec === 'deny' ? 'denied' : 'allowed';
          if (dec === 'always') { run.always = true; ap.state = 'allowed'; }
          upd(ap); refreshSidebarIfOpen(); renderTop();
          if (ap.state === 'denied') { denied = true; break; }
        }
        let grp = c.items[c.items.length - 1];
        if (!grp || grp.type !== 'tools') grp = push({ type: 'tools', tools: [], open: true });
        grp.live = true;
        const tool = { name: st.name, arg: st.arg, status: 'running', out: '', diff: !!st.diff };
        grp.tools.push(tool); grp.open = true; upd(grp);
        await w(st.kind === 'cmd' ? 1300 : 750);
        if (run.abort) { tool.status = 'failed'; tool.out = 'Прервано'; grp.live = false; upd(grp); break; }
        tool.status = st.fail ? 'failed' : 'ok'; tool.out = st.out || '';
        const next = steps[steps.indexOf(st) + 1];
        if (!next || next.t !== 'tool') { grp.open = false; }
        upd(grp);
      } else if (st.t === 'text') {
        const full = typeof st.fn === 'function' ? st.fn(ctx) : st.text;
        const it = push({ type: 'text', text: '', live: true });
        const toks = full.match(/\S+\s*|\s+/g) || [];
        for (let i = 0; i < toks.length && !run.abort; i++) {
          it.text += toks[i];
          if (i % 2 === 0 || i === toks.length - 1) { const el = $(`#feed [data-id="${it.id}"]`); if (el && c.id === S.cur) { el.innerHTML = md(it.text) + '<span class="caret"></span>'; if (T.stick) scrollEnd(); } }
          await w(24);
        }
        it.live = false; it.text = run.abort ? it.text : full; upd(it);
      } else if (st.t === 'plan') {
        const it = push({ type: 'plan', title: st.title, items: st.items.map(t => ({ t, s: 'pending' })) });
        for (let i = 0; i < it.items.length && !run.abort; i++) { it.items[i].s = 'doing'; upd(it); await w(900); if (run.abort) break; it.items[i].s = 'done'; upd(it); }
      } else if (st.t === 'ask') {
        const it = push({ type: 'ask', state: 'pending', q: st.q, opts: st.opts, answer: null });
        refreshSidebarIfOpen(); renderTop(); notifyPending(c);
        const ans = await new Promise(r => { run.waiters[it.id] = r; run.abortP.then(() => r(null)); });
        delete run.waiters[it.id];
        if (ans == null) { it.state = 'answered'; it.answer = 'пропущено'; upd(it); break; }
        it.state = 'answered'; it.answer = ans; ctx.answer = ans; upd(it); refreshSidebarIfOpen(); renderTop();
      } else if (st.t === 'notice') {
        await w(500); push({ type: 'notice', text: st.text, action: st.action });
      }
    }
    if (denied && !run.abort) {
      const it = push({ type: 'text', text: '' });
      it.text = 'Понял, правку не вношу. Скажи, если нужно сделать иначе.'; upd(it);
    }
  } finally {
    if (run.abort) push({ type: 'stopped' });
    c.items.forEach(i => { if (i.type === 'tools') { i.live = false; i.tools.forEach(t => { if (t.status === 'running') t.status = 'failed'; }); } });
    c.running = false; c.ctx = Math.min(98, c.ctx + 3 + Math.floor(Math.random() * 4)); c.updated = Date.now();
    delete T.runs[c.id];
    if (c.id === S.cur) { renderTop(); renderSend(); updItemsDone(c); }
    refreshSidebarIfOpen(); save();
    if (!run.abort && S.notif.done && c.id !== S.cur) toast(`Готово: ${c.title}`);
    // очередь
    if (!run.abort && c.queue.length) { const m = c.queue.shift(); renderQueue(); submitUser(c, m); }
  }
}
function updItemsDone(c) { c.items.filter(i => i.type === 'tools').forEach(i => { const el = $(`#feed [data-id="${i.id}"] .fold-h .shimmer`); if (el) updItem(c, i); }); }
function notifyPending(c) { if (c.id !== S.cur) toast(`${c.title}: нужно подтверждение`, 'bell'); else vib(20); }
function refreshSidebarIfOpen() { if ($('#sidebar').classList.contains('open')) renderSidebar(); }
function stopRun(c) {
  const run = getRun(c); if (!run) return;
  run.abort = true; run.abortFn();
  Object.values(run.waiters).forEach(r => r('deny'));
}

function submitUser(c, m) {
  const it = { id: uid(), type: 'user', text: m.text, images: m.images || [] };
  c.items.push(it); appendItem(c, it); T.stick = true; scrollEnd();
  save(); startRun(c, m.text || 'вложение');
}
function sendMessage() {
  const inp = $('#inp'); const text = inp.value.trim();
  let c = chat();
  const running = c && c.running;
  if (!text && !T.atts.length) { if (running) { stopRun(c); vib(10); } return; }
  const m = { id: uid(), text, images: T.atts.map(a => a.src ? { src: a.src, name: a.name } : { file: true, name: a.name }) };
  inp.value = ''; T.atts = []; autosize(); renderAtts();
  if (!c) {
    c = { id: 'c' + uid(), title: (text || 'Вложение').slice(0, 38), folder: S.draftFolder || '', updated: Date.now(), pin: false, ctx: 2, pick: { ...S.pick }, queue: [], items: [], running: false };
    S.chats.push(c); S.cur = c.id; renderAll();
  }
  if (c.running) { c.queue.push(m); renderQueue(); renderSend(); toast('Добавлено в очередь', 'refresh'); save(); return; }
  vib(8); submitUser(c, m); renderTop(); renderSend();
}

/* ============================== обработка кликов ============================== */
const A = {
  menu: () => openSidebar(),
  newchat: () => newChat(),
  chatmenu: () => { const c = chat(); if (c) openSheet(() => chatSheet(c.id)); else toast('Новый чат — ещё не сохранён', 'info'); },
  openchat: el => { if (T.longFired) return; openChat(el.dataset.id); },
  sec: el => { const p = el.dataset.v; S.col[p] = !S.col[p]; renderSidebar(); save(); },
  down: () => { T.stick = true; scrollEnd(true); },
  send: () => sendMessage(),
  model: () => openSheet(modelSheet),
  attach: () => openSheet(attachSheet),
  closesheet: () => closeSheet(),
  closepage: () => closePage(),
  limits: () => openSheet(limitsSheet),
  limits2: () => openSheet(limitsSheet),
  settings: () => openSettings(),
  prov: el => { const p = el.dataset.v, m = CATALOG[p][0]; setPick({ provider: p, model: m.id, effort: m.def, fast: false, ultra: false }); refreshSheet(); toast('Агент: ' + PROVIDERS[p].name, 'check'); },
  mdl: el => { const m = CATALOG[S.pick.provider].find(x => x.id === el.dataset.v); setPick({ model: m.id, effort: m.efforts.includes(S.pick.effort) ? S.pick.effort : m.def, fast: m.fast ? S.pick.fast : false }); refreshSheet(); },
  eff: el => { setPick({ effort: el.dataset.v }); refreshSheet(); },
  mode: el => { setPick({ mode: el.dataset.v }); refreshSheet(); },
  togopt: el => { const k = el.dataset.v; setPick({ [k]: !S.pick[k] }); $('.tog', el).classList.toggle('on', S.pick[k]); },
  pickimg: () => { closeSheet(); setTimeout(() => $('#f-img').click(), 250); },
  pickcam: () => { closeSheet(); setTimeout(() => $('#f-cam').click(), 250); },
  pickfile: () => { closeSheet(); setTimeout(() => $('#f-any').click(), 250); },
  rmatt: el => { T.atts.splice(+el.dataset.i, 1); renderAtts(); },
  folderpick: () => openSheet(folderSheet),
  setfolder: el => { S.draftFolder = el.dataset.v; closeSheet(); renderTop(); renderFeed(); save(); },
  addfolder: async () => { closeSheet(); const v = await dialog({ title: 'Новая папка', msg: 'Путь на ПК, например projects/site', input: '', ok: 'Добавить' }); if (v) { if (!S.folders.includes(v)) S.folders.push(v); S.draftFolder = v; renderTop(); renderFeed(); save(); toast('Папка добавлена'); } },
  sugg: el => { const s = SUGGEST[+el.dataset.i]; $('#inp').value = s.p; sendMessage(); },
  fold: el => { const c = chat(), it = c.items.find(i => i.id === el.dataset.id); it.open = !it.open; $(`#feed [data-id="${it.id}"]`).classList.toggle('open', it.open); save(); },
  tool: el => { const c = chat(), it = c.items.find(i => i.id === el.dataset.id), t = it.tools[+el.dataset.i]; t.open = !t.open; el.parentElement.classList.toggle('open', t.open); },
  copycode: el => { copyText($('pre', el.closest('.codeblock')).textContent); },
  approve: el => {
    const c = chat(), it = c.items.find(i => i.id === el.dataset.id), v = el.dataset.v, run = getRun(c);
    vib(12);
    if (run && run.waiters[it.id]) { run.waiters[it.id](v === 'deny' ? 'deny' : v === 'always' ? 'always' : 'allow'); return; }
    it.state = v === 'deny' ? 'denied' : 'allowed'; updItem(c, it); resumeStatic(c, v === 'deny' ? 'Хорошо, правку не вношу.' : 'Принял, продолжаю: вношу правку и проверяю сборку. Готово — изменения применены.');
    refreshSidebarIfOpen(); renderTop(); save();
  },
  askopt: el => { answerAsk(el.dataset.id, chat().items.find(i => i.id === el.dataset.id).opts[+el.dataset.i].t); },
  asksend: el => { const inp = $(`[data-askin="${el.dataset.id}"]`); if (inp.value.trim()) answerAsk(el.dataset.id, inp.value.trim()); },
  qsteer: el => { const c = chat(), i = c.queue.findIndex(m => m.id === el.dataset.id); if (i < 0) return; const [m] = c.queue.splice(i, 1); c.queue.unshift(m); renderQueue(); if (c.running) { const run = getRun(c); run.abort = true; run.abortFn(); Object.values(run.waiters).forEach(r => r('deny')); } else { c.queue.shift(); submitUser(c, m); } },
  qdel: el => { const c = chat(); c.queue = c.queue.filter(m => m.id !== el.dataset.id); renderQueue(); save(); },
  switchgpt: () => { setPick({ provider: 'codex', model: 'gpt-5-5', effort: 'medium' }); toast('Переключено на GPT-5.5'); },
  scan: () => doPair('scan'),
  pincode: () => { const v = $('#pin').value.trim(); if (v.length < 4) { toast('Введи код с ПК', 'alert'); return; } doPair('code'); },
  unlock: () => doUnlock(),
  lockNow: () => { closePage(); setTimeout(showLock, 350); },
  tog: el => { const k = el.dataset.v; if (k.includes('.')) { const [a, b] = k.split('.'); S[a][b] = !S[a][b]; $('.tog', el).classList.toggle('on', S[a][b]); } else { S[k] = !S[k]; $('.tog', el).classList.toggle('on', S[k]); if (k === 'faceId') { toast(S.faceId ? 'Face ID включён' : 'Face ID выключен', 'faceid'); setTimeout(refreshSettings, 250); } } save(); },
  theme: el => { S.theme = el.dataset.v; applyTheme(); refreshSettings(); save(); },
  size: el => { S.size = el.dataset.v; applyTheme(); refreshSettings(); save(); },
  ping: async () => { toast('Проверяю…', 'refresh'); await sleep(700); toast(`Соединение в порядке · ${60 + Math.floor(Math.random() * 60)} мс`); },
  reset: async () => { const ok = await dialog({ title: 'Сбросить демо-данные?', msg: 'Чаты и настройки вернутся к исходным.', ok: 'Сбросить', danger: true }); if (ok) { localStorage.removeItem(KEY); location.hash = ''; location.reload(); } },
  unpair: async () => { const ok = await dialog({ title: 'Отвязать устройство?', msg: 'Чтобы снова подключиться, придётся отсканировать QR с ПК.', ok: 'Отвязать', danger: true }); if (ok) { S.paired = false; save(); closePage(); setTimeout(renderPair, 300); } },
  'c-pin': el => { const c = S.chats.find(x => x.id === el.dataset.id); c.pin = !c.pin; closeSheet(); renderSidebar(); save(); toast(c.pin ? 'Закреплено' : 'Откреплено', 'pin'); },
  'c-ren': async el => { const c = S.chats.find(x => x.id === el.dataset.id); closeSheet(); const v = await dialog({ title: 'Переименовать', input: c.title, ok: 'Готово' }); if (v) { c.title = v; renderTop(); refreshSidebarIfOpen(); save(); } },
  'c-copy': el => { const c = S.chats.find(x => x.id === el.dataset.id); closeSheet(); copyText(c.items.filter(i => i.type === 'user' || i.type === 'text').map(i => (i.type === 'user' ? '> ' : '') + i.text).join('\n\n')); },
  'c-del': async el => { const c = S.chats.find(x => x.id === el.dataset.id); closeSheet(); const ok = await dialog({ title: 'Удалить чат?', msg: `«${c.title}» будет удалён без возможности восстановления.`, ok: 'Удалить', danger: true }); if (ok) { if (c.running) stopRun(c); S.chats = S.chats.filter(x => x.id !== c.id); if (S.cur === c.id) S.cur = null; renderAll(); refreshSidebarIfOpen(); save(); toast('Чат удалён', 'trash'); } },
};
function answerAsk(id, ans) {
  const c = chat(), it = c.items.find(i => i.id === id), run = getRun(c);
  vib(10);
  if (run && run.waiters[id]) { run.waiters[id](ans); return; }
  it.state = 'answered'; it.answer = ans; updItem(c, it);
  resumeStatic(c, `Принял: **${ans}**. Учту это в реализации.`);
  refreshSidebarIfOpen(); renderTop(); save();
}
async function resumeStatic(c, text) {
  const it = { id: uid(), type: 'text', text: '', live: true }; c.items.push(it); appendItem(c, it);
  const toks = text.match(/\S+\s*/g) || [];
  for (const t of toks) { it.text += t; const el = $(`#feed [data-id="${it.id}"]`); if (el && c.id === S.cur) { el.innerHTML = md(it.text) + '<span class="caret"></span>'; if (T.stick) scrollEnd(); } await sleep(30); }
  it.live = false; updItem(c, it); save();
}

document.addEventListener('click', e => {
  const el = e.target.closest('[data-a]');
  if (!el) return;
  if (el.dataset.a === 'openchat' && T.longFired) { T.longFired = false; return; }
  const fn = A[el.dataset.a]; if (fn) fn(el, e);
});
document.addEventListener('keydown', e => {
  if (e.key === 'Enter' && e.target.matches('[data-askin]')) { const id = e.target.dataset.askin; if (e.target.value.trim()) answerAsk(id, e.target.value.trim()); }
  if (e.key === 'Escape') { if (sheetEl) closeSheet(); else if ($('#sidebar').classList.contains('open')) closeSidebar(); else closePage(); }
});
$('#scrim').addEventListener('click', closeSidebar);
$('#sheet-bg').addEventListener('click', closeSheet);
$('#f-img').addEventListener('change', e => { addFiles([...e.target.files]); e.target.value = ''; });
$('#f-cam').addEventListener('change', e => { addFiles([...e.target.files]); e.target.value = ''; });
$('#f-any').addEventListener('change', e => { addFiles([...e.target.files]); e.target.value = ''; });

/* — долгое нажатие / правый клик по чату — */
(function () {
  let t, sx, sy;
  const dev = $('#device');
  dev.addEventListener('pointerdown', e => {
    const row = e.target.closest('.row[data-id]'); if (!row) return;
    sx = e.clientX; sy = e.clientY; T.longFired = false;
    t = setTimeout(() => { T.longFired = true; vib(15); openSheet(() => chatSheet(row.dataset.id)); }, 480);
  });
  dev.addEventListener('pointermove', e => { if (t && Math.hypot(e.clientX - sx, e.clientY - sy) > 8) { clearTimeout(t); t = null; } });
  ['pointerup', 'pointercancel', 'pointerleave'].forEach(ev => dev.addEventListener(ev, () => { clearTimeout(t); t = null; setTimeout(() => { T.longFired = false; }, 50); }));
  dev.addEventListener('contextmenu', e => { const row = e.target.closest('.row[data-id]'); if (row) { e.preventDefault(); T.longFired = true; openSheet(() => chatSheet(row.dataset.id)); } });
})();

/* — жесты: свайп сайдбара и закрытие шитов — */
(function () {
  const dev = $('#device'), sb = $('#sidebar'), scrim = $('#scrim');
  const scale = () => dev.getBoundingClientRect().width / dev.offsetWidth || 1;
  let g = null;
  dev.addEventListener('pointerdown', e => {
    if (e.target.closest('input,textarea')) return;
    const r = dev.getBoundingClientRect(), x = (e.clientX - r.left) / scale();
    const open = sb.classList.contains('open');
    if (sheetEl) { if (e.target.closest('.grab,.sheet-h')) g = { k: 'sheet', x0: e.clientY, y: 0, t0: Date.now(), id: e.pointerId }; return; }
    if (!open && x < 22 && !$('#pg-settings.show')) g = { k: 'open', x0: e.clientX, y0: e.clientY, d: 0, id: e.pointerId, on: false };
    else if (open && !e.target.closest('.sb-list') || (open && e.target === scrim)) g = { k: 'close', x0: e.clientX, y0: e.clientY, d: 0, id: e.pointerId, on: false };
  });
  dev.addEventListener('pointermove', e => {
    if (!g || e.pointerId !== g.id) return;
    if (g.k === 'sheet') { g.y = Math.max(0, (e.clientY - g.x0) / scale()); sheetEl.classList.add('drag'); sheetEl.style.transform = `translateY(${g.y}px)`; return; }
    const dx = (e.clientX - g.x0) / scale(), dy = (e.clientY - g.y0) / scale();
    if (!g.on) { if (Math.abs(dx) > 10 && Math.abs(dx) > Math.abs(dy) * 1.4) { g.on = true; sb.style.transition = 'none'; if (g.k === 'open') { renderSidebar(); scrim.classList.add('show'); } } else return; }
    const w = sb.offsetWidth;
    g.d = g.k === 'open' ? Math.min(w, Math.max(0, dx)) : Math.max(-w, Math.min(0, dx));
    const prog = g.k === 'open' ? g.d / w : 1 + g.d / w;
    sb.style.transform = `translateX(${(prog - 1) * 100}%)`; scrim.style.opacity = prog;
  });
  const end = e => {
    if (!g || e.pointerId !== g.id) return;
    if (g.k === 'sheet') { const y = g.y; sheetEl && sheetEl.classList.remove('drag'); if (y > 90 || (y > 30 && Date.now() - g.t0 < 220)) closeSheet(); else if (sheetEl) sheetEl.style.transform = ''; g = null; return; }
    if (g.on) { const w = sb.offsetWidth; const open = g.k === 'open' ? g.d > w * .35 : g.d > -w * .35; sb.style.transition = ''; if (open) { sb.style.transform = ''; sb.classList.add('open'); scrim.classList.add('show'); scrim.style.opacity = ''; } else closeSidebar(); T.longFired = true; setTimeout(() => { T.longFired = false; }, 80); }
    g = null;
  };
  dev.addEventListener('pointerup', end); dev.addEventListener('pointercancel', end);
})();

/* ============================== размеры и запуск ============================== */
function fit() {
  T.narrow = innerWidth <= 520 || (matchMedia('(pointer:coarse)').matches && innerWidth <= 900);
  document.body.classList.toggle('frame', !T.narrow);
  const dev = $('#device');
  if (T.narrow) { dev.style.transform = ''; const vv = window.visualViewport; dev.style.height = vv ? vv.height + 'px' : ''; dev.style.alignSelf = 'flex-start'; window.scrollTo(0, 0); }
  else { dev.style.height = ''; dev.style.alignSelf = ''; dev.style.transform = `scale(${Math.min(1, (innerHeight - 40) / 852)})`; }
}
addEventListener('resize', fit);
if (window.visualViewport) { visualViewport.addEventListener('resize', fit); visualViewport.addEventListener('scroll', () => { if (T.narrow) window.scrollTo(0, 0); }); }
function clock() { const d = new Date(); $('#clock').textContent = d.getHours() + ':' + String(d.getMinutes()).padStart(2, '0'); }
setInterval(clock, 20000);
matchMedia('(prefers-color-scheme: light)').addEventListener('change', applyTheme);

function route() {
  const h = location.hash.replace('#', '');
  if (!h) return;
  if (h !== 'pair') S.paired = true;
  const go = { sidebar: openSidebar, model: () => openSheet(modelSheet), limits: () => openSheet(limitsSheet), settings: openSettings, attach: () => openSheet(attachSheet), folder: () => { newChat(); openSheet(folderSheet); }, new: newChat, pair: () => { S.paired = false; renderPair(); }, lock: showLock, chatmenu: () => openSheet(() => chatSheet(S.cur)), c2: () => openChat('c2') };
  if (go[h]) setTimeout(go[h], 80);
}

(function init() {
  applyTheme(); renderShell(); fit(); clock(); renderAll(); autosize();
  const fromHash = !!location.hash;
  route();
  if (!S.paired) renderPair();
  else if (S.faceId && !fromHash) showLock();
  setTimeout(() => { T.stick = true; scrollEnd(); }, 50);
})();
