'use strict';
/* RustBox 前端：原生 JS 单页应用（兼容电视遥控器方向键导航） */

/* ============================== 基础工具 ============================== */
const $ = (sel, root) => (root || document).querySelector(sel);
const $$ = (sel, root) => Array.from((root || document).querySelectorAll(sel));
const app = $('#app');

const esc = (s) => String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const enc = encodeURIComponent;

const LS = {
  get(k, d) {
    try { const v = localStorage.getItem('tvbox:' + k); return v == null ? d : JSON.parse(v); } catch (e) { return d; }
  },
  set(k, v) {
    try { localStorage.setItem('tvbox:' + k, JSON.stringify(v)); } catch (e) {}
  },
};

async function api(path, allowNotOk) {
  const r = await fetch(path);
  let j = null;
  try { j = await r.json(); } catch (e) { throw new Error('服务返回异常 (HTTP ' + r.status + ')'); }
  if (!r.ok) throw new Error(j.error || ('HTTP ' + r.status));
  if (j.ok === false && !allowNotOk) throw new Error(j.error || '请求失败');
  return j;
}

async function post(path, body) {
  const r = await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  let j = null;
  try { j = await r.json(); } catch (e) { throw new Error('服务返回异常 (HTTP ' + r.status + ')'); }
  if (!r.ok || j.ok === false) throw new Error(j.error || ('HTTP ' + r.status));
  return j;
}

let toastTimer = null;
function toast(msg, ms) {
  const t = $('#toast');
  t.textContent = msg;
  t.classList.remove('hidden');
  if (toastTimer) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.add('hidden'), ms || 2600);
}

/* ============================== 全局状态 ============================== */
const S = {
  status: null,
  config: null,
  site: LS.get('site', '') || '',
  view: null,          // 首页当前站点视图
  detail: null,        // 当前详情（带前端缓存 _key）
  detailSrc: 0,        // 详情页选中的线路
  detailCache: null,   // { key, data }
  search: null,
  live: null,          // { sources: [...] }
  liveCh: null,        // { id, name, groups, gi }
  liveSource: '',
  player: null,        // 当前播放会话
  seq: 0,
};

