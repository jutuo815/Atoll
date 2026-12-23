/* 设置窗 · 共享桥（prefs 拆分产物）
 *
 * prefs.js 原单闭包；拆成 bridge / pages-a / pages-b / control 后，跨文件共享的
 * DOM 引用、可变状态、配置访问器、小控件生成器都挂在 I.__prefs 上。
 * window.Atoll 对外契约不变。
 */
(function (I) {
  const B = (I.__prefs = I.__prefs || {});

  B.refs = {
    root: I.el("pwRoot"),
    nav: I.el("pwNav"),
  };

  B.PAGES = [
    { id: "general", key: "g.general", icon: "sliders" },
    { id: "appearance", key: "g.appearance", icon: "palette" },
    { id: "dock", key: "g.dock", icon: "layout" },
    { id: "modules", key: "g.modules", icon: "grid" },
    { id: "weather", key: "g.weather", icon: "weather" },
    { id: "agents", key: "g.agents", icon: "cpu" },
    { id: "quota", key: "g.quota", icon: "wallet" },
    { id: "hotkeys", key: "g.hotkeys", icon: "keyboard" },
    { id: "about", key: "g.about", icon: "info" },
  ];

  /* 可变状态（原闭包内的 let） */
  B.state = {
    page: "general",
    catalog: [],
    cfgPath: "",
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
      /* 注册表（agent_registry_list）：用户真正落盘的 Agent，已添加列表的主数据源 */
      registry: [],
      /* 实时探测仪：key 为 app 名（小写归一），缓存最近一次诊断结果与展开态 */
      diagOpen: {},
      diagCache: {},
      /* 展开诊断时的轮询定时器；收起 / 切页时必须清掉，避免后台空转 */
      timers: {},
      /* UIA 差分嗅探向导：两份快照 + 后端给出的建议规则 */
      uia: { idle: null, busy: null, suggestion: null, msg: "" },
      form: {
        id: "",
        app: "",
        process: "",
        aliases: "",
        busy: "停止,停止生成,停止回答,Stop,取消生成",
        wait: "继续生成,确认,允许",
        watch: "",
        /* ── v3 自定义徽章 / 归属信息 ── */
        brand_color: "",
        icon_path: "",
        icon_data_url: "",
        exe: "",
        package_family: "",
        uwp_host: false,
        notes: "",
        /* ── v3 高级规则：UIA（probes.uia）── */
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
        /* ── v3 高级规则：IO 流（probes.io_stream）── */
        io_enabled: false,
        io_include_child: true,
        io_min_bytes: 256,
        io_max_bytes: 600000,
        io_min_ops: 4,
        io_enter_secs: 2,
        io_exit_secs: 3,
        /* ── v3 高级规则：标题（probes.title）── */
        title_busy: "",
        title_wait: "",
      },
    },
    updateState: { busy: false, text: "", ok: null, res: null },
    lastSaveAt: 0,
  };

  B.DEF_STASH = {
    hotkey: "Alt+V",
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

  f.isEnabled = (id) => {
    const m = (f.cfg().modules || {})[id];
    if (m !== undefined) return !!m;
    const c = B.state.catalog.find((x) => x.id === id);
    return !!(c && c.enabled);
  };

  f.readVal = (id) => {
    const el = document.getElementById(id);
    return el ? String(el.value || "").trim() : "";
  };

  /** 和后端 hotkey::parse 同一套口径：至少一个修饰键 + 恰好一个主键 */
  f.validHotkey = (s) => {
    const parts = String(s || "")
      .toLowerCase()
      .split("+")
      .map((x) => x.trim())
      .filter(Boolean);
    if (parts.length < 2) return false;
    const mods = ["alt", "ctrl", "control", "shift", "win", "super", "meta"];
    let keys = 0;
    for (const p of parts) {
      if (mods.includes(p)) continue;
      const ok =
        /^[a-z0-9]$/.test(p) ||
        /^f([1-9]|1[0-2])$/.test(p) ||
        ["`", "·", "backquote", "oem_3", ".", "period", ",", "comma", "space", "spacebar", "tab", "enter", "return"].includes(p);
      if (!ok) return false;
      keys++;
    }
    return keys === 1 && parts.filter((p) => mods.includes(p)).length >= 1;
  };

  /* 小控件生成器 */
  f.seg = (act, cur, opts) =>
    `<div class="seg-ctl">${opts
      .map(
        (o) =>
          `<button class="seg-btn${String(o.v) === String(cur) ? " on" : ""}" data-act="${act}" data-val="${f.esc(
            String(o.v)
          )}">${f.esc(o.label)}</button>`
      )
      .join("")}</div>`;

  f.sw = (act, on, extra) =>
    `<button class="sw${on ? " on" : ""}" data-act="${act}" ${extra || ""} aria-pressed="${on ? "true" : "false"}"><i></i></button>`;

  f.row = (label, _desc, control) =>
    `<div class="set-row"><div class="set-l"><b>${f.esc(label)}</b></div>${control || ""}</div>`;

  f.chip = (label, attrs, on) =>
    `<button class="chip${on ? " on" : ""}" ${attrs || ""}>${f.esc(label)}</button>`;

  f.PRESET_FONTS = ["system", "harmony", "sourcehan", "yahei", "mono"];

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

  /** 拉取注册表列表：优先走 v3 的 agent_registry_list；后端旧版本没有该命令时，
   *  降级到 agent_adapters_list（既有 AdapterView），保证页面不至于空白。 */
  f.loadAgentRegistry = async () => {
    const A = B.state.agentAdapters;
    try {
      const rows = await I.invoke("agent_registry_list");
      A.registry = Array.isArray(rows) ? rows : [];
    } catch (_) {
      // 命令缺失（后端尚未升级）：退回到旧列表命令，字段名按 AdapterView 兼容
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
