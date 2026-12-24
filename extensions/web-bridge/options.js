// Atoll Web Bridge · 选项页脚本
//
// 展示宿主连接状态、按站点开关上报、手动发一条测试事件。
// 开关存 chrome.storage.local 的 disabledSites（规则 id 数组），内容脚本实时监听同步。

'use strict';

const statusEl = document.getElementById('status');
const siteListEl = document.getElementById('site-list');
const testSiteEl = document.getElementById('test-site');
const testBtn = document.getElementById('test-btn');
const testResultEl = document.getElementById('test-result');
const extIdEl = document.getElementById('ext-id');

extIdEl.textContent = chrome.runtime.id || '（未获取到）';

let disabledSites = [];

function escapeHtml(s) {
  return String(s).replace(/[&<>"']/g, (c) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;',
  }[c]));
}

function renderSites() {
  siteListEl.innerHTML = '';
  testSiteEl.innerHTML = '';
  ATOLL_RULES.forEach((rule) => {
    const off = disabledSites.includes(rule.id);

    const row = document.createElement('div');
    row.className = 'row';
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.id = 'site-' + rule.id;
    cb.checked = !off;
    cb.addEventListener('change', () => {
      if (cb.checked) {
        disabledSites = disabledSites.filter((x) => x !== rule.id);
      } else if (!disabledSites.includes(rule.id)) {
        disabledSites.push(rule.id);
      }
      chrome.storage.local.set({ disabledSites });
    });
    const label = document.createElement('label');
    label.htmlFor = 'site-' + rule.id;
    label.textContent = `${rule.label}（${rule.id}）`;
    row.appendChild(cb);
    row.appendChild(label);
    siteListEl.appendChild(row);

    const opt = document.createElement('option');
    opt.value = rule.id;
    opt.textContent = rule.label;
    testSiteEl.appendChild(opt);
  });
}

function fmtTs(ts) {
  if (!ts) return '—';
  return new Date(ts).toLocaleTimeString();
}

function renderStatus(st) {
  if (!st) {
    statusEl.textContent = '暂无状态';
    return;
  }
  const head = st.connected
    ? '<span class="status-ok">✓ 已连接本机宿主</span>'
    : '<span class="status-bad">✗ 未连接宿主</span>';
  const detail = st.lastState
    ? `最近：${escapeHtml(st.lastApp || st.lastSite)} · ${escapeHtml(st.lastState)} · ${escapeHtml(fmtTs(st.lastTs))} · 累计 ${escapeHtml(String(st.count))} 条`
    : '尚未收到事件';
  const err = st.lastError
    ? `<div class="muted">错误：${escapeHtml(st.lastError)}</div>`
    : '';
  statusEl.innerHTML = `${head}<div class="muted">${detail}</div>${err}`;
}

function refreshStatus() {
  chrome.runtime.sendMessage({ type: 'atoll-status' }, (resp) => {
    if (chrome.runtime.lastError) {
      statusEl.textContent = '后台不可用：' + chrome.runtime.lastError.message;
      return;
    }
    renderStatus(resp && resp.status);
  });
}

testBtn.addEventListener('click', () => {
  const site = testSiteEl.value;
  const rule = ATOLL_RULES.find((r) => r.id === site);
  chrome.runtime.sendMessage({
    type: 'atoll-test',
    site,
    app: rule ? rule.label : '测试站点',
    state: 'run',
    title: `手动测试事件 · ${rule ? rule.label : site}`,
  }, () => {
    testResultEl.textContent = '已发送，请看上方连接状态是否变为已连接。';
  });
});

chrome.storage.local.get(['disabledSites'], (res) => {
  disabledSites = Array.isArray(res.disabledSites) ? res.disabledSites : [];
  renderSites();
  refreshStatus();
  // 2 秒轮询一次状态；Service Worker 休眠后下次打开页面会自动刷新。
  setInterval(refreshStatus, 2000);
});