/* ============================== 路由 ============================== */
function parseHash() {
  const h = location.hash.replace(/^#\/?/, '');
  const parts = h.split('?');
  const name = parts[0] || 'home';
  const params = {};
  new URLSearchParams(parts[1] || '').forEach((v, k) => { params[k] = v; });
  return { name: name, params: params };
}

function hashFor(route, params) {
  const qs = new URLSearchParams();
  const p = params || {};
  Object.keys(p).forEach((k) => { if (p[k] !== undefined && p[k] !== null && p[k] !== '') qs.set(k, p[k]); });
  const s = qs.toString();
  return '#/' + route + (s ? '?' + s : '');
}

function go(route, params) { location.hash = hashFor(route, params); }

function setNav(name) {
  const m = { home: 'home', detail: 'home', play: 'home', search: 'search', live: 'live', fav: 'fav', settings: 'settings' }[name] || '';
  $$('#nav .navbtn').forEach((b) => b.classList.toggle('active', b.dataset.nav === m));
}

async function renderRoute() {
  const r = parseHash();
  setNav(r.name);
  if (S.player) closePlayer(true);
  window.scrollTo(0, 0);
  try {
    if (r.name === 'home') await viewHome();
    else if (r.name === 'search') await viewSearch(r.params);
    else if (r.name === 'detail') await viewDetail(r.params);
    else if (r.name === 'play') await viewPlay(r.params);
    else if (r.name === 'live') await viewLive();
    else if (r.name === 'fav') viewFav();
    else if (r.name === 'settings') await viewSettings();
    else go('home');
  } catch (e) {
    app.innerHTML = '<div class="empty"><div class="big">出错了</div><p>' + esc(e.message) + '</p>' +
      '<button class="f btn" data-act="go" data-route="home">返回首页</button></div>';
    focusFirst();
  }
}

/* ============================== 数据缓存 ============================== */
async function ensureStatus(force) {
  if (S.status && !force) return S.status;
  S.status = await api('/api/status');
  return S.status;
}

async function ensureConfig(force) {
  if (S.config && !force) return S.config;
  S.config = await api('/api/config');
  return S.config;
}

async function loadDetail(site, id) {
  const key = site + '|' + id;
  if (S.detailCache && S.detailCache.key === key) return S.detailCache.data;
  const d = await api('/api/detail?site=' + enc(site) + '&id=' + enc(id));
  S.detailCache = { key: key, data: d };
  return d;
}

/* ============================== 卡片 ============================== */
function siteName(key) {
  const cfg = S.config || { sites: [] };
  const s = (cfg.sites || []).filter((x) => x.key === key)[0];
  return s ? s.name : key;
}

function picTag(pic) {
  if (!pic) return '';
  return '<img loading="lazy" src="/api/image?url=' + enc(pic) + '" data-raw="' + esc(pic) + '" onerror="if(this.dataset.raw){this.onerror=null;this.src=this.dataset.raw;}" alt="">';
}

function card(it, badge) {
  const site = it._site || (S.view ? S.view.site : S.site);
  const poster = it.pic
    ? picTag(it.pic)
    : '<div class="noimg">' + esc((it.name || '?').slice(0, 1)) + '</div>';
  const remarks = it.remarks ? '<span class="badge">' + esc(it.remarks) + '</span>' : '';
  const meta = [it.year, it.type_name].filter(Boolean).join(' · ');
  return '<div class="f card" tabindex="0" data-act="detail" data-site="' + esc(site) + '" data-id="' + esc(it.id) + '">' +
    '<div class="poster">' + poster + remarks + (badge || '') + '</div>' +
    '<div class="cname">' + esc(it.name) + '</div>' +
    '<div class="cmeta">' + esc(meta) + '</div></div>';
}

/* ============================== 首页 ============================== */
function renderOnboarding() {
  app.innerHTML = '<div class="onboard"><h1>欢迎使用 RustBox</h1>' +
    '<p>还没有加载配置。TVBox 配置是一个 JSON 订阅地址（包含站点、直播源和解析器）；也可以直接填写一个苹果 CMS 接口地址。</p>' +
    '<div class="row"><input id="cfg-url" class="f" placeholder="粘贴 TVBox 配置地址 或 苹果 CMS 接口地址" autocomplete="off">' +
    '<button class="f btn" data-act="load-url">加载配置</button></div>' +
    '<p class="muted">加载成功后即可在「首页 / 搜索 / 直播」使用。配置会保存在本机，下次启动自动沿用。</p></div>';
  focusFirst();
}

async function viewHome() {
  app.innerHTML = '<div class="loading">加载中…</div>';
  await ensureStatus();
  const cfg = await ensureConfig();
  if (!cfg.sites.length && !cfg.lives.length) { renderOnboarding(); return; }

  const sites = cfg.sites.filter((s) => s.supported && !s.hide);
  if (!sites.length) {
    app.innerHTML = '<div class="empty"><div class="big">没有可用的 CMS 站点</div>' +
      '<p>当前配置有 ' + cfg.sites.length + ' 个站点，但都不是 HTTP CMS 类型（csp / JAR 爬虫 v0.1 暂不支持）。<br>可以到「设置」查看详情，或换一个包含 HTTP CMS 站点 / 直播源的配置。</p>' +
      '<button class="f btn" data-act="go" data-route="settings">去设置</button>' +
      '<button class="f btn ghost" data-act="go" data-route="live">看直播</button></div>';
    focusFirst();
    return;
  }
  if (!sites.some((s) => s.key === S.site)) S.site = sites[0].key;

  app.innerHTML = '<div class="home"><aside id="sites" class="sites"></aside><section id="main" class="main"></section></div>';
  $('#sites').innerHTML = sites.map((s) =>
    '<button class="f sitebtn ' + (s.key === S.site ? 'on' : '') + '" data-act="site" data-site="' + esc(s.key) + '">' + esc(s.name) + '</button>'
  ).join('');
  await loadSiteHome(S.site);
}

async function loadSiteHome(key) {
  const main = $('#main');
  if (!main) return;
  main.innerHTML = '<div class="loading">加载中…</div>';
  try {
    const d = await api('/api/home?site=' + enc(key));
    if (parseHash().name !== 'home') return;
    S.view = { site: key, categories: d.categories || [], items: d.items || [], page: d.page || 1, pagecount: d.pagecount || 1, tid: '', catName: '' };
    renderMain({ focus: true });
  } catch (e) {
    main.innerHTML = '<div class="empty"><div class="big">' + esc(siteName(key)) + ' 加载失败</div><p>' + esc(e.message) + '</p>' +
      '<div class="row"><button class="f btn" data-act="reload-home">重试</button>' +
      '<button class="f btn ghost" data-act="go" data-route="settings">设置</button></div></div>';
    focusFirst();
  }
}

function renderMain(opts) {
  opts = opts || {};
  const v = S.view;
  const main = $('#main');
  if (!main || !v) return;

  const cats = (v.categories || []).map((c) =>
    '<button class="f chip ' + (v.tid === c.id ? 'on' : '') + '" data-act="cat" data-tid="' + esc(c.id) + '">' + esc(c.name) + '</button>'
  ).join('');

  let histHtml = '';
  if (!v.tid) {
    const history = LS.get('history', []);
    const hist = history.filter((h) => h.site === v.site).slice(0, 14);
    if (hist.length) {
      histHtml = '<div class="sec-title">继续观看</div><div class="rowscroll">' + hist.map((h) => {
        const idx = history.findIndex((x) => x.ts === h.ts && x.id === h.id && x.site === h.site);
        const pic = h.pic ? '<img loading="lazy" src="/api/image?url=' + enc(h.pic) + '" onerror="this.style.display=\'none\'" alt="">' : '';
        return '<button class="f hcard" data-act="hist" data-i="' + idx + '">' + pic +
          '<div><b>' + esc(h.name) + '</b><span>' + esc((h.srcName || '') + ' · ' + (h.epName || '')) + '</span></div></button>';
      }).join('') + '</div>';
    }
  }

  const grid = v.items.length
    ? '<div class="grid">' + v.items.map((it) => card(it)).join('') + '</div>'
    : '<div class="empty"><p>这里暂时没有内容</p></div>';

  const pager = (v.page > 1 || v.pagecount > v.page)
    ? '<div class="pager"><button class="f btn ghost" ' + (v.page <= 1 ? 'disabled' : '') + ' data-act="page" data-pg="' + (v.page - 1) + '">上一页</button>' +
      '<span>第 ' + v.page + ' / ' + Math.max(v.pagecount, v.page) + ' 页</span>' +
      '<button class="f btn ghost" ' + (v.pagecount <= v.page ? 'disabled' : '') + ' data-act="page" data-pg="' + (v.page + 1) + '">下一页</button></div>'
    : '';

  main.innerHTML = histHtml +
    '<div class="sec-title">' + esc(v.tid ? (v.catName || '分类') : '最新推荐') + '</div>' +
    '<div class="chips"><button class="f chip ' + (v.tid === '' ? 'on' : '') + '" data-act="cat" data-tid="">最新</button>' + cats + '</div>' +
    grid + pager;

  if (opts.focus) {
    if (!focusFirst('.grid .card')) { if (!focusFirst('.hcard')) focusFirst('.chip'); }
  }
}

async function loadCategory(tid, pg) {
  const v = S.view;
  const main = $('#main');
  if (!v || !main) return;
  const prev = { tid: v.tid, catName: v.catName, items: v.items, page: v.page, pagecount: v.pagecount };
  main.style.opacity = '0.45';
  try {
    const d = await api('/api/category?site=' + enc(v.site) + '&tid=' + enc(tid) + '&pg=' + pg);
    main.style.opacity = '';
    if (S.view !== v) return;
    const cat = (v.categories || []).filter((c) => c.id === tid)[0];
    S.view = { site: v.site, categories: v.categories, items: d.items || [], page: d.page || 1, pagecount: d.pagecount || 1, tid: tid, catName: cat ? cat.name : '' };
    renderMain({ focus: true });
  } catch (e) {
    main.style.opacity = '';
    if (S.view === v) {
      Object.keys(prev).forEach((k) => { v[k] = prev[k]; });
      renderMain();
    }
    toast('加载失败：' + e.message, 4000);
  }
}

/* ============================== 搜索 ============================== */
async function viewSearch(params) {
  const wd = params.wd || '';
  app.innerHTML = '<div class="searchbar"><input id="q" class="f" placeholder="输入片名，多个站点同时搜索…" value="' + esc(wd) + '" autocomplete="off">' +
    '<button class="f btn" data-act="search">搜索</button></div><div id="sres"></div>';
  $('#q').focus();
  if (wd) await runSearch(wd);
}

function doSearchInput() {
  const q = $('#q');
  if (!q) return;
  const wd = q.value.trim();
  if (!wd) { toast('请输入关键词'); return; }
  const cur = parseHash();
  if (cur.name === 'search' && cur.params.wd === wd) runSearch(wd);
  else go('search', { wd: wd });
}

async function runSearch(wd) {
  wd = String(wd || '').trim();
  if (!wd) return;
  const box = $('#sres');
  if (!box) return;
  box.innerHTML = '<div class="loading">正在搜索多个站点…</div>';
  try {
    const r = await api('/api/search?wd=' + enc(wd));
    S.search = r;
    renderSearch(r);
  } catch (e) {
    box.innerHTML = '<div class="empty"><div class="big">搜索失败</div><p>' + esc(e.message) + '</p></div>';
  }
}

function renderSearch(r) {
  const box = $('#sres');
  if (!box) return;
  const groups = (r.results || []).filter((x) => x.items && x.items.length);
  const failed = (r.results || []).filter((x) => x.error);
  let html = '<div class="smeta">共 ' + (r.total || 0) + ' 条结果' +
    (groups.length ? '，来自 ' + groups.length + ' 个站点' : '') +
    (failed.length ? '，' + failed.length + ' 个站点失败' : '') +
    (r.note ? ' · ' + esc(r.note) : '') + '</div>';
  if (!r.total) {
    html += '<div class="empty"><div class="big">没有找到「' + esc(r.wd) + '」</div><p>换个关键词试试，或到「设置」检查站点是否可用。</p></div>';
  }
  groups.forEach((g) => {
    const badge = '<span class="sitebadge">' + esc(g.site_name) + '</span>';
    html += '<div class="sec-title">' + esc(g.site_name) + ' <span class="count">' + g.items.length + '</span></div>' +
      '<div class="grid">' + g.items.map((it) => { it._site = g.site; return card(it, badge); }).join('') + '</div>';
  });
  if (failed.length) {
    html += '<details class="failed"><summary>' + failed.length + ' 个站点搜索失败（点击展开）</summary>' +
      failed.map((f) => '<div><b>' + esc(f.site_name) + '</b>：' + esc(f.error) + '</div>').join('') + '</details>';
  }
  box.innerHTML = html;
}

/* ============================== 详情 ============================== */
async function viewDetail(params) {
  const site = params.site || S.site;
  const id = params.id;
  if (!site || !id) throw new Error('缺少站点或影片 ID');
  app.innerHTML = '<div class="loading">加载详情…</div>';
  const d = await loadDetail(site, id);
  const key = site + '|' + id;
  if (!S.detail || S.detail._key !== key) S.detailSrc = 0;
  d._key = key;
  S.detail = d;
  if (S.detailSrc >= d.sources.length) S.detailSrc = 0;
  renderDetailView();
  if (!focusFirst('.epbtn')) { if (!focusFirst('.srcbtn')) focusFirst(); }
}

function renderDetailView() {
  const d = S.detail;
  if (!d) return;
  const srcIdx = S.detailSrc || 0;
  const src = d.sources[srcIdx];
  const fav = isFav(d.site, d.id);
  const srcTabs = d.sources.map((s, i) =>
    '<button class="f chip srcbtn ' + (i === srcIdx ? 'on' : '') + '" data-act="d-src" data-i="' + i + '">' + esc(s.name) + '</button>'
  ).join('');
  const eps = src ? src.episodes.map((e, i) =>
    '<button class="f epbtn" data-act="d-ep" data-i="' + i + '">' + esc(e.name) + '</button>'
  ).join('') : '';
  const meta = [
    (d.score && d.score !== '0.0' && d.score !== '0') ? '★ ' + d.score : '',
    d.year, d.area, d.type_name, d.lang, d.remarks
  ].filter(Boolean).map((x) => '<span class="tag">' + esc(x) + '</span>').join('');

  app.innerHTML = '<div class="detail">' +
    '<button class="f btn ghost back" data-act="back">← 返回</button>' +
    '<div class="dtop"><div class="dposter">' + (d.pic ? picTag(d.pic) : '') + '</div>' +
    '<div class="dinfo"><h1>' + esc(d.name) + '</h1>' +
    '<div class="tags">' + meta + '</div>' +
    (d.director ? '<p class="line"><i>导演：</i>' + esc(d.director) + '</p>' : '') +
    (d.actor ? '<p class="line"><i>主演：</i>' + esc(d.actor) + '</p>' : '') +
    (d.content ? '<p class="desc">' + esc(d.content) + '</p>' : '') +
    '<div class="dacts"><button class="f btn ' + (fav ? 'gold' : 'ghost') + '" data-act="fav">' + (fav ? '★ 已收藏' : '☆ 收藏') + '</button>' +
    '<span class="srcname">来源：' + esc(d.site_name || '') + (d.time ? ' · ' + esc(d.time) : '') + '</span></div>' +
    '</div></div>' +
    '<div class="sec-title">播放线路</div><div class="chips">' + (srcTabs || '<span class="muted">该资源没有可用的播放线路</span>') + '</div>' +
    '<div class="sec-title">选集</div><div class="eps">' + (eps || '<span class="muted">暂无可播放的剧集</span>') + '</div>' +
    '</div>';
}

/* ============================== 收藏 / 历史 ============================== */
function isFav(site, id) {
  return LS.get('favs', []).some((f) => f.site === site && f.id === id);
}

function toggleFav() {
  const d = S.detail;
  if (!d) return;
  const list = LS.get('favs', []);
  const i = list.findIndex((f) => f.site === d.site && f.id === d.id);
  if (i >= 0) { list.splice(i, 1); toast('已取消收藏'); }
  else { list.unshift({ site: d.site, siteName: d.site_name, id: d.id, name: d.name, pic: d.pic, ts: Date.now() }); toast('已收藏'); }
  LS.set('favs', list);
  renderDetailView();
  focusFirst('[data-act="fav"]');
}

function viewFav() {
  const favs = LS.get('favs', []);
  if (!favs.length) {
    app.innerHTML = '<div class="empty"><div class="big">还没有收藏</div><p>在详情页点「收藏」，影片就会出现在这里。</p>' +
      '<button class="f btn" data-act="go" data-route="home">去首页看看</button></div>';
    focusFirst();
    return;
  }
  app.innerHTML = '<div class="sec-title">我的收藏 <span class="count">' + favs.length + '</span></div><div class="grid">' +
    favs.map((f) => card({ id: f.id, name: f.name, pic: f.pic, _site: f.site, remarks: '', year: '', type_name: '' })).join('') + '</div>';
  focusFirst();
}

function pushHistory(d, srcIdx, epIdx) {
  const src = d.sources[srcIdx];
  const ep = src.episodes[epIdx];
  const list = LS.get('history', []).filter((h) => !(h.site === d.site && h.id === d.id));
  list.unshift({
    site: d.site, siteName: d.site_name, id: d.id, name: d.name, pic: d.pic,
    src: srcIdx, ep: epIdx, srcName: src.name, epName: ep.name, ts: Date.now(),
  });
  LS.set('history', list.slice(0, 60));
}

/* ============================== 播放器 ============================== */
function setPlayerSub(text) { $('#player-sub').textContent = text || ''; }

function setPlayerMsg(text) {
  const m = $('#player-msg');
  if (!text) { m.classList.add('hidden'); m.innerHTML = ''; return; }
  m.innerHTML = '<div class="spinner"></div><div>' + esc(text) + '</div>';
  m.classList.remove('hidden');
}

function showPlayerError(msg, tried) {
  const m = $('#player-msg');
  const list = (tried || []).slice(0, 6).map((t) => '<div class="tried">' + esc(t.name) + '：' + esc(t.error) + '</div>').join('');
  m.innerHTML = '<div class="big">无法播放</div><div>' + esc(msg || '解析失败') + '</div>' +
    (list ? '<div class="trieds">' + list + '</div>' : '') +
    '<div class="muted">可以试试「换解析」，或返回换一条线路</div>';
  m.classList.remove('hidden');
}

function showPlayer(opts) {
  opts = opts || {};
  const pl = $('#player');
  pl.classList.remove('hidden');
  document.body.classList.add('playing');
  $('#player-title').textContent = opts.title || '';
  setPlayerSub(opts.sub || '');
  const btn = (act) => pl.querySelector('[data-act="' + act + '"]');
  const prevB = btn('p-prev'), nextB = btn('p-next'), reB = btn('p-reparse');
  prevB.style.display = opts.prev === undefined ? 'none' : '';
  prevB.disabled = !opts.prev;
  prevB.textContent = opts.prevLabel || '上一集';
  nextB.disabled = !opts.next;
  nextB.textContent = opts.nextLabel || '下一集';
  reB.style.display = opts.reparse ? '' : 'none';
  const v = $('#video');
  requestAnimationFrame(() => { try { v.focus({ preventScroll: true }); } catch (e) { v.focus(); } });
}

function attachAndPlay(playUrl, rawUrl, state) {
  const v = $('#video');
  try { v.pause(); } catch (e) {}
  if (v._hls) { try { v._hls.destroy(); } catch (e) {} v._hls = null; }
  try { v.removeAttribute('src'); v.load(); } catch (e) {}
  state.isHlsShown = false;

  const isHls = /m3u8/i.test(rawUrl || '');
  if (isHls) {
    if (window.Hls && Hls.isSupported()) {
      const hls = new Hls({
        enableWorker: true,
        backBufferLength: 60,
        maxBufferLength: 30,
        manifestLoadingTimeOut: 20000,
        levelLoadingTimeOut: 20000,
        fragLoadingTimeOut: 30000,
      });
      v._hls = hls;
      let recovered = 0;
      hls.on(Hls.Events.ERROR, function (_, data) {
        if (!data.fatal) return;
        if (data.type === Hls.ErrorTypes.NETWORK_ERROR && recovered < 2) { recovered++; hls.startLoad(); }
        else if (data.type === Hls.ErrorTypes.MEDIA_ERROR && recovered < 2) { recovered++; hls.recoverMediaError(); }
        else if (state === S.player) {
          showPlayerError('HLS 播放失败（' + (data.details || data.type) + '）', []);
        }
      });
      hls.on(Hls.Events.MANIFEST_PARSED, function () {
        if (state === S.player) { setPlayerMsg(''); v.play().catch(function () {}); }
      });
      setPlayerMsg('正在缓冲…');
      hls.loadSource(playUrl);
      hls.attachMedia(v);
      return;
    }
    if (v.canPlayType('application/vnd.apple.mpegurl')) {
      v.src = playUrl;
      v.play().catch(function () {});
      return;
    }
    showPlayerError('当前浏览器不支持 HLS(m3u8)，请换用 Chrome / Edge / 电视浏览器', []);
    return;
  }
  v.src = playUrl;
  v.play().catch(function () {});
}

async function resolveAndPlay(state) {
  setPlayerMsg('正在解析播放地址…');
  let q = '/api/resolve?url=' + enc(state.rawUrl);
  if (state.parseTry != null) q += '&parse=' + state.parseTry;
  let r;
  try { r = await api(q, true); } catch (e) { if (state === S.player) showPlayerError('解析请求失败：' + e.message, []); return; }
  if (state !== S.player) return;
  if (!r.ok) { showPlayerError(r.error || '解析失败', r.tried || []); return; }
  state.lastResolve = r;
  setPlayerMsg('');
  if (state.subBase) setPlayerSub(state.subBase + ' · ' + (r.via || ''));
  attachAndPlay(r.play_url, r.raw_url, state);
}

async function openVodPlayer(d, srcIdx, epIdx) {
  const src = d.sources[srcIdx];
  const ep = src && src.episodes[epIdx];
  if (!ep) { toast('剧集不存在'); return; }
  const state = {
    kind: 'vod', d: d, srcIdx: srcIdx, epIdx: epIdx, rawUrl: ep.url, parseTry: null,
    subBase: src.name + ' · ' + ep.name,
  };
  S.player = state;
  S.seq++;
  S.detailSrc = srcIdx;
  pushHistory(d, srcIdx, epIdx);
  // 让地址栏与当前播放进度同步（自动连播/切集时也能刷新后接着播）
  try { history.replaceState(null, '', hashFor('play', { site: d.site, id: d.id, src: srcIdx, ep: epIdx })); } catch (e) {}
  const hasParses = !!((S.config && S.config.parses && S.config.parses.length));
  showPlayer({
    title: d.name, sub: state.subBase,
    prev: epIdx > 0, next: epIdx + 1 < src.episodes.length, reparse: hasParses || !/m3u8|\.mp4/i.test(ep.url),
  });
  await resolveAndPlay(state);
}

async function viewPlay(params) {
  const site = params.site;
  const id = params.id;
  const srcIdx = Math.max(0, Number(params.src || 0) || 0);
  const epIdx = Math.max(0, Number(params.ep || 0) || 0);
  if (!site || !id) throw new Error('缺少站点或影片 ID');
  app.innerHTML = '<div class="loading">正在准备播放…</div>';
  await ensureConfig();
  const d = await loadDetail(site, id);
  const key = site + '|' + id;
  if (!S.detail || S.detail._key !== key) S.detailSrc = srcIdx;
  d._key = key;
  S.detail = d;
  S.detailSrc = srcIdx;
  if (!d.sources.length) throw new Error('该资源没有可用的播放线路');
  if (!d.sources[srcIdx]) throw new Error('播放线路不存在');
  app.innerHTML = '';
  await openVodPlayer(d, srcIdx, epIdx);
}

function closePlayer(silent) {
  const p = S.player;
  if (!p) return;
  S.player = null;
  try {
    const v = $('#video');
    v.pause();
    if (v._hls) { v._hls.destroy(); v._hls = null; }
    v.removeAttribute('src');
    v.load();
  } catch (e) {}
  $('#player').classList.add('hidden');
  document.body.classList.remove('playing');
  setPlayerMsg('');
  if (silent) return;
  if (p.kind === 'vod' && p.d) {
    // 用 replaceState 回到详情页：不额外增加历史记录，遥控器「返回」直接回上一级
    try { history.replaceState(null, '', hashFor('detail', { site: p.d.site, id: p.d.id })); } catch (e) {}
    renderRoute();
  } else if (p.onClose) {
    p.onClose();
  }
}

function togglePlay() {
  const v = $('#video');
  if (v.paused) v.play().catch(function () {});
  else v.pause();
}

function seekBy(delta) {
  const v = $('#video');
  if (!isFinite(v.duration) || v.duration <= 0) return;
  try { v.currentTime = Math.max(0, Math.min(v.duration - 0.4, v.currentTime + delta)); } catch (e) {}
}

function reparse() {
  const p = S.player;
  if (!p || p.kind !== 'vod') return;
  const parses = (S.config && S.config.parses) || [];
  if (!parses.length) { toast('配置里没有解析器'); return; }
  if (p.parseTry == null) { p.parseTry = 0; toast('尝试解析器 #1：' + parses[0].name); }
  else if (p.parseTry + 1 >= parses.length) { p.parseTry = null; toast('换回自动解析'); }
  else { p.parseTry += 1; toast('尝试解析器 #' + (p.parseTry + 1) + '：' + parses[p.parseTry].name); }
  resolveAndPlay(p);
}

function playerPrev() {
  const p = S.player;
  if (!p) return;
  if (p.kind === 'vod') { if (p.epIdx > 0) openVodPlayer(p.d, p.srcIdx, p.epIdx - 1); }
  else if (p.kind === 'live') playChannel(p.idx - 1);
}

function playerNext() {
  const p = S.player;
  if (!p) return;
  if (p.kind === 'vod') {
    const src = p.d.sources[p.srcIdx];
    if (p.epIdx + 1 < src.episodes.length) openVodPlayer(p.d, p.srcIdx, p.epIdx + 1);
  } else if (p.kind === 'live') playChannel(p.idx + 1);
}

/* ============================== 直播 ============================== */
async function viewLive() {
  app.innerHTML = '<div class="loading">加载直播源…</div>';
  const r = await api('/api/live');
  S.live = r;
  const sources = r.sources || [];
  if (!sources.length) {
    app.innerHTML = '<div class="empty"><div class="big">没有直播源</div><p>当前配置里没有 lives（直播源）。到设置换一个包含直播源的配置，或粘贴直播源配置。</p>' +
      '<button class="f btn" data-act="go" data-route="settings">去设置</button></div>';
    focusFirst();
    return;
  }
  if (!sources.some((s) => s.id === S.liveSource)) S.liveSource = sources[0].id;
  app.innerHTML = '<div class="home"><aside id="lsrc" class="sites">' +
    sources.map((s) => '<button class="f sitebtn ' + (s.id === S.liveSource ? 'on' : '') + '" data-act="lsrc" data-id="' + esc(s.id) + '">' + esc(s.name) + '</button>').join('') +
    '</aside><section id="lmain" class="main"></section></div>';
  await loadLiveSource(S.liveSource);
}

async function loadLiveSource(id) {
  const main = $('#lmain');
  if (!main) return;
  main.innerHTML = '<div class="loading">加载频道列表…</div>';
  try {
    const r = await api('/api/live/channels?id=' + encodeURIComponent(id));
    if (!$('#lmain')) return;
    S.liveCh = { id: id, name: r.name, groups: r.groups || [], gi: 0 };
    renderLiveMain();
    if (!focusFirst('.chbtn')) focusFirst('.chip');
  } catch (e) {
    main.innerHTML = '<div class="empty"><div class="big">直播源加载失败</div><p>' + esc(e.message) + '</p>' +
      '<button class="f btn" data-act="lsrc" data-id="' + esc(id) + '">重试</button></div>';
    focusFirst();
  }
}

function renderLiveMain() {
  const L = S.liveCh;
  const main = $('#lmain');
  if (!L || !main) return;
  if (L.gi >= L.groups.length) L.gi = 0;
  const g = L.groups[L.gi] || { channels: [] };
  const chips = L.groups.map((x, i) =>
    '<button class="f chip ' + (i === L.gi ? 'on' : '') + '" data-act="lgroup" data-i="' + i + '">' + esc(x.name) + ' <span class="count">' + x.channels.length + '</span></button>'
  ).join('');
  const chs = (g.channels || []).map((c, i) => {
    const logo = c.logo ? '<img loading="lazy" src="/api/image?url=' + enc(c.logo) + '" onerror="this.remove()" alt="">' : '';
    return '<button class="f chbtn ' + (c.playable ? '' : 'off') + '" data-act="lch" data-i="' + i + '">' + logo + '<span>' + esc(c.name) + '</span></button>';
  }).join('');
  main.innerHTML = '<div class="chips">' + chips + '</div>' +
    '<div class="channels">' + (chs || '<div class="empty"><p>该分组没有频道</p></div>') + '</div>';
}

function focusChannel(i) {
  const btns = $$('#lmain .chbtn');
  if (!btns.length) return;
  const b = btns[Math.min(Math.max(i, 0), btns.length - 1)];
  if (b) focusEl(b);
}

function playChannel(idx) {
  const L = S.liveCh;
  if (!L) return;
  const group = L.groups[L.gi];
  if (!group) return;
  const list = group.channels || [];
  const ch = list[idx];
  if (!ch) return;
  if (!ch.playable) { toast('该频道不是 HTTP 流（' + String(ch.url).split(':')[0] + '://…），浏览器无法播放'); return; }

  const old = S.player;
  if (old && old.hls) { try { old.hls.destroy(); } catch (e) {} }

  let url = '/api/proxy?url=' + enc(ch.url);
  if (ch.referer) url += '&ref=' + enc(ch.referer);
  if (ch.ua) url += '&ua=' + enc(ch.ua);

  const state = { kind: 'live', idx: idx, rawUrl: ch.url, groupName: group.name };
  state.onClose = function () { renderLiveMain(); focusChannel(idx); };
  S.player = state;
  S.seq++;
  showPlayer({
    title: ch.name,
    sub: '直播 · ' + group.name + ' · ' + (idx + 1) + '/' + list.length,
    prev: idx > 0, next: idx + 1 < list.length,
    prevLabel: '上一频道', nextLabel: '下一频道', reparse: false,
  });
  setPlayerMsg('');
  attachAndPlay(url, ch.url, state);
}

/* ============================== 设置 ============================== */
async function viewSettings() {
  const st = await ensureStatus(true);
  const cfg = await ensureConfig(true);
  const c = st.config || {};
  const sites = cfg.sites || [];
  const unsupported = sites.filter((s) => !s.supported);
  const supported = sites.filter((s) => s.supported);
  const loaded = c.loaded ? new Date((c.loaded_at || 0) * 1000).toLocaleString() : '—';

  app.innerHTML = '<div class="settings">' +
    '<div class="sec-title">TVBox 配置</div>' +
    '<div class="card-box"><p class="muted">填写 TVBox 接口地址（订阅 JSON），或直接填写一个苹果 CMS 接口地址（如 <code>https://example.com/api.php/provide/vod/</code>）。</p>' +
    '<div class="row"><input id="cfg-url" class="f" placeholder="https://… 配置地址" value="' + esc(c.kind === 'url' ? (c.label || '') : '') + '" autocomplete="off">' +
    '<button class="f btn" data-act="load-url">加载配置</button></div>' +
    '<details class="paste"><summary>或者粘贴配置 JSON 内容</summary><textarea id="cfg-content" class="f" rows="5" placeholder="粘贴 TVBox 配置 JSON…"></textarea>' +
    '<button class="f btn" data-act="load-content">加载粘贴的内容</button></details>' +
    '<div class="row" style="margin-top:12px"><button class="f btn ghost" data-act="reload-cfg">重新拉取当前配置</button></div></div>' +
    '<div class="sec-title">当前状态</div>' +
    '<div class="card-box kv">' +
    '<div><i>版本</i><b>' + esc(st.version) + '</b></div>' +
    '<div><i>配置来源</i><b class="wrap">' + esc(c.label || '未加载') + '</b></div>' +
    '<div><i>加载时间</i><b>' + esc(loaded) + '</b></div>' +
    (c.warning ? '<div><i>提示</i><b class="warn">' + esc(c.warning) + '</b></div>' : '') +
    '<div><i>站点</i><b>可用 ' + (c.sites_supported || 0) + ' / 共 ' + (c.sites_total || 0) + '</b></div>' +
    '<div><i>直播源</i><b>' + (c.lives || 0) + '</b></div>' +
    '<div><i>解析器</i><b>' + (c.parses || 0) + '</b></div>' +
    '<div><i>电视访问地址</i><b class="lan">' + esc(st.lan_url || '') + '</b></div>' +
    '</div>' +
    '<div class="sec-title">可用的站点 <span class="count">' + supported.length + '</span></div>' +
    '<div class="card-box sitelist">' + (supported.map((s) =>
      '<div><b>' + esc(s.name) + '</b>' + (s.group ? '<em>' + esc(s.group) + '</em>' : '') + '<span>' + esc(s.api) + '</span></div>'
    ).join('') || '<span class="muted">无</span>') + '</div>' +
    (unsupported.length ? '<details class="failed"><summary>' + unsupported.length + ' 个站点 v0.1 暂不支持（csp / JAR 爬虫等）</summary>' +
      unsupported.map((s) => '<div><b>' + esc(s.name) + '</b>：' + esc(s.reason) + '</div>').join('') + '</details>' : '') +
    '<p class="foot muted">本工具不提供任何影视资源，所有配置与内容均由你自己提供，请遵守当地法律法规。RustBox v' + esc(st.version) + '</p>' +
    '</div>';
  focusFirst('#cfg-url');
}

async function loadConfigFrom(url, content) {
  toast('正在加载配置…');
  try {
    const r = await post('/api/config/load', url ? { url: url } : { content: content });
    S.status = r;
    S.config = null; S.site = ''; S.view = null; S.search = null;
    S.detailCache = null; S.detail = null; S.detailSrc = 0;
    S.live = null; S.liveCh = null; S.liveSource = '';
    LS.set('site', '');
    const c = r.config || {};
    toast('配置已加载：可用站点 ' + (c.sites_supported || 0) + ' / ' + (c.sites_total || 0) + '，直播源 ' + (c.lives || 0), 3600);
    await ensureConfig(true);
    const cur = parseHash();
    if (cur.name === 'settings') { await renderRoute(); }
    else if (location.hash === hashFor('home')) { await renderRoute(); }
    else go('home');
  } catch (e) {
    toast('加载失败：' + e.message, 6000);
  }
}

/* ============================== 交互动作 ============================== */
function handleAct(act, el) {
  const d = el.dataset || {};
  switch (act) {
    case 'go': {
      const target = hashFor(d.route);
      const cur = location.hash;
      if (cur === target || (d.route === 'home' && (cur === '' || cur === '#/' ))) renderRoute();
      else location.hash = target;
      break;
    }
    case 'site': {
      if (S.site === d.site) break;
      S.site = d.site; LS.set('site', d.site);
      $$('#sites .sitebtn').forEach((b) => b.classList.toggle('on', b.dataset.site === d.site));
      loadSiteHome(d.site);
      break;
    }
    case 'cat': loadCategory(d.tid || '', 1); break;
    case 'page': if (S.view) loadCategory(S.view.tid, Number(d.pg) || 1); break;
    case 'reload-home': loadSiteHome(S.site); break;
    case 'detail': go('detail', { site: d.site, id: d.id }); break;
    case 'hist': {
      const h = LS.get('history', [])[Number(d.i)];
      if (h) go('play', { site: h.site, id: h.id, src: h.src, ep: h.ep });
      break;
    }
    case 'back': history.back(); break;
    case 'd-src': S.detailSrc = Number(d.i) || 0; renderDetailView(); focusFirst('.epbtn'); break;
    case 'd-ep': if (S.detail) go('play', { site: S.detail.site, id: S.detail.id, src: S.detailSrc || 0, ep: Number(d.i) || 0 }); break;
    case 'fav': toggleFav(); break;
    case 'search': doSearchInput(); break;
    case 'lsrc': {
      if (S.liveSource === d.id) break;
      S.liveSource = d.id;
      $$('#lsrc .sitebtn').forEach((b) => b.classList.toggle('on', b.dataset.id === d.id));
      loadLiveSource(d.id);
      break;
    }
    case 'lgroup': if (S.liveCh) { S.liveCh.gi = Number(d.i) || 0; renderLiveMain(); if (!focusFirst('.chbtn')) focusFirst('.chip'); } break;
    case 'lch': playChannel(Number(d.i) || 0); break;
    case 'load-url': {
      const input = $('#cfg-url');
      const v = input ? input.value.trim() : '';
      if (!v) { toast('请填写配置地址'); break; }
      loadConfigFrom(v, null);
      break;
    }
    case 'load-content': {
      const ta = $('#cfg-content');
      const v = ta ? ta.value.trim() : '';
      if (!v) { toast('请粘贴配置内容'); break; }
      loadConfigFrom(null, v);
      break;
    }
    case 'reload-cfg': {
      const input = $('#cfg-url');
      const v = input ? input.value.trim() : '';
      if (v) loadConfigFrom(v, null); else toast('当前不是 URL 配置，无法重新拉取');
      break;
    }
    case 'p-toggle': togglePlay(); break;
    case 'p-close': closePlayer(false); break;
    case 'p-reparse': reparse(); break;
    case 'p-prev': playerPrev(); break;
    case 'p-next': playerNext(); break;
    default: break;
  }
}

document.addEventListener('click', function (e) {
  const t = e.target && e.target.closest ? e.target.closest('[data-act]') : null;
  if (!t) return;
  handleAct(t.dataset.act, t, e);
});

/* ============================== 遥控器焦点导航 ============================== */
function focusEl(el) {
  if (!el) return;
  try { el.focus({ preventScroll: true }); } catch (e) { try { el.focus(); } catch (e2) {} }
  if (el.scrollIntoView) {
    try { el.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'smooth' }); } catch (e) { el.scrollIntoView(); }
  }
}

