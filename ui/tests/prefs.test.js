const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

function elStub() {
  return {
    innerHTML: "",
    scrollTop: 0,
    dataset: {},
    style: {},
    value: "",
    checked: false,
    addEventListener() {},
    querySelectorAll: () => [],
  };
}

const RENDERERS = [
  "pageGeneral", "pageAppearance", "pageDock", "pageModules", "pageAssistant", "pageAgents", "pageQuota",
  "pageWeather", "pageCalendar", "pageClipboard", "pageSearch", "pageClip", "pageHotkeys",
  "pageNetwork", "pageData", "pageAbout",
];

function setup(values = {}) {
  const sb = makeSandbox();
  sb.addEventListener = () => {};
  const valueMap = { ...values };
  const invokeCalls = [];
  const saveCalls = [];
  const invokeReply = {};
  sb.document = {
    documentElement: { dataset: {}, style: {}, lang: "" },
    querySelectorAll: () => [],
    getElementById: (id) => ({
      ...elStub(),
      value: valueMap[id] ?? "",
    }),
    addEventListener() {},
  };
  const I = load(sb, "js/core/ns.js");
  I.cfg = {
    get: () => ({
      ui: {}, appearance: {}, weather: {}, calendar: {}, quota: {}, clip: {}, search: {}, stash: {},
      agents: {}, modules: {}, bar: { left: [], right: [] }, hotkeys: {}, updates: {}, log_level: "info",
    }),
    load: async () => {},
    save: async (patch) => saveCalls.push(patch),
  };
  I.invoke = async (cmd, args) => {
    invokeCalls.push([cmd, args]);
    return Object.prototype.hasOwnProperty.call(invokeReply, cmd) ? invokeReply[cmd] : undefined;
  };
  I.listen = async () => () => {};
  I.theme = { apply() {}, set() {}, toggle() {} };
  I.appearance = { apply() {} };
  I.__invokeReply = invokeReply;
  load(sb, "js/core/i18n.js");
  load(sb, "js/core/registry.js");
  load(sb, "js/prefs/bridge.js");
  load(sb, "js/prefs/pages-a.js");
  load(sb, "js/prefs/pages-b.js");
  load(sb, "js/prefs/pages-c.js");
  load(sb, "js/prefs/pages-d.js");
  load(sb, "js/prefs/actions-extra.js");
  load(sb, "js/prefs/quota-actions.js");
  load(sb, "js/prefs/agents-actions.js");
  load(sb, "js/prefs/control.js");
  I.__prefs.invokeCalls = invokeCalls;
  I.__prefs.saveCalls = saveCalls;
  I.__prefs.invokeReply = invokeReply;
  return I;
}

test("prefs 拆分：桥接对象与 15 个渲染器注册齐全", () => {
  const I = setup();
  const B = I.__prefs;
  assert.ok(B, "I.__prefs 桥接存在");
  assert.ok(B.f.renderers, "渲染器注册表存在");
  for (const k of RENDERERS) {
    assert.equal(typeof B.f.renderers[k], "function", `${k} 已注册`);
  }
});

test("prefs 信息架构：3 分组、16 页、模块页映射齐全", () => {
  const I = setup();
  const B = I.__prefs;
  assert.equal(B.NAV_GROUPS.length, 3, "共 3 个分组");
  const ids = B.PAGES.map((p) => p.id);
  assert.equal(ids.length, 16, "共 16 页");
  for (const id of ["general", "dock", "appearance", "modules", "assistant", "agents", "quota", "weather",
    "calendar", "clipboard", "search", "clip", "hotkeys", "network", "data", "about"]) {
    assert.ok(ids.includes(id), `页 ${id} 在侧栏表中`);
  }
  assert.equal(B.PAGE_BY_MODULE.clipboard, "clipboard");
  assert.equal(B.PAGE_BY_MODULE.clip, "clip");
});

test("prefs 拆分：各页面渲染器返回 HTML 且关键值已转义", () => {
  const I = setup();
  const R = I.__prefs.f.renderers;
  for (const k of RENDERERS) {
    const html = R[k]();
    assert.ok(typeof html === "string" && html.length > 20, `${k} 输出非空片段`);
    assert.ok(html.includes("pw-page") || html.includes("set-card"), `${k} 输出页面片段`);
    assert.ok(!/<script/i.test(html), `${k} 未注入 script`);
  }
});

