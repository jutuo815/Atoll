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

// 与 rules.js 保持一致：站点 id → 允许的页面来源前缀（兜底校验，防伪造 site 字段）。
const SITE_ORIGINS = {
  doubao: ['https://www.doubao.com/'],
  gemini: ['https://gemini.google.com/'],
  chatgpt: ['https://chatgpt.com/', 'https://chat.openai.com/'],
  kimi: ['https://kimi.moonshot.cn/'],
  yuanbao: ['https://yuanbao.tencent.com/'],
  deepseek: ['https://www.deepseek.com/'],
  claude: ['https://claude.ai/'],
};

// 校验内容脚本所在页面 URL 与上报声明的站点标识匹配。
function eventSiteMatches(tabUrl, site) {
  if (!tabUrl || typeof site !== 'string') return false;
  const origins = SITE_ORIGINS[site];
  if (!origins) return false;
  return origins.some((o) => tabUrl.startsWith(o));
}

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

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (!msg || typeof msg !== 'object') return;
  // 仅接受本扩展自身发出的消息，拒绝外部页面或其他扩展伪造。
  if (!sender || sender.id !== chrome.runtime.id) return;

  // 内容脚本上报的真实事件：校验来源页面与站点匹配，仅转发白名单字段。
  if (msg.type === 'atoll-event') {
    const tabUrl = sender.tab && sender.tab.url ? sender.tab.url : '';
    if (!eventSiteMatches(tabUrl, msg.site)) return;
    forward({
      type: 'atoll-event',
      app: msg.app,
      site: msg.site,
      session_id: msg.session_id,
      state: msg.state,
      title: msg.title,
      ts: msg.ts || Date.now(),
    });
    sendResponse({ ok: true });
    return;
  }

  // 选项页查询 / 手动测试：仅允许扩展自身页面（无 sender.tab）调用。
  if (msg.type === 'atoll-status' || msg.type === 'atoll-test') {
    if (sender.tab) return;
    if (msg.type === 'atoll-status') {
      sendResponse({ ok: true, status });
      return;
    }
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