function focusFirst(sel) {
  const el = (sel && app.querySelector(sel)) || app.querySelector('.f');
  if (el) { focusEl(el); return true; }
  return false;
}

function focusables() {
  const scope = S.player ? $('#player') : document;
  return Array.from(scope.querySelectorAll('.f')).filter(function (el) {
    if (el.disabled) return false;
    if (el.offsetParent === null) return false;
    if (S.player && !el.closest('#player')) return false;
    if (!S.player && el.closest('#player')) return false;
    return true;
  });
}

function moveFocus(dir) {
  const els = focusables();
  if (!els.length) return false;
  const active = document.activeElement;
  const cur = active && els.indexOf(active) >= 0 ? active : null;
  if (!cur) { focusEl(els[0]); return true; }
  const cr = cur.getBoundingClientRect();
  const cx = cr.left + cr.width / 2;
  const cy = cr.top + cr.height / 2;
  let best = null;
  let bestScore = Infinity;
  for (let i = 0; i < els.length; i++) {
    const el = els[i];
    if (el === cur) continue;
    const r = el.getBoundingClientRect();
    const x = r.left + r.width / 2;
    const y = r.top + r.height / 2;
    let dMain, dCross;
    if (dir === 'left') { if (x >= cx - 6) continue; dMain = cx - x; dCross = Math.abs(cy - y); }
    else if (dir === 'right') { if (x <= cx + 6) continue; dMain = x - cx; dCross = Math.abs(cy - y); }
    else if (dir === 'up') { if (y >= cy - 6) continue; dMain = cy - y; dCross = Math.abs(cx - x); }
    else { if (y <= cy + 6) continue; dMain = y - cy; dCross = Math.abs(cx - x); }
    const score = dMain + dCross * 2.4;
    if (score < bestScore) { bestScore = score; best = el; }
  }
  if (best) { focusEl(best); return true; }
  return false;
}

