/* 预览页的假桥 + 假快照（只在 preview.html / preview-prefs.html 里用）
 *
 * 形状必须和 Rust 侧一致（Snapshot / CatalogItem / 各模块 data），
 * 这样预览出来的东西就是真界面，不是另画一版。
 */
(function () {
  const q = new URLSearchParams(location.search);
  const theme = q.get("theme") === "porcelain" ? "porcelain" : "ink";
  const dockedFlag = q.get("docked") === "0" ? 0 : 1;

  const nowMs = (() => {
    const d = new Date();
    return d.getHours() * 3600000 + d.getMinutes() * 60000;
  })();
  const now = Date.now();

  /* 2026 年 12 月：1 号周二，今天 22 号（周一起始，第一格是 11/30 周一） */
  const cells = [];
  cells.push({ n: 30, out: true }); // 11/30
  for (let d = 1; d <= 31; d++) {
    const c = { n: d, out: false, today: d === 22 };
    if (d === 26) {
      c.mark = "休";
      c.tag = "示例假日";
    } else if (d === 27) {
      c.mark = "班";
      c.tag = "示例补班";
    }
    cells.push(c);
  }
  for (let n = 1; cells.length % 7 !== 0; n++) cells.push({ n, out: true });

  const wxHours = Array.from({ length: 6 }, (_, i) => ({
    t: (new Date().getHours() + i) % 24,
    temp: -7 - i,
    icon: ["cloud", "cloud", "rain1", "snow", "sunCloud", "sun"][i],
    prob: [10, 20, 60, 75, 30, 5][i],
  }));

  const wxDays = [
    { date: "2026-12-22", wd: "周二", today: true, tmin: -9, tmax: -3, icon: "cloud", prob: 20, mm: 0 },
    { date: "2026-12-23", wd: "周三", tmin: -12, tmax: -5, icon: "snow", prob: 80, mm: 3.4 },
    { date: "2026-12-24", wd: "周四", tmin: -16, tmax: -8, icon: "sun", prob: 0, mm: 0 },
    { date: "2026-12-25", wd: "周五", tmin: -14, tmax: -6, icon: "sunCloud", prob: 10, mm: 0 },
    { date: "2026-12-26", wd: "周六", tmin: -11, tmax: -4, icon: "cloud", prob: 25, mm: 0 },
    { date: "2026-12-27", wd: "周日", tmin: -13, tmax: -7, icon: "rain2", prob: 55, mm: 1.8 },
    { date: "2026-12-28", wd: "周一", tmin: -15, tmax: -9, icon: "snow", prob: 60, mm: 2.2 },
  ];

  const thumbSvg = (label, hue) =>
    "data:image/svg+xml;charset=utf-8," +
    encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" width="320" height="200"><rect width="320" height="200" fill="hsl(${hue} 18% 22%)"/><rect x="18" y="18" width="284" height="28" rx="8" fill="hsl(${hue} 40% 60%)" opacity=".55"/><rect x="18" y="64" width="200" height="12" rx="6" fill="#fff" opacity=".35"/><rect x="18" y="90" width="250" height="12" rx="6" fill="#fff" opacity=".22"/><text x="18" y="160" font-family="Segoe UI, Microsoft YaHei" font-size="22" fill="#fff" opacity=".8">${label}</text></svg>`
    );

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
        offset: 0,
        today: 22,
        weekday: 1,
        weekday_text: "二",
        month_days: 31,
        month_rest: 8,
        month_work: 2,
        cells,
        holiday: { name: "元旦", date: "2027-01-01", len: 3, days: 10 },
        next_work: { date: "2026-12-27", weekday: "周日", days: 5 },
        note: "农历 / 节气 / 法定调休还没接数据源，现在只算公历",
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
          { app: "豆包", self: true, state: "", activity: "在陪你（本机助手）", when: "", running: true, icon: null },
          {
            app: "Antigravity",
            letter: "A",
            state: "wait",
            activity: "等你点头",
            need_text: "等你确认是否删除旧分支",
            need_id: "need-1",
            needs_action: true,
            when: "2 分钟前",
            running: true,
            window: "Antigravity — workspace",
            icon: null,
          },
          { app: "OpenCode", letter: "O", state: "run", activity: "正在跑 · 改登录页", when: "刚刚", running: true, icon: null },
          { app: "Trae", letter: "T", state: "err", activity: "上次运行异常退出", when: "3 分钟前", running: true, icon: null },
          { app: "Muse", letter: "M", state: "", activity: "做完了 · 星芽宣传片", when: "1 小时前", running: true, icon: null },
          { app: "Figma", letter: "F", state: "", activity: "没在运行", when: "", running: false, icon: null },
        ],
        headline: { app: "Antigravity", letter: "A", state: "wait", text: "Antigravity 等你点头" },
        hidden: 2,
        source: "未接数据源（预览）",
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
        file: "quota.json",
        rows: [
          { name: "Gemini 组", pct: 32, note: "58.3 / 3.85k · 12/31 重置", level: "" },
          { name: "Claude 组", pct: 8, note: "8% · 3 小时后重置", level: "bad" },
          { name: "Flow 积分", pct: 64, note: "1,050 · 12/26 重置", level: "" },
          { name: "Copilot", pct: 22, note: "22% · 明天 09:00 重置", level: "warn" },
          { name: "Colab 单位", pct: 48, note: "192 · 核查于 12/20", level: "off" },
        ],
        source: "未接数据源（预览）",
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
        code: "snow",
        wmo: 73,
        desc: "小雪",
        temp_c: -7,
        feels_c: -12,
        wind: 3.4,
        tmin: -9,
        tmax: -3,
        place: "塔城",
        hours: wxHours,
        days: wxDays,
        warn: [{ level: "blue", name: "道路结冰蓝色预警", why: "路面湿滑，出行注意安全" }],
        rain: { start_h: 1, len_h: 3, level: 2, level_text: "小雪", peak_mm: 3.1, snow: true },
        source: "Open-Meteo",
      },
    },
    {
      id: "search",
      status: "ok",
      seq: 6,
      took_ms: 4,
      error: null,
      updated_at: nowMs,
      data: {
        building: false,
        total: 182345,
        took: 6,
        dirs: 1840,
        drives: [
          { drive: "C:", files: 162000, mb: 42 },
          { drive: "D:", files: 20345, mb: 6 },
        ],
        recent: [
          { name: "Atoll-UI与交互大改方案.md", dir: "C:\\Users\\Admin\\Desktop", ago: 120000 },
          { name: "main.rs", dir: "C:\\WorkXingYao\\Atoll\\src-tauri\\src", ago: 1800000 },
          { name: "季度复盘-终稿-v3.pptx", dir: "D:\\工作\\汇报\\2026", ago: 86000000 },
        ],
        note: "只索引名称与路径，不读文件内容",
        skip_list: ["node_modules", "target", ".git"],
      },
    },
    {
      id: "tray",
      status: "ok",
      seq: 9,
      took_ms: 1,
      error: null,
      updated_at: nowMs,
      data: {
        items: [
          {
            seq: 12,
            kind: "text",
            chars: 42,
            preview: "把 Atoll 的壳层改成统一外壳 + 抽屉，鼠标指哪看哪",
            copyable: true,
            at: now - 20000,
          },
          {
            seq: 11,
            kind: "text",
            chars: 18,
            preview: "http://127.0.0.1:3425/v1",
            copyable: true,
            at: now - 300000,
          },
          {
            seq: 10,
            kind: "files",
            preview: "季度复盘-终稿-v3.pptx 等 2 个文件",
            copyable: false,
            at: now - 3600000,
          },
          {
            seq: 9,
            kind: "image",
            preview: "截图 1920 × 1080",
            copyable: false,
            at: now - 7200000,
          },
        ],
        note: "只在内存里留最近 8 条，不落盘",
      },
    },
    {
      id: "clip",
      status: "ok",
      seq: 5,
      took_ms: 2,
      error: null,
      updated_at: nowMs,
      data: {
        shots: [
          { name: "shot-2026-12-22-101501.png", w: 960, h: 600, bytes: 182344, at_ms: now - 120000 },
          { name: "shot-2026-12-22-093012.png", w: 1280, h: 800, bytes: 346112, at_ms: now - 3600000 },
          { name: "shot-2026-12-21-221145.png", w: 1680, h: 1050, bytes: 540672, at_ms: now - 86000000 },
        ],
        hotkey: "Alt+`",
        total: 3,
        can_translate: true,
        to: "中文",
        channel: "Magpie 网关",
        dir: "C:\\Users\\Admin\\Pictures\\Atoll",
      },
    },
  ];

  const cfg = {
    theme,
    bar: { left: [], right: ["calendar", "weather", "quota", "tray"] },
    window: { cx: null, cy: 0 },
    weather: { lat: 46.75, lon: 82.98, place: "塔城" },
    modules: {},
    privacy: true,
    agents: { hidden: ["旧版终端"], order: [] },
    clip: {
      route: "magpie",
      gw_base: "http://127.0.0.1:3425/v1",
      gw_model: "gpt-5-mini",
      zen_key: "",
      zen_model: "gpt-5-mini",
      hotkey: "Alt+`",
    },
    search: { hotkey: "Alt+S" },
  };
  snaps.push({ id: "prefs", status: "ok", seq: 5, took_ms: 0, error: null, updated_at: nowMs, data: cfg });

  const titles = {
    calendar: "万年历",
    agents: "Agent 状态",
    quota: "额度",
    weather: "天气",
    search: "本地搜索",
    tray: "剪贴板中转站",
    clip: "截图",
    prefs: "设置",
  };

  const catalog = snaps.map((s) => ({
    id: s.id,
    title: titles[s.id] || s.id,
    enabled: true,
    status: s.status,
    interval_ms: 15000,
    cost: { threads: 1, handles: 0, watchers: 0 },
    threads_live: 1,
  }));

  const thumbData = {
    "shot-2026-12-22-101501.png": thumbSvg("Atoll 截图 1", 210),
    "shot-2026-12-22-093012.png": thumbSvg("Atoll 截图 2", 150),
    "shot-2026-12-21-221145.png": thumbSvg("Atoll 截图 3", 30),
  };

  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        if (cmd === "snapshot_all") return { modules: snaps, catalog };
        if (cmd === "get_config") return cfg;
        if (cmd === "save_config") return null;
        if (cmd === "cursor_inside") return false;
        if (cmd === "atoll_rect") return [0, 0, 480, 435, dockedFlag];
        if (cmd === "module_catalog") return catalog;
        if (cmd === "config_path") return "C:\\Users\\Admin\\AppData\\Roaming\\atoll\\config.json";
        if (cmd === "clip_thumb") return thumbData[args && args.name] || thumbSvg("截图", 200);
        if (cmd === "tr_routes")
          return {
            items: [
              { id: "gpt-5-mini", name: "GPT-5 mini" },
              { id: "gpt-5", name: "GPT-5" },
              { id: "claude-sonnet-4.5", name: "Claude Sonnet 4.5" },
              { id: "gemini-3-flash", name: "Gemini 3 Flash" },
            ],
            current: "gpt-5-mini",
            note: "",
          };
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