test("prefs 拆分：控制层暴露 api，状态挂在共享桥接上", () => {
  const I = setup();
  const B = I.__prefs;
  assert.equal(typeof B.api.renderPage, "function");
  assert.equal(typeof B.api.act, "function");
  assert.ok(B.state, "共享状态存在");
  assert.equal(B.state.page, "general");
});

/* ── 既有回归 ──────────────────────────────────────────────────── */

test("1.1 recenter：invoke recenter_atoll 后同步渲染，act 正常 resolve", async () => {
  const I = setup();
  const B = I.__prefs;
  await B.api.act("recenter", {});
  assert.ok(B.invokeCalls.some(([cmd]) => cmd === "recenter_atoll"), "已下发复位命令");
  assert.ok(B.refs.root.innerHTML.length > 0, "复位后已同步重渲染");
});

test("1.1 place-pick：选中城市后落盘 weather.place/lat/lon", async () => {
  const I = setup();
  const B = I.__prefs;
  B.state.searchState.items = [{ name: "塔城", label: "塔城", lat: 46.7, lon: 82.9 }];
  await B.api.act("place-pick", { i: "0" });
  const wx = B.saveCalls.find((p) => p.weather);
  assert.ok(wx, "已落盘天气配置");
  assert.equal(wx.weather.place, "塔城");
  assert.ok(Math.abs(wx.weather.lat - 46.7) < 1e-9);
  assert.ok(Math.abs(wx.weather.lon - 82.9) < 1e-9);
});

test("1.1 latlon-save：经纬度合法时落盘；非法值不落盘", async () => {
  const I = setup({ wxLatInput: "46.7", wxLonInput: "82.9" });
  const B = I.__prefs;
  await B.api.act("latlon-save", {});
  const wx = B.saveCalls.find((p) => p.weather);
  assert.ok(wx, "合法经纬度已落盘");
  assert.ok(Math.abs(wx.weather.lat - 46.7) < 1e-9);
  assert.ok(Math.abs(wx.weather.lon - 82.9) < 1e-9);

  const I2 = setup({ wxLatInput: "200", wxLonInput: "82.9" });
  await I2.__prefs.api.act("latlon-save", {});
  assert.ok(!I2.__prefs.saveCalls.some((p) => p.weather), "非法纬度不落盘");
});

test("1.1 ag-pick：changed 派发把进程名写进适配器表单", async () => {
  const I = setup();
  const B = I.__prefs;
  await B.api.changed("ag-pick", "code.exe", { value: "code.exe" });
  assert.equal(B.state.agentAdapters.form.process, "code.exe");
});

test("1.1 Agents 页渲染器：进程下拉走 data-change=\"ag-pick\"", () => {
  const I = setup();
  I.__prefs.state.agentAdapters.formOpen = true;
  const html = I.__prefs.f.renderers.pageAgents();
  assert.ok(html.includes('data-change="ag-pick"'), "绑定 change 动作");
});

/* ── 搜索索引 ──────────────────────────────────────────────────── */

test("搜索：中英文关键词均能命中已登记行", async () => {
  const I = setup();
  const B = I.__prefs;
  B.api.renderPage();
  const hitsZh = B.f.searchSettings("语言");
  assert.ok(hitsZh.some((h) => h.page === "general"), "中文「语言」命中常规页");
  const hitsEn = B.f.searchSettings("language");
  assert.ok(hitsEn.some((h) => h.page === "general"), "英文 language 命中常规页");
});

test("搜索：无命中返回空集；纯函数索引可直接调用", () => {
  const I = setup();
  const B = I.__prefs;
  B.f.indexRow("general", { k: "lang", title: "语言", desc: "界面语言", kw: "language" });
  assert.deepEqual(B.f.searchSettings("zzz-no-such-term"), []);
  assert.ok(B.f.searchIndex().length >= 1);
  /* 顶层别名同样可直调 */
  assert.equal(typeof B.searchSettings, "function");
  assert.equal(typeof B.searchIndex, "function");
  assert.deepEqual(B.searchSettings("zzz-no-such-term"), []);
});