window.addEventListener('keydown', function (e) {
  const k = e.key;
  const ae = document.activeElement;
  const tag = (ae && ae.tagName) || '';
  const typing = tag === 'INPUT' || tag === 'TEXTAREA';

  // —— 播放器打开时 ——
  if (S.player) {
    const v = $('#video');
    if (k === 'Escape' || k === 'BrowserBack' || k === 'GoBack') { e.preventDefault(); closePlayer(false); return; }
    if (ae === v) {
      if (k === 'Enter' || k === ' ') { e.preventDefault(); togglePlay(); return; }
      if (k === 'ArrowLeft') { e.preventDefault(); seekBy(-10); return; }
      if (k === 'ArrowRight') { e.preventDefault(); seekBy(10); return; }
      if (k === 'ArrowUp' || k === 'ArrowDown') { e.preventDefault(); moveFocus(k === 'ArrowUp' ? 'up' : 'down'); return; }
      return;
    }
    if (k === 'ArrowLeft' || k === 'ArrowRight' || k === 'ArrowUp' || k === 'ArrowDown') {
      e.preventDefault();
      moveFocus({ ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down' }[k]);
      return;
    }
    if ((k === 'Enter' || k === ' ') && ae && ae.classList && ae.classList.contains('f') && tag !== 'BUTTON' && tag !== 'A') {
      e.preventDefault(); ae.click(); return;
    }
    return;
  }

  // —— 输入框中 ——
  if (typing) {
    if (k === 'Escape') { try { ae.blur(); } catch (err) {} return; }
    if (k === 'Enter') {
      if (ae.id === 'q') { e.preventDefault(); doSearchInput(); }
      else if (ae.id === 'cfg-url') { e.preventDefault(); handleAct('load-url', ae); }
    }
    if (k === 'ArrowDown' && tag === 'INPUT') { if (moveFocus('down')) e.preventDefault(); }
    return;
  }

  // —— 普通页面 ——
  const dir = { ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down' }[k];
  if (dir) { if (moveFocus(dir)) e.preventDefault(); return; }
  if (k === 'Enter' || k === ' ') {
    if (ae && ae.classList && ae.classList.contains('f') && ['BUTTON', 'A', 'INPUT', 'TEXTAREA', 'VIDEO'].indexOf(tag) < 0) {
      e.preventDefault(); ae.click();
    }
    return;
  }
  if (k === 'Backspace') {
    e.preventDefault();
    if (parseHash().name !== 'home') history.back();
    return;
  }
});

/* ============================== 播放器事件 / 时钟 ============================== */
function initPlayerEvents() {
  const v = $('#video');
  v.addEventListener('ended', function () {
    const p = S.player;
    if (!p) return;
    if (p.kind === 'vod') {
      const src = p.d.sources[p.srcIdx];
      if (src && p.epIdx + 1 < src.episodes.length) openVodPlayer(p.d, p.srcIdx, p.epIdx + 1);
    } else if (p.kind === 'live' && p.onEnded) {
      p.onEnded();
    }
  });
  v.addEventListener('error', function () {
    const p = S.player;
    if (p && !p.hls && !v._hls && v.error && !p._errShown) {
      p._errShown = true;
      showPlayerError('视频加载失败（错误码 ' + (v.error.code || '?') + '）', []);
    }
  });
}

function tickClock() {
  const el = $('#clock');
  if (!el) return;
  const d = new Date();
  const hh = ('0' + d.getHours()).slice(-2);
  const mm = ('0' + d.getMinutes()).slice(-2);
  el.textContent = hh + ':' + mm;
}

/* ============================== 启动 ============================== */
window.addEventListener('hashchange', function () { renderRoute(); });

(async function init() {
  tickClock();
  setInterval(tickClock, 15000);
  initPlayerEvents();
  await renderRoute();
})();
