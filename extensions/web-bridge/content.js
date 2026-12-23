// Atoll Web Bridge · 内容脚本
//
// 职责（边界严格收窄）：
//   1. 按 rules.js 识别当前站点；
//   2. 通过「停止生成」按钮可见性 + aria-busy + fetch/EventSource 流生命周期，
//      推导 thinking / run / done / err 四种状态；
//   3. 把状态 + 对话标题（截断 60 字符）+ 站点标识 + 会话分组键发给 background。
//
// 隐私红线（与 README 一致）：
//   · 不读取、不转发任何消息正文、提问、回复；
//   · 不读取 URL 的 query 参数与 hash（会话键只取 pathname）；
//   · 不接入任何第三方统计/上报服务。

(() => {
  'use strict';

  // 防重复注入：SPA 偶尔会二次执行内容脚本，钩子只装一次。
  if (window.__atollBridgeInstalled) return;
  window.__atollBridgeInstalled = true;

  const rule = typeof atollMatchSite === 'function'
    ? atollMatchSite(location.href)
    : null;
  if (!rule) return;

  // ── 运行时状态 ──────────────────────────────────────────────────────
  let streamOpen = 0;          // 在途生成请求数（fetch + EventSource）
  let stopVisible = false;      // 停止按钮当前是否可见
  let pendingThinking = false; // 用户刚提交，等待首个流
  let wasRunning = false;       // 上一轮是否处于生成中（用于 run → done 跳转）
  let lastState = 'idle';
  let errUntil = 0;             // err 状态保持到的时间戳（之后自动回落）
  let disabled = false;

  const MAX_TITLE = 60;

  // ── 工具函数 ────────────────────────────────────────────────────────

  // 标题归一化：折叠空白、截断到 60 字符。只取标题，不取正文。
  function trimTitle(text) {
    const t = (text || '').replace(/\s+/g, ' ').trim();
    return t.length > MAX_TITLE ? t.slice(0, MAX_TITLE) : t;
  }

  // 对话标题：按规则表选择器依次找，找不到再退回 document.title。
  function extractTitle() {
    for (const sel of rule.title) {
      const el = document.querySelector(sel);
      if (el) {
        const t = trimTitle(el.innerText || el.textContent || '');
        if (t) return t;
      }
    }
    return trimTitle(document.title || '');
  }

  // 会话分组键：站点 id + 路径名。刻意不带上 query/hash，避免把敏感参数带进岛上。
  function sessionId() {
    const path = location.pathname.replace(/\/+$/, '');
    return rule.id + (path ? ':' + path : '');
  }

  function emit(state) {
    const payload = {
      type: 'atoll-event',
      app: rule.label,
      site: rule.id,
      session_id: sessionId(),
      state,
      title: extractTitle(),
      ts: Date.now(),
    };
    // lastError 吞掉「宿主未连接」之类的错误：扩展不据此报错，宿主上线后自然恢复。
    chrome.runtime.sendMessage(payload, () => { void chrome.runtime.lastError; });
  }

  function refreshStopButton() {
    stopVisible = rule.stop.some((sel) => {
      const el = document.querySelector(sel);
      // offsetParent === null 表示元素或祖先被隐藏（display:none / 不可见）
      return !!el && el.offsetParent !== null;
    });
  }

  // 状态推导：err 短期保持；流在途或停止按钮在 → run；刚提交 → thinking；
  // 一轮生成结束（run → 空闲）→ done；其余 → idle。
  function recompute() {
    if (disabled) return;
    refreshStopButton();

    let next;
    if (Date.now() < errUntil) {
      next = 'err';
    } else if (streamOpen > 0 || stopVisible) {
      next = 'run';
      wasRunning = true;
    } else if (pendingThinking) {
      next = 'thinking';
    } else if (wasRunning) {
      next = 'done';
      wasRunning = false;
    } else {
      next = 'idle';
    }

    if (next !== lastState) {
      lastState = next;
      emit(next);
    }
  }

  let timer = null;
  function scheduleRecompute() {
    if (timer) return;
    timer = setTimeout(() => {
      timer = null;
      recompute();
    }, 400);
  }

  // ── 网络流生命周期钩子 ────────────────────────────────────────────────

  function streamStart() {
    streamOpen += 1;
    pendingThinking = false;
    scheduleRecompute();
  }

  // ok=false 表示流以错误/中断结束；err 保持 4 秒后自动回落，避免永久挂在 err。
  function streamEnd(hadError) {
    streamOpen = Math.max(0, streamOpen - 1);
    if (hadError) errUntil = Date.now() + 4000;
    scheduleRecompute();
  }

  function installFetchHook() {
    if (window.__atollFetchHooked) return;
    window.__atollFetchHooked = true;
    const origFetch = window.fetch.bind(window);
    window.fetch = function (input, init) {
      const method = ((init && init.method) ||
        (input && input.method) || 'GET').toUpperCase();
      // GET 多为静态资源/轮询，不计入生成流；只拦 POST/PUT 等写入类请求。
      if (method === 'GET') return origFetch(input, init);
      streamStart();
      const p = origFetch(input, init);
      p.then(() => streamEnd(false)).catch(() => streamEnd(true));
      return p;
    };
  }

  function installEventSourceHook() {
    if (window.__atollEsHooked || typeof window.EventSource === 'undefined') return;
    window.__atollEsHooked = true;
    const OrigES = window.EventSource;
    function AtollEventSource(url, opts) {
      const es = new OrigES(url, opts);
      streamStart();
      es.addEventListener('error', () => streamEnd(true));
      return es;
    }
    AtollEventSource.prototype = OrigES.prototype;
    AtollEventSource.CONNECTING = OrigES.CONNECTING;
    AtollEventSource.OPEN = OrigES.OPEN;
    AtollEventSource.CLOSED = OrigES.CLOSED;
    window.EventSource = AtollEventSource;
  }

  // ── 提交动作识别 ─────────────────────────────────────────────────────

  // 点发送按钮 / 在输入框回车：先记为 thinking，等流起来再转 run。
  function markThinking() {
    pendingThinking = true;
    scheduleRecompute();
  }

  function installComposerHooks() {
    document.addEventListener('click', (ev) => {
      const el = ev.target;
      if (!(el instanceof Element)) return;
      const btn = el.closest('button');
      if (!btn) return;
      const label = (btn.getAttribute('aria-label') || '').toLowerCase();
      const testId = (btn.getAttribute('data-testid') || '').toLowerCase();
      if (
        /发送|send|submit/.test(label) ||
        /send|submit|message/.test(testId) ||
        btn.type === 'submit'
      ) {
        markThinking();
      }
    }, true);

    document.addEventListener('keydown', (ev) => {
      if (ev.key !== 'Enter' || ev.shiftKey || ev.metaKey || ev.ctrlKey) return;
      const el = ev.target;
      if (el instanceof HTMLTextAreaElement ||
        (el instanceof HTMLElement && el.isContentEditable)) {
        markThinking();
      }
    }, true);
  }

  // ── DOM 观察 + 兜底轮询 ──────────────────────────────────────────────

  function installObserver() {
    const obs = new MutationObserver(scheduleRecompute);
    obs.observe(document.documentElement, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['aria-busy', 'aria-label', 'data-testid'],
    });
    // SPA 路由切换 / 节点重建可能绕过 MutationObserver，1.5s 兜底重算一次。
    setInterval(recompute, 1500);
  }

  // ── 站点开关（与 options 页共用 chrome.storage.local）──────────────────

  function applyDisabled(off) {
    disabled = off;
    if (off) {
      // 用户在设置里关掉该站点：立刻回落 idle，不再上报。
      lastState = 'idle';
    } else {
      recompute();
    }
  }

  chrome.storage.local.get(['disabledSites'], (res) => {
    const off = Array.isArray(res.disabledSites) && res.disabledSites.includes(rule.id);
    applyDisabled(off);
    installFetchHook();
    installEventSourceHook();
    installComposerHooks();
    installObserver();
  });

  // 设置页改动开关后即时同步，不必刷新页面。
  chrome.storage.onChanged.addListener((changes, area) => {
    if (area !== 'local' || !changes.disabledSites) return;
    const off = Array.isArray(changes.disabledSites.newValue) &&
      changes.disabledSites.newValue.includes(rule.id);
    applyDisabled(off);
  });
})();
