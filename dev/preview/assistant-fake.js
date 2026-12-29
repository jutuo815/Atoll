/* 环礁助手预览假桥（只在 dev/preview 里用，不随生产分发）
 *
 * 给独立窗 / 抽屉面板喂固定数据，界面走的是 ui/ 里同一套 css/js。
 * 参数：?theme=ink|porcelain|aurora  ?lang=zh|en  ?empty=1（对话空态）  ?model=off（未配置模型）
 *      ?seed=__CLIP__|文本（独立窗种子）
 */
(function () {
  const q = new URLSearchParams(location.search);
  const theme = ["ink", "porcelain", "aurora"].includes(q.get("theme")) ? q.get("theme") : "ink";
  const lang = q.get("lang") || "zh";
  const now = Date.now();
  const H = 3600000;

  const state = {
    api_ready: q.get("model") !== "off",
    todos: [
      { id: 1, title: "交周报", done: false, due_at: now - 3 * H, due_label: "今天 10:00", created_at: now - 30 * H },
      { id: 2, title: "18:30 评审会", done: false, due_at: now + 2 * H, due_label: "18:30", created_at: now - 20 * H },
      { id: 3, title: "喝水", done: false, due_at: now + 40 * 60000, due_label: "10分钟后", created_at: now - 2 * H },
      { id: 4, title: "订周五团建餐厅", done: false, due_at: now + 72 * H, due_label: "周五 10:00", created_at: now - 5 * H },
      { id: 5, title: "整理季度素材库", done: false, due_at: null, due_label: "", created_at: now - 8 * H },
      { id: 6, title: "回复设计评审意见", done: true, due_at: now - 26 * H, due_label: "昨天 16:00", created_at: now - 40 * H },
    ],
    memories: [
      { id: 11, content: "习惯用中文交流，回答尽量简短", category: "preference", created_at: now - 100 * H },
      { id: 12, content: "每周三下午有例会", category: "fact", created_at: now - 60 * H },
      { id: 13, content: "下午三点要喝水", category: "habit", created_at: now - 20 * H },
    ],
    messages: q.get("empty")
      ? []
      : [
          { id: 21, role: "user", content: "今天有什么安排？", created_at: now - 12 * 60000 },
          {
            id: 22,
            role: "assistant",
            content:
              "今天还有 5 项待办：\n· 10:00 交周报（已逾期）\n· 18:30 评审会\n· 10分钟后 喝水\n\n要我先把周报提醒延到下午吗？",
            created_at: now - 11 * 60000,
          },
          { id: 23, role: "user", content: "把周报延到 15:00", created_at: now - 5 * 60000 },
          { id: 24, role: "assistant", content: "好，已把「交周报」改到今天 15:00，到点我会提醒你。", created_at: now - 4 * 60000 },
        ],
  };

  const cfg = {
    theme,
    ui: { lang },
    hotkeys: { assistant: "Ctrl+Alt+A" },
    bar: { left: [], right: ["assistant"] },
    window: { edge: "top", anchor: 0.5, monitor: null },
    modules: {},
    assistant: { voice_remind: true },
  };

  async function invoke(cmd, args) {
    if (cmd === "get_config") return JSON.parse(JSON.stringify(cfg));
    if (cmd === "assistant_state") return JSON.parse(JSON.stringify(state));
    if (cmd === "assistant_seed") return q.get("seed") || "";
    if (cmd === "assistant_chat") {
      await new Promise((r) => setTimeout(r, 600));
      state.messages.push({ id: Date.now(), role: "assistant", content: "收到。", created_at: Date.now() });
      return { state: JSON.parse(JSON.stringify(state)) };
    }
    if (cmd === "assistant_open") {
      window.__lastOpen = args;
      return null;
    }
    if (cmd === "dbg_log") {
      console.log(args && args.msg);
      return null;
    }
    return null;
  }

  window.__AST_FAKE__ = { state, cfg, invoke };
  window.__TAURI__ = { core: { invoke }, event: { listen: async () => () => {} } };
})();
