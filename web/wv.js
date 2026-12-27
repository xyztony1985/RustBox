// RustBox WebView2 播放页脚本（v0.3.22）
// 与 Rust 侧通信：页面事件 POST /api/wv/event（JSON）→ Msg::WebView；Rust 通过 evaluate_script 调 window.__rb.cmd({...})。
// （不用 wry 的 IPC handler：GNU 工具链下会在创建 WebView2 时阻塞。）
(function () {
  'use strict';
  var v = document.getElementById('v');
  var loadEl = document.getElementById('load');
  var loadTxt = document.getElementById('loadtxt');
  function showLoad(t) {
    if (!loadEl) return;
    if (loadTxt && t) loadTxt.textContent = t;
    loadEl.classList.remove('hide');
  }
  function hideLoad() {
    if (loadEl) loadEl.classList.add('hide');
  }
  var hls = null;
  var cur = null; // 当前加载会话 { url, isHls, triedHls, gen }
  var gen = 0;

  function post(o) {
    try {
      fetch('/api/wv/event', {
        method: 'POST',
        headers: { 'Content-Type': 'text/plain' },
        body: JSON.stringify(o),
        keepalive: true
      }).catch(function () {});
    } catch (e) {}
  }

  function clamp01(n) {
    n = Number(n);
    if (!isFinite(n)) return 1;
    return Math.max(0, Math.min(1, n));
  }

  function errText() {
    var err = v.error;
    if (!err) return 'unknown';
    var map = { 1: '加载被中止', 2: '网络错误', 3: '解码失败', 4: '片源不可用或格式不支持' };
    var base = map[err.code] || ('错误 ' + err.code);
    return err.message ? base + '：' + err.message : base;
  }

  function safePlay() {
    try {
      var p = v.play();
      if (p && p.catch) p.catch(function () { /* 自动播放被拒时静默等待 */ });
    } catch (e) {}
  }

  // 已缓冲到的绝对位置（秒）：取包含当前播放位置的缓冲区间末尾，没有则取最大末尾（v0.3.25 进度条缓冲条用）
  function bufferedEnd() {
    try {
      var bs = v.buffered, t = v.currentTime || 0, end = 0, i;
      for (i = 0; i < bs.length; i++) {
        if (bs.start(i) <= t + 0.5) end = Math.max(end, bs.end(i));
      }
      if (end <= 0) {
        for (i = 0; i < bs.length; i++) end = Math.max(end, bs.end(i));
      }
      return isFinite(end) && end > 0 ? end : 0;
    } catch (e) { return 0; }
  }

  // 下载速率估算（v0.3.48）：HLS 用 hls.js 的带宽估计（bit/s → 字节/秒）；其他情况量不到返回 null
  function speedBps() {
    try {
      if (hls && isFinite(hls.bandwidthEstimate) && hls.bandwidthEstimate > 0) {
        return hls.bandwidthEstimate / 8;
      }
    } catch (e) {}
    return null;
  }

  function postTime() {
    if (!cur) return;
    post({
      e: 'time',
      t: v.currentTime || 0,
      d: isFinite(v.duration) && v.duration > 0 ? v.duration : 0,
      b: bufferedEnd(),
      s: speedBps()
    });
  }

  function reset() {
    gen++;
    // 空闲 / 等待起播时页面显示加载提示（不露出纯黑画面）；真正起播（playing）后 hideLoad
    showLoad('正在加载视频…');
    cur = null;
    if (hls) { try { hls.destroy(); } catch (e) {} hls = null; }
    try { v.pause(); } catch (e) {}
    v.removeAttribute('src');
    try { v.load(); } catch (e) {}
  }

  function useHls(url, g) {
    if (!(window.Hls && window.Hls.isSupported())) return false;
    try { v.removeAttribute('src'); v.load(); } catch (e) {}
    hls = new Hls({ enableWorker: true });
    hls.on(Hls.Events.ERROR, function (ev, data) {
      if (g !== gen) return;
      if (data && data.fatal) {
        post({ e: 'error', msg: 'HLS ' + (data.details || data.type || 'fatal') });
        cur = null;
      }
    });
    hls.loadSource(url);
    hls.attachMedia(v);
    safePlay();
    return true;
  }

  function begin(c) {
    reset();
    var g = gen;
    cur = { url: c.url, isHls: !!c.hls, triedHls: false, gen: g };
    showLoad('正在加载视频…');
    if (c.vol != null) v.volume = clamp01(c.vol / 100);
    if (c.hls && useHls(c.url, g)) return;
    v.src = c.url;
    safePlay();
  }

  // ── 播放器事件 → Rust ──
  v.addEventListener('loadedmetadata', function () {
    post({
      e: 'loaded',
      d: isFinite(v.duration) && v.duration > 0 ? v.duration : 0,
      w: v.videoWidth | 0,
      h: v.videoHeight | 0
    });
  });
  v.addEventListener('durationchange', function () {
    if (isFinite(v.duration) && v.duration > 0) post({ e: 'dur', d: v.duration });
  });
  v.addEventListener('timeupdate', function () {
    postTime();
  });
  // 暂停时缓冲仍会继续推进（progress 事件）：同样上报位置与缓冲末尾，进度条浅色缓冲条随之增长
  v.addEventListener('progress', function () {
    postTime();
  });
  v.addEventListener('playing', function () {
    if (cur) { hideLoad(); post({ e: 'playing' }); }
  });
  v.addEventListener('waiting', function () {
    if (cur) showLoad('正在缓冲…');
  });
  v.addEventListener('stalled', function () {
    if (cur) showLoad('正在缓冲…');
  });
  v.addEventListener('play', function () {
    if (cur) post({ e: 'paused', p: false });
  });
  v.addEventListener('pause', function () {
    if (cur) post({ e: 'paused', p: true });
  });
  v.addEventListener('ended', function () {
    if (cur) { hideLoad(); post({ e: 'ended' }); }
  });
  v.addEventListener('error', function () {
    if (!cur || cur.gen !== gen) return;
    if (!v.currentSrc && !v.getAttribute('src')) return;
    // 扩展名看不出是 HLS 的地址（没有 .m3u8）先用 <video> 直连失败时，再用 hls.js 试一次
    if (!cur.isHls && !cur.triedHls && window.Hls && window.Hls.isSupported()) {
      cur.triedHls = true;
      if (useHls(cur.url, cur.gen)) return;
    }
    var g = cur.gen;
    cur = null;
    if (g === gen) {
      showLoad('播放失败：' + errText());
      post({ e: 'error', msg: errText() });
    }
  });

  // 禁用右键菜单 / 拖拽（点击与快捷键都由 Rust 侧统一处理）
  document.addEventListener('contextmenu', function (e) { e.preventDefault(); });
  document.addEventListener('dragstart', function (e) { e.preventDefault(); });

  // ── Rust → 页面命令 ──
  window.__rb = {
    cmd: function (m) {
      if (!m || !m.c) return;
      switch (m.c) {
        case 'load':
          begin(m);
          break;
        case 'play':
          safePlay();
          break;
        case 'pause':
          try { v.pause(); } catch (e) {}
          break;
        case 'seek':
          if (cur && isFinite(m.t)) {
            try { v.currentTime = Math.max(0, Number(m.t)); } catch (e) {}
          }
          break;
        case 'vol':
          if (m.vol != null) v.volume = clamp01(m.vol / 100);
          break;
        case 'stop':
          reset();
          break;
      }
    }
  };

  post({ e: 'ready' });
})();
