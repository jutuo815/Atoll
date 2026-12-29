/* 设置窗 · 共享桥（prefs 拆分产物）
 *
 * prefs.js 原单闭包；拆成 bridge / pages-* / control / actions-* 后，跨文件共享的
 * DOM 引用、可变状态、配置访问器、小控件生成器与搜索索引都挂在 I.__prefs 上。
 * window.Atoll 对外契约不变。
 */
(function (I) {
  const B = (I.__prefs = I.__prefs || {});

  B.refs = {
    root: I.el("pwRoot"),
    nav: I.el("pwNav"),
    search: I.el("prefsSearch"),
  };

  /* ── 信息架构：3 分组 15 页 ───────────────────────────────────────
   * module 字段：模块页仅在对应模块启用时出现在侧栏；无 module 的页常驻。 */
  B.NAV_GROUPS = [
    {
      id: "interact",
      key: "g.group.interact",
      pages: [
        { id: "general", key: "g.general", icon: "sliders" },
        { id: "dock", key: "g.dock", icon: "layout" },
        { id: "appearance", key: "g.appearance", icon: "palette" },
      ],
    },
    {
      id: "modules",
      key: "g.group.modules",
      pages: [
        { id: "modules", key: "g.modules", icon: "grid" },
        { id: "assistant", key: "g.assistant", icon: "sparkle", module: "assistant" },
        { id: "agents", key: "g.agents", icon: "cpu", module: "agents" },
        { id: "quota", key: "g.quota", icon: "wallet", module: "quota" },
        { id: "weather", key: "g.weather", icon: "weather", module: "weather" },
        { id: "calendar", key: "g.calendar", icon: "clock", module: "calendar" },
        { id: "clipboard", key: "g.clipboard", icon: "tray", module: "clipboard" },
        { id: "search", key: "g.search", icon: "search", module: "search" },
        { id: "clip", key: "g.clip", icon: "clip", module: "clip" },
      ],
    },
    {
      id: "system",
      key: "g.group.system",
      pages: [
        { id: "hotkeys", key: "g.hotkeys", icon: "keyboard" },
        { id: "network", key: "g.network", icon: "feed" },
        { id: "data", key: "g.data", icon: "gear" },
        { id: "about", key: "g.about", icon: "info" },
      ],
    },
  ];

  /* 模块 id → 设置页 id */
  B.PAGE_BY_MODULE = {
    assistant: "assistant",
    agents: "agents",
    quota: "quota",
    weather: "weather",
    calendar: "calendar",
    clipboard: "clipboard",
    search: "search",
    clip: "clip",
  };

  /* 扁平页表（兼容旧调用 / 路由校验） */
  B.PAGES = B.NAV_GROUPS.flatMap((g) => g.pages);

  const PAGE_IDS = new Set(B.PAGES.map((p) => p.id));
  B.isKnownPage = (id) => PAGE_IDS.has(id);

  /* 可变状态（原闭包内的 let） */
  B.state = {
    page: "general",
    catalog: [],
    cfgPath: "",
    appVersion: "",
    keyStatus: { exists: false, path: "" },
    trRoutes: { items: [], current: "" },
    searchState: { q: "", items: [], busy: false, err: "" },
    testState: { busy: false, ok: null, text: "" },
    wxQuota: { date: "", count: 0, limit: 1000, soft_limit: 850, hard_limit: 980, mode: "normal" },
    quotaProviders: { loading: false, error: "", agents: [] },
    agentHooks: { loading: false, error: "", port: 17850, listening: false, added: [], discovered: [] },
    agentAdapters: {
      running: [],
      formOpen: false,
      advOpen: false,
      testMsg: "",
      registry: [],
      diagOpen: {},
      diagCache: {},
      timers: {},
      uia: { idle: null, busy: null, suggestion: null, msg: "" },
      form: {
        id: "",
        app: "",
        process: "",
        aliases: "",
        busy: "停止,停止生成,停止回答,Stop,取消生成",
        wait: "继续生成,确认,允许",
        watch: "",
        brand_color: "",
        icon_path: "",
        icon_data_url: "",
        exe: "",
        package_family: "",
        uwp_host: false,
        notes: "",
        busy_match: "",
        wait_match: "",
        busy_ids: "",
        wait_ids: "",
        control_types: "",
        region: "bottom",
        wake_chromium: false,
        uwp_corewindow: false,
        busy_when_disabled: false,
        scan_limit: 400,
        io_enabled: false,
        io_include_child: true,
        io_min_bytes: 256,
        io_max_bytes: 600000,
        io_min_ops: 4,
        io_enter_secs: 2,
        io_exit_secs: 3,
        title_busy: "",
        title_wait: "",
      },
    },
    updateState: { busy: false, text: "", ok: null, res: null },
    lastSaveAt: 0,
    /* 新增：显示器列表 / 数据路径 / 搜索 / 两步确认 / 录制态 / 索引缓存 */
    monitors: [],
    dataPaths: {},
    searchQuery: "",
    confirmAct: null,
    recording: null,
    searchIndex: [],
    hotkeyDraft: {},
    searchIndexStatus: null,
    quotaExportPath: "",
    logsPreview: "",
    hotkeys: { items: [] },
  };

  B.DEF_STASH = {
    hotkey: "Ctrl+Alt+V",
    auto_capture: true,
    max_items: 200,
    max_days: 30,
    blacklist: [],
  };

  const f = (B.f = B.f || {});

  /* 语言 / 转义 / 文案 */
  f.t = (k) => I.t(k);
  f.esc = I.esc;
  f.isEn = () => (I.i18n && I.i18n.lang() === "en") || document.documentElement.lang === "en";
  f.toast = (m) => (I.toast ? I.toast(m) : I.log(m));
  f.savedMsg = () => (f.isEn() ? "Saved" : "已保存");

  /* 配置访问器 */
  f.cfg = () => I.cfg.get();
  f.ui = () => f.cfg().ui || {};
  f.ap = () => f.cfg().appearance || {};
  f.wx = () => f.cfg().weather || {};
  f.qw = () => (f.cfg().weather && f.cfg().weather.qweather) || {};
  f.clips = () => f.cfg().clip || {};
  f.searchs = () => f.cfg().search || {};
  f.stashc = () => f.cfg().stash || {};
  f.barCfg = () => f.cfg().bar || { left: [], right: [] };
  f.agentsCfg = () => f.cfg().agents || {};
  f.quotaCfg = () => f.cfg().quota || {};
  f.calCfg = () => f.cfg().calendar || {};
  f.assistantCfg = () => f.cfg().assistant || {};
  f.hotkeysCfg = () => f.cfg().hotkeys || {};
  f.updatesCfg = () => f.cfg().updates || {};

  f.isEnabled = (id) => {
    const m = (f.cfg().modules || {})[id];
    if (m !== undefined) return !!m;
    const c = B.state.catalog.find((x) => x.id === id);
    return !!(c && c.enabled);
  };

  /** 模块页是否应在侧栏出现 */
  f.pageVisible = (page) => {
    const spec = B.PAGES.find((p) => p.id === page);
    if (!spec || !spec.module) return true;
    return f.isEnabled(spec.module);
  };

  f.readVal = (id) => {
    const el = document.getElementById(id);
    return el ? String(el.value || "").trim() : "";
  };

  /* ── 两步确认：危险动作首点只记录，3 秒内再点同一动作才放行 ── */
  f.DANGEROUS = new Set([
    "stash-clear",
    "shots-clear",
    "search-rebuild",
    "quota-cache-clear",
    "config-import",
    "config-restore",
    "config-reset-all",
    "page-defaults",
    "hotkeys-reset",
  ]);

  f.isDangerous = (name) => f.DANGEROUS.has(name);

  /** 放行返回 true；否则记录首次点击并返回 false，调用方只 toast 提示 */
  f.confirmGate = (name) => {
    const c = B.state.confirmAct;
    if (c && c.act === name && Date.now() - c.ts < 3000) {
      B.state.confirmAct = null;
      return true;
    }
    B.state.confirmAct = { act: name, ts: Date.now() };
    return false;
  };

  /* ── 搜索索引 ─────────────────────────────────────────────── */
  /** 渲染期由行渲染器登记：{page, key, title, desc, kw} */
  f.indexRow = (page, meta) => {
    const m = meta || {};
    B.state.searchIndex.push({
      page: page || B.state.page,
      key: String(m.k || ""),
      title: String(m.title || ""),
      desc: String(m.desc || ""),
      kw: String(m.kw || ""),
    });
  };

  f.searchIndex = () => B.state.searchIndex.slice();

  const norm = (s) => String(s || "").toLowerCase().trim();

  /** 纯函数：按中英文子串命中一条索引 */
  f.rowMatches = (row, q) => {
    const hay = [row.title, row.desc, row.key, row.kw].map(norm).join(" ");
    return norm(q).split(/\s+/).filter(Boolean).every((w) => hay.includes(w));
  };

  /** 返回 {page, rows}：有命中的页及其命中行；空查询返回全部页 */
  f.searchSettings = (q) => {
    const query = String(q || "").trim();
    const byPage = new Map();
    for (const row of B.state.searchIndex) {
      if (!query || f.rowMatches(row, query)) {
        if (!byPage.has(row.page)) byPage.set(row.page, []);
        byPage.get(row.page).push(row);
      }
    }
    return [...byPage.entries()].map(([page, rows]) => ({ page, rows }));
  };

  /* ── 热键：纯函数（可单测） ────────────────────────────────── */
  const MOD_ORDER = ["ctrl", "alt", "shift", "meta"];
  const MOD_LABEL = { ctrl: "Ctrl", alt: "Alt", shift: "Shift", meta: "Meta" };

  /** 把键盘事件格式化为 "Ctrl+Alt+P" / "F8" 等组合键写法 */
  f.formatHotkeyEvent = (e) => {
    if (!e) return "";
    const mods = [];
    if (e.ctrlKey) mods.push("ctrl");
    if (e.altKey) mods.push("alt");
    if (e.shiftKey) mods.push("shift");
    if (e.metaKey) mods.push("meta");
    let main = String(e.key || "").trim();
    if (main === " " || main === "Spacebar") main = "Space";
    else if (main.length === 1) main = main.toUpperCase();
    const parts = MOD_ORDER.filter((m) => mods.includes(m)).map((m) => MOD_LABEL[m]);
    if (main) parts.push(main);
    return parts.join("+");
  };

  /** 校验：至少一个主键；修饰键可选（功能键 F1–F12 可独立成键） */
  f.validHotkey = (s) => {
    const parts = String(s || "")
      .toLowerCase()
      .split("+")
      .map((x) => x.trim())
      .filter(Boolean);
    if (parts.length < 1) return false;
    const mods = ["alt", "ctrl", "control", "shift", "win", "super", "meta"];
    let main = 0;
    let hasMod = false;
    for (const p of parts) {
      if (mods.includes(p)) {
        hasMod = true;
        continue;
      }
      const ok =
        /^[a-z0-9]$/.test(p) ||
        /^f([1-9]|1[0-2])$/.test(p) ||
        ["`", "·", "backquote", "oem_3", ".", "period", ",", "comma", "space", "spacebar", "tab", "enter", "return"].includes(p);
      if (!ok) return false;
      main++;
    }
    if (main !== 1) return false;
    const mainKey = parts.find((p) => !mods.includes(p));
    return hasMod || /^f([1-9]|1[0-2])$/.test(mainKey || "");
  };

  /* ── 小控件生成器 ─────────────────────────────────────────── */
  f.seg = (act, cur, opts) =>
    `<div class="seg-ctl" role="group">${opts
      .map((o) => {
        const isOn = String(o.v) === String(cur);
        return `<button type="button" class="seg-btn${isOn ? " on" : ""}" data-act="${act}" data-val="${f.esc(
          String(o.v)
        )}" aria-pressed="${isOn ? "true" : "false"}">${f.esc(o.label)}</button>`;
      })
      .join("")}</div>`;

  f.sw = (act, on, extra) =>
    `<button type="button" role="switch" class="sw${on ? " on" : ""}" data-act="${act}" ${extra || ""} aria-checked="${
      on ? "true" : "false"
    }"><i></i></button>`;

  f.chip = (label, attrs, on) =>
    `<button type="button" class="chip${on ? " on" : ""}" ${attrs || ""}${on ? ' aria-pressed="true"' : ""}>${f.esc(
      label
    )}</button>`;

  /** 通用设置行：简洁单行标题（desc 仅保留到搜索索引，不占视觉版面） */
  f.row = (label, desc, control, meta) => {
    const m = meta || {};
    const descText = desc || "";
    const title = label || "";
    f.indexRow(B.state.page, { k: m.k, title, desc: descText, kw: m.kw });
    return `<div class="set-row" data-set-key="${f.esc(m.k || title)}" data-set-title="${f.esc(title)}" data-set-desc="${f.esc(
      descText
    )}" data-set-keywords="${f.esc(m.kw || "")}">
      <div class="set-l"><b>${f.esc(title)}</b></div>
      ${control || ""}
    </div>`;
  };

  /** 自定义行：meta 在前，控件 HTML 自行组织（desc 仅保留到搜索索引） */
  f.ctlRow = (meta, label, desc, controlHtml) => {
    const m = meta || {};
    const descText = desc || "";
    const title = label || "";
    f.indexRow(B.state.page, { k: m.k, title, desc: descText, kw: m.kw });
    return `<div class="set-ctl-row" data-set-key="${f.esc(m.k || title)}" data-set-title="${f.esc(title)}" data-set-desc="${f.esc(
      descText
    )}" data-set-keywords="${f.esc(m.kw || "")}">
      <div class="set-l"><b>${f.esc(title)}</b></div>
      ${controlHtml || ""}
    </div>`;
  };

  f.text = (id, val, placeholder, extra) =>
    `<input class="set-in grow" id="${f.esc(id)}" value="${f.esc(val || "")}" placeholder="${f.esc(placeholder || "")}" ${extra || ""} />`;

  f.num = (id, val, min, max, step, extra) =>
    `<input class="set-in num" id="${f.esc(id)}" type="number" min="${min}" max="${max}" step="${step}" value="${f.esc(
      String(val ?? "")
    )}" ${extra || ""} />`;

  f.select = (id, options, val, extra) =>
    `<select class="set-sel" id="${f.esc(id)}" ${extra || ""}>${options
      .map((o) => `<option value="${f.esc(String(o.v))}" ${String(o.v) === String(val) ? "selected" : ""}>${f.esc(o.label)}</option>`)
      .join("")}</select>`;

  f.check = (id, checked, label, extra) =>
    `<label class="set-check"><input type="checkbox" id="${f.esc(id)}" ${checked ? "checked" : ""} ${extra || ""} /> ${f.esc(label)}</label>`;

  f.PRESET_FONTS = ["system", "harmony", "sourcehan", "yahei", "mono"];

  /* 顶层直调别名（node 测试 / 外部脚本可直接 B.searchSettings(q)） */
  B.searchSettings = f.searchSettings;
  B.searchIndex = f.searchIndex;
  B.rowMatches = f.rowMatches;
  B.formatHotkeyEvent = f.formatHotkeyEvent;
  B.validHotkey = f.validHotkey;

  f.savePatch = async (patch) => {
    B.state.lastSaveAt = Date.now();
    await I.cfg.save(patch);
    B.state.lastSaveAt = Date.now();
  };

  /* 数据加载 */
  f.loadWxQuota = async () => {
    try {
      B.state.wxQuota = (await I.invoke("weather_quota")) || B.state.wxQuota;
    } catch (e) {
      I.log(`读取天气调用计数失败：${e}`);
    }
  };

  f.loadQuotaProviders = async () => {
    B.state.quotaProviders.loading = true;
    B.state.quotaProviders.error = "";
    try {
      const r = await I.invoke("quota_providers");
      B.state.quotaProviders.agents = Array.isArray(r && r.agents) ? r.agents : [];
      B.state.quotaProviders.relay_base = (r && r.relay_base) || "";
      B.state.quotaProviders.proxy = (r && r.proxy) || "";
    } catch (e) {
      B.state.quotaProviders.agents = [];
      B.state.quotaProviders.error = String(e && e.message ? e.message : e);
    }
    B.state.quotaProviders.loading = false;
  };

  f.loadAgentRegistry = async () => {
    const A = B.state.agentAdapters;
    try {
      const rows = await I.invoke("agent_registry_list");
      A.registry = Array.isArray(rows) ? rows : [];
    } catch (_) {
      try {
        const rows = await I.invoke("agent_adapters_list");
        A.registry = Array.isArray(rows)
          ? rows.map((r) => ({ spec: r.spec || r, file_path: "", builtin: false }))
          : [];
      } catch (_) {
        A.registry = [];
      }
    }
  };

  f.loadAgentHooks = async () => {
    B.state.agentHooks.loading = true;
    B.state.agentHooks.error = "";
    try {
      const r = await I.invoke("agent_manage_state");
      B.state.agentHooks.port = (r && r.port) || 17850;
      B.state.agentHooks.listening = !!(r && r.listening);
      B.state.agentHooks.added = Array.isArray(r && r.added) ? r.added : [];
      B.state.agentHooks.discovered = Array.isArray(r && r.discovered) ? r.discovered : [];
    } catch (e) {
      B.state.agentHooks.error = String(e && e.message ? e.message : e);
    }
    await f.loadAgentRegistry();
    try {
      B.state.agentAdapters.running = (await I.invoke("agent_running_apps")) || [];
    } catch (_) {}
    B.state.agentHooks.loading = false;
  };

  /** 注册表行的归一 key（与后端 get(app_or_id) 忽略大小写口径一致） */
  f.agentKey = (appOrId) => String(appOrId || "").trim().toLowerCase();

  /** 拉取数据目录（data_paths）；失败用空对象兜底，页面不崩 */
  f.loadDataPaths = async () => {
    try {
      const r = await I.invoke("data_paths");
      B.state.dataPaths = (r && typeof r === "object" && !Array.isArray(r)) ? r : {};
    } catch (_) {
      B.state.dataPaths = {};
    }
  };

  f.loadMonitors = async () => {
    try {
      const r = await I.invoke("monitors_list");
      B.state.monitors = Array.isArray(r) ? r : [];
    } catch (_) {
      B.state.monitors = [];
    }
  };

  /* settings.js 可能要用到的极小 store 垫片（兼容保留） */
  I.store = I.store || {
    get: () => ({ id: "prefs", data: null, status: "ok" }),
    isEnabled: f.isEnabled,
    order: () => B.state.catalog.filter((c) => f.isEnabled(c.id)).map((c) => c.id),
    refresh: (id) => I.invoke("refresh_module", { id }).catch(() => {}),
    reloadCatalog: async () => {
      B.state.catalog = (await I.invoke("module_catalog")) || [];
      return B.state.catalog;
    },
    all: () => [],
  };
})(window.Atoll);
