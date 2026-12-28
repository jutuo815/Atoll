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

  // ── 运行时状态：融合 MAIN world 通用 SSE 流 + DOM 停止按钮 / aria-busy ──
  let streamActive = false;     // 通用 fetch/EventSource 流式响应是否进行中
  let streamErr = false;        // 流式请求是否异常中断
  let stopVisible = false;      // 停止按钮或 aria-busy 当前是否可见
  let pendingThinkingUntil = 0; // 用户刚提交后的短思考窗口（6s 超时自动收敛）
  let wasRunning = false;       // 上一轮是否处于生成中（用于 run → done 跳转）
  let lastState = 'idle';
  let disabled = false;

  // 监听 MAIN world 的 stream-hook.js 派发的流式状态事件
  window.addEventListener('atoll-stream-state', (ev) => {
    const d = (ev && ev.detail) || {};
    streamActive = !!d.active;
    streamErr = !!d.err;
    if (streamActive) {
      pendingThinkingUntil = 0;
    }
    scheduleRecompute();
  });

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
    const hasStop = rule.stop.some((sel) => {
      const el = document.querySelector(sel);
      // offsetParent === null 表示元素或祖先被隐藏（display:none / 不可见）
      return !!el && el.offsetParent !== null;
    });
    const hasAriaBusy = !!document.querySelector('[aria-busy="true"]');
    stopVisible = hasStop || hasAriaBusy;
  }

  // 状态推导：SSE 流或停止按钮/aria-busy 活跃 → run；流异常 → err；
  // 刚提交（6s 窗口内）→ thinking；一轮生成结束（run → 空闲）→ done；其余 → idle。
  function recompute() {
    if (disabled) return;
    refreshStopButton();

    let next;
    if (streamActive || stopVisible) {
      next = 'run';
      pendingThinkingUntil = 0;
      streamErr = false;
      wasRunning = true;
    } else if (streamErr) {
      next = 'err';
      streamErr = false;
      wasRunning = false;
    } else if (Date.now() < pendingThinkingUntil) {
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

  // ── 提交动作识别 ─────────────────────────────────────────────────────

  // 点发送按钮 / 在输入框回车：给 6s thinking 窗口，等停止按钮出现或自动收敛。
  function markThinking() {
    pendingThinkingUntil = Date.now() + 6000;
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
