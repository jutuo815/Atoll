// Atoll Web Bridge · 后台 Service Worker
//
// 职责：内容脚本把状态事件发过来，这里经 Native Messaging 转发给本机 Atoll 宿主；
// 同时记录最近一次事件的状态，供选项页「连接状态」展示。
//
// 不在后台做任何内容解析：正文/提问一律不进 Service Worker，守住隐私边界。

// 与 Rust 宿主侧 HOST_NAME、注册表键名保持一致，改动必须两边同步。
const HOST_NAME = 'com.atoll.webbridge';

// 最近一次事件的快照（Service Worker 重启后内存清空，选项页会重新拉取，属可接受范围）。
const status = {
  connected: false,
  lastSite: '',
  lastApp: '',
  lastState: '',
  lastTs: 0,
  lastError: '',
  count: 0,
};

// 把一条事件转发给本机宿主；宿主未安装/未启动时记一笔错误，不抛异常。
function forward(payload) {
  chrome.runtime.sendNativeMessage(HOST_NAME, payload, () => {
    if (chrome.runtime.lastError) {
      status.connected = false;
      status.lastError = chrome.runtime.lastError.message || 'native host 不可用';
      return;
    }
    status.connected = true;
    status.lastError = '';
    status.lastSite = payload.site || '';
    status.lastApp = payload.app || '';
    status.lastState = payload.state || '';
    status.lastTs = payload.ts || Date.now();
    status.count += 1;
  });
}

chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (!msg || typeof msg !== 'object') return;

  // 内容脚本上报的真实事件
  if (msg.type === 'atoll-event') {
    forward(msg);
    sendResponse({ ok: true });
    return;
  }

  // 选项页查询连接状态
  if (msg.type === 'atoll-status') {
    sendResponse({ ok: true, status });
    return;
  }

  // 选项页手动测试：构造一条合成事件走同一条转发链路，便于排查宿主注册问题
  if (msg.type === 'atoll-test') {
    forward({
      type: 'atoll-event',
      app: msg.app || '测试站点',
      site: msg.site || 'test',
      session_id: 'test:manual',
      state: msg.state || 'run',
      title: msg.title || '手动测试事件',
      ts: Date.now(),
    });
    sendResponse({ ok: true });
    return;
  }
});