test("模块禁用时其设置页不在可见导航内", () => {
  const I = setup();
  const B = I.__prefs;
  I.cfg.get = () => ({ modules: { quota: false }, bar: { left: [], right: [] } });
  B.state.catalog = [];
  assert.equal(B.f.pageVisible("quota"), false, "额度页禁用后不可见");
  assert.equal(B.f.pageVisible("general"), true, "常规页常驻");
});

/* ── 新配置持久化 ──────────────────────────────────────────────── */

test("新动作：额度预警 / 口径、日历周起始、暂停、天气温标落盘", async () => {
  const I = setup();
  const B = I.__prefs;
  await B.api.act("quota-alert", {});
  assert.ok(B.saveCalls.some((p) => p.quota && p.quota.alert_enabled === true), "预警开关落盘");

  await B.api.act("cal-week-start", { val: "sun" });
  assert.ok(B.saveCalls.some((p) => p.calendar && p.calendar.week_start === "sun"), "周起始日落盘");

  await B.api.act("ui-paused", {});
  assert.ok(B.saveCalls.some((p) => p.ui && p.ui.paused === true), "暂停开关落盘");

  await B.api.act("wx-unit", { val: "f" });
  assert.ok(B.saveCalls.some((p) => p.weather && p.weather.unit === "f"), "温标落盘");

  await B.api.act("quota-display-mode", { val: "used" });
  assert.ok(B.saveCalls.some((p) => p.quota && p.quota.display_mode === "used"), "显示口径落盘");
});

test("热键纯函数：格式化与校验可单测", () => {
  const I = setup();
  const f = I.__prefs.f;
  assert.equal(f.formatHotkeyEvent({ ctrlKey: true, altKey: true, key: "p" }), "Ctrl+Alt+P");
  assert.equal(f.formatHotkeyEvent({ key: "F8" }), "F8");
  assert.equal(f.validHotkey("Ctrl+Alt+P"), true);
  assert.equal(f.validHotkey("F8"), true);
  assert.equal(f.validHotkey("P"), false, "单主键无修饰 / 非功能键不合法");
});

/* ── 危险动作两步确认 ──────────────────────────────────────────── */

test("危险动作：首点不 invoke，3 秒内次点才执行并带正确命令参数", async () => {
  const I = setup();
  const B = I.__prefs;
  await B.api.act("stash-clear", {});
  assert.ok(!B.invokeCalls.some(([cmd]) => cmd === "stash_clear"), "首点不调用清空命令");
  await B.api.act("stash-clear", {});
  const call = B.invokeCalls.find(([cmd]) => cmd === "stash_clear");
  assert.ok(call, "次点调用 stash_clear");

  await B.api.act("search-rebuild", {});
  assert.ok(!B.invokeCalls.some(([cmd]) => cmd === "search_rebuild"), "重建索引首点不调用");
  await B.api.act("search-rebuild", {});
  assert.ok(B.invokeCalls.some(([cmd]) => cmd === "search_rebuild"), "次点调用 search_rebuild");
});

test("恢复本页默认：两步确认后调用 config_page_defaults 并合并返回子树", async () => {
  const I = setup();
  const B = I.__prefs;
  I.__invokeReply.config_page_defaults = { ui: { lang: "en" } };
  await B.api.act("page-defaults", { page: "general" });
  assert.ok(!B.invokeCalls.some(([cmd]) => cmd === "config_page_defaults"), "首点不调用");
  await B.api.act("page-defaults", { page: "general" });
  const call = B.invokeCalls.find(([cmd]) => cmd === "config_page_defaults");
  assert.ok(call, "次点调用 config_page_defaults");
  assert.equal(call[1].page, "general");
  assert.ok(B.saveCalls.some((p) => p.ui && p.ui.lang === "en"), "默认子树已合并落盘");
});

test("热键应用：写入 hotkeys 并同步 legacy clip/search/stash", async () => {
  const I = setup();
  const B = I.__prefs;
  B.state.hotkeyDraft = { clip: "Ctrl+Alt+P", search: "Alt+Space", stash: "Alt+V" };
  await B.api.act("hotkeys-apply", {});
  const hk = B.saveCalls.find((p) => p.hotkeys);
  assert.ok(hk, "hotkeys 已落盘");
  assert.equal(hk.hotkeys.clip, "Ctrl+Alt+P");
  assert.ok(B.saveCalls.some((p) => p.clip && p.clip.hotkey === "Ctrl+Alt+P"), "截图热键 legacy 同步");
});

