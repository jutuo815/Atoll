/* 预览页的假桥 + 假快照（只在 preview.html 里用）
 *
 * 形状必须和 Rust 侧一致（Snapshot / CatalogItem / 各模块 data），
 * 这样预览出来的东西就是真界面，不是另画一版。
 */
(function () {
  const q = new URLSearchParams(location.search);
  const theme = q.get("theme") || "ink";

  const nowMs = (() => {
    const d = new Date();
    return d.getHours() * 3600000 + d.getMinutes() * 60000;
  })();

  /* 2026 年 12 月：1 号周二，31 天，今天 21 号 */
  const cells = [];
  for (let i = 30; i >= 1; i--) cells.push({ n: i, out: true }); // 11/30
  for (let d = 1; d <= 31; d++) cells.push({ n: d, out: false, today: d === 21 });
  for (let n = 1; cells.length % 7 !== 0; n++) cells.push({ n, out: true });

  const snaps = [
    {
      id: "calendar",
      status: "ok",
      seq: 12,
      took_ms: 1,
      error: null,
      updated_at: nowMs,
      data: {
        year: 2026,
        month: 12,
        today: 21,
        weekday: 0,
        weekday_text: "一",
        month_days: 31,
        cells,
        holiday: { name: "元旦", date: "2027-01-01", days: 11, source: "fixed" },
        lunar: null,
        solar_terms: null,
        note: "农历 / 节气 / 法定调休还没接数据源（§9.4），现在只算公历",
      },
    },
    {
      id: "agents",
      status: "ok",
      seq: 30,
      took_ms: 2,
      error: null,
      updated_at: nowMs,
      data: {
        stub: true,
        rows: [
          { app: "Antigravity", letter: "A", state: "wait", activity: "等你点头", when: "2 分钟前", icon: null },
          { app: "OpenCode", letter: "O", state: "run", activity: "正在跑 · 改登录页", when: "刚刚", icon: null },
          { app: "Muse", letter: "M", state: "", activity: "做完了 · 星芽宣传片", when: "1 小时前", icon: null },
        ],
        headline: { app: "Antigravity", letter: "A", state: "wait", text: "Antigravity 等你点头" },
        hidden: 2,
        source: "未接数据源（§11 第 6 步）",
      },
    },
    {
      id: "quota",
      status: "ok",
      seq: 8,
      took_ms: 3,
      error: null,
      updated_at: nowMs,
      data: {
        stub: true,
        rows: [
          { name: "Gemini 组", pct: 32, note: "剩 32% · 明天 09:00 重置", level: "" },
          { name: "Claude 组", pct: 8, note: "剩 8% · 3 小时后重置", level: "bad" },
          { name: "Flow 积分", pct: 64, note: "1,050 · 12/26 重置", level: "" },
          { name: "Colab 单位", pct: 48, note: "192 · 核查于 12/20", level: "off" },
        ],
        source: "未接数据源（§11 第 6 步）",
      },
    },
    {
      id: "weather",
      status: "ok",
      seq: 4,
      took_ms: 220,
      error: null,
      updated_at: nowMs,
      data: {
        code: "cloud",
        wmo: 3,
        desc: "阴",
        temp_c: -7,
        feels_c: -12,
        place: "塔城",
        source: "Open-Meteo",
      },
    },
  ];

  const todos = [
    ["search", "本地搜索", "全盘文件名索引还没建（只索引名称和路径，内容索引仍限常用目录）", "§11 第 7 步之后"],
    ["feed", "AI 动态", "还没接订阅源", "二期"],
    ["tray", "剪贴板中转站", "拖文件到长条即投放；敏感格式（密码管理器等）自动跳过", "二期"],
    ["clip", "截图", "框选、历史、OCR、翻译（走 OpenCode Zen 免费通道）", "二期"],
  ];
  for (const [id, , hint, step] of todos) {
    snaps.push({
      id,
      status: "todo",
      seq: 0,
      took_ms: 0,
      error: null,
      updated_at: nowMs,
      data: { hint, step },
    });
  }

  const cfg = {
    theme,
    bar: { left: [], right: ["calendar", "weather", "quota", "tray"] },
    window: { cx: null, cy: 0 },
    weather: { lat: 46.75, lon: 82.98, place: "塔城" },
    modules: {},
  };
  snaps.push({ id: "prefs", status: "ok", seq: 5, took_ms: 0, error: null, updated_at: nowMs, data: cfg });

  const titles = {
    calendar: "万年历",
    agents: "Agent 状态",
    quota: "额度",
    weather: "天气",
    search: "本地搜索",
    feed: "AI 动态",
    tray: "剪贴板中转站",
    clip: "截图",
    prefs: "设置",
  };

  const catalog = snaps.map((s, i) => ({
    id: s.id,
    title: titles[s.id] || s.id,
    enabled: true,
    status: s.status,
    interval_ms: 15000,
    cost: { threads: 1, handles: 0, watchers: 0 },
    threads_live: 1,
  }));

  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        if (cmd === "snapshot_all") return { modules: snaps, catalog };
        if (cmd === "get_config") return cfg;
        if (cmd === "save_config") return null;
        if (cmd === "cursor_inside") return false;
        if (cmd === "atoll_rect") return [0, 0, 480, 435];
        if (cmd === "module_catalog") return catalog;
        if (cmd === "dbg_log") {
          console.log(args && args.msg);
          return null;
        }
        return null;
      },
    },
    event: { listen: async () => () => {} },
  };
})();
