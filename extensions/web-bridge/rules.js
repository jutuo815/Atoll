// Atoll Web Bridge · 站点规则表（只读配置，本身不含任何采集/上报逻辑）
//
// 每个站点声明：
//   id       稳定标识，上报给本机宿主后作为会话分组键
//   label    岛内显示名
//   origins  匹配的站点前缀（content_scripts 已按域名注入，这里用于兜底判断）
//   stop     「停止生成」按钮的候选 CSS 选择器（按顺序命中其一即可）
//   busy     标注「生成中」的 aria 状态选择器
//   title    对话标题的候选 CSS 选择器（按顺序命中其一即可）
//
// 为什么规则保持极简：各站点 DOM 会改版，这里只认「停止按钮是否在、aria-busy 是否在」，
// 不解析样式/文案/消息正文，避免页面改版后误报；规则表集中在一处便于后续维护。

const ATOLL_RULES = [
  {
    id: 'doubao',
    label: '豆包',
    origins: ['https://www.doubao.com/'],
    stop: [
      'button[aria-label="停止生成"]',
      'button[aria-label="停止输出"]',
      'button[data-testid="stop-generate"]',
      '.stop-generate-button',
    ],
    busy: ['[aria-busy="true"]'],
    title: [
      '.chat-history-item.active .title',
      '.chat-history-item.active',
      'aside .conversation-item.active',
    ],
  },
  {
    id: 'gemini',
    label: 'Gemini',
    origins: ['https://gemini.google.com/', 'https://aistudio.google.com/'],
    stop: [
      'button[aria-label="停止生成"]',
      'button[aria-label="Stop generating"]',
      '.stop-response-button',
    ],
    busy: ['[aria-busy="true"]'],
    title: ['conversation-header .title', '.conversation-header'],
  },
  {
    id: 'chatgpt',
    label: 'ChatGPT',
    origins: ['https://chatgpt.com/', 'https://chat.openai.com/'],
    stop: [
      'button[aria-label="停止生成"]',
      'button[aria-label="Stop generating"]',
      '[data-testid="stop-generate-button"]',
    ],
    busy: ['[aria-busy="true"]'],
    title: [
      '[data-testid="history-item"].active .truncate',
      '[data-testid="history-item"].active',
      'nav [aria-current="page"]',
    ],
  },
  {
    id: 'kimi',
    label: 'Kimi',
    origins: ['https://kimi.moonshot.cn/'],
    stop: [
      'button[aria-label="停止生成"]',
      'button[aria-label="停止输出"]',
      '.stop-btn',
    ],
    busy: ['[aria-busy="true"]'],
    title: ['.history-item.active', 'aside .session-item.active'],
  },
  {
    id: 'yuanbao',
    label: '腾讯元宝',
    origins: ['https://yuanbao.tencent.com/'],
    stop: [
      'button[aria-label="停止生成"]',
      '.stop-generate',
      '.stop-btn',
    ],
    busy: ['[aria-busy="true"]'],
    title: ['.conversation-item.active', '.chat-list-item.active'],
  },
  {
    id: 'deepseek',
    label: 'DeepSeek',
    origins: ['https://chat.deepseek.com/', 'https://www.deepseek.com/'],
    stop: [
      'button[aria-label="停止生成"]',
      '.stop-btn',
      '[data-testid="stop-button"]',
    ],
    busy: ['[aria-busy="true"]'],
    title: ['[data-testid="conversation-item"].active', '.chat-item.active'],
  },
  {
    id: 'claude',
    label: 'Claude',
    origins: ['https://claude.ai/'],
    stop: [
      'button[aria-label="停止生成"]',
      'button[aria-label="Stop generating"]',
      '[data-testid="stop-generation"]',
    ],
    busy: ['[aria-busy="true"]'],
    title: [
      '[data-testid="conversation-item"].active',
      'nav [aria-current="page"]',
    ],
  },
];

// 按当前 URL 找到命中的规则；未命中返回 null。
function atollMatchSite(url) {
  if (!url) return null;
  return (
    ATOLL_RULES.find((r) => r.origins.some((o) => url.startsWith(o))) || null
  );
}

// 兼容 Node（单测 / 静态检查）；浏览器内容脚本里挂到全局。
if (typeof module !== 'undefined' && module.exports) {
  module.exports = { ATOLL_RULES, atollMatchSite };
}