test("Agents 页：开启语音播报时正常渲染音色下拉、语速与试听按钮", () => {
  const I = setup();
  const base = I.cfg.get();
  I.cfg.get = () => ({
    ...base,
    agents: {
      sound_notify: true,
      sound_mode: "tts",
      tts_voice: "zh-CN-XiaoxiaoNeural",
      tts_rate: 0,
    },
  });
  const html = I.__prefs.f.renderers.pageAgents();
  assert.ok(html.includes('id="agentTtsVoice"'), "包含音色下拉框");
  assert.ok(html.includes('data-change="tts-voice"'), "音色下拉绑定 tts-voice");
  assert.ok(html.includes('data-act="agent-tts-preview"'), "包含试听按钮");
  assert.ok(html.includes('data-act="agent-sound-mode"'), "包含提示方式分段控件");
  assert.ok(html.includes('data-act="agent-tts-rate"'), "包含语速分段控件");
});

test("左侧导航切换页时保持滚动位置不回顶", () => {
  const I = setup();
  const B = I.__prefs;
  B.refs.nav.scrollTop = 180;
  B.state.page = "hotkeys";
  B.api.render();
  assert.equal(B.refs.nav.scrollTop, 180, "切换页后左侧栏 scrollTop 保持不变");
});

test("同页重渲染保持右侧内容区滚动位置，切页才回顶", () => {
  const I = setup();
  const B = I.__prefs;
  B.state.page = "agents";
  B.api.renderPage();
  B.refs.root.scrollTop = 320;
  B.api.renderPage();
  assert.equal(B.refs.root.scrollTop, 320, "同页点击控件重渲染时不弹回顶部");
  B.state.page = "hotkeys";
  B.api.renderPage();
  assert.equal(B.refs.root.scrollTop, 0, "切换到其它设置页时回到顶部");
});

test("热键页：注册失败或冲突时可见渲染红字与顶部告警", () => {
  const I = setup();
  const B = I.__prefs;
  B.state.hotkeys = {
    items: [
      { id: "clip", configured: "Ctrl+Alt+S", key: "", ok: false, error: "已被占用" },
      { id: "search", configured: "Ctrl+Alt+F", key: "Ctrl+Alt+F", ok: true },
    ],
  };
  const html = B.f.renderers.pageHotkeys();
  assert.ok(html.includes('class="hk-alert"'), "渲染顶部红字冲突告警");
  assert.ok(html.includes("已被占用"), "显示具体冲突原因");
  assert.ok(html.includes('class="hk-status err"'), "冲突行显示红字状态");
  assert.ok(html.includes('class="hk-key err"'), "冲突快捷键框高亮");
});

test("热键页：两个动作绑定同一快捷键时前端标红并指出冲突对象", () => {
  const I = setup();
  const B = I.__prefs;
  B.state.hotkeyDraft = { clip: "Ctrl+Alt+K", search: "ctrl+alt+k" };
  const html = B.f.renderers.pageHotkeys();
  assert.ok(html.includes('class="hk-alert"'), "重复快捷键触发顶部告警");
  assert.ok(html.includes("冲突"), "行内提示与哪项冲突");
});

test("Agents 页：未检测到本机安装的条目显示标签并降权显示", () => {
  const I = setup();
  const B = I.__prefs;
  B.state.agentAdapters.registry = [
    {
      spec: { id: "ghost", app: "GhostAgent", brand_color: "#ffffff" },
      file_path: "C:/agents/ghost.json",
      present: false,
      online: false,
    },
  ];
  const html = B.f.renderers.pageAgents();
  assert.ok(html.includes("ag-row-miss"), "未检测到条目带 ag-row-miss 样式");
  assert.ok(html.includes("本机未检测到"), "显示未检测到标签");
  assert.ok(html.includes("color:#1f2937"), "浅色品牌底色使用深色文字保证对比度");
});
