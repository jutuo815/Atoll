const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

function elStub() {
  return {
    innerHTML: "",
    scrollTop: 0,
    dataset: {},
    style: {},
    addEventListener() {},
    querySelectorAll: () => [],
  };
}

function setup(values = {}) {
  const sb = makeSandbox();
  sb.addEventListener = () => {};
  const valueMap = { ...values };
  sb.document = {
    documentElement: { dataset: {}, style: {}, lang: "" },
    querySelectorAll: () => [],
    getElementById: (id) => ({
      ...elStub(),
      value: valueMap[id] ?? "",
    }),
    addEventListener() {},
  };
  const invokeCalls = [];
  const saveCalls = [];
  const I = load(sb, "js/core/ns.js");
  I.cfg = {
    get: () => ({
      ui: {}, appearance: {}, weather: {}, clip: {}, search: {}, stash: {},
      bar: { left: [], right: [] }, agents: {}, modules: {},
    }),
    load: async () => {},
    save: async (patch) => saveCalls.push(patch),
  };
  I.invoke = async (cmd, args) => {
    invokeCalls.push([cmd, args]);
    return undefined;
  };
  I.listen = async () => () => {};
  I.theme = { apply() {}, set() {}, toggle() {} };
  I.appearance = { apply() {} };
  load(sb, "js/core/i18n.js");
  load(sb, "js/core/registry.js");
  load(sb, "js/prefs/bridge.js");
  load(sb, "js/prefs/pages-a.js");
  load(sb, "js/prefs/pages-b.js");
  load(sb, "js/prefs/control.js");
  I.__prefs.invokeCalls = invokeCalls;
  I.__prefs.saveCalls = saveCalls;
  return I;
}

test("prefs 拆分：桥接对象与渲染器注册齐全", () => {
  const I = setup();
  const B = I.__prefs;
  assert.ok(B, "I.__prefs 桥接存在");
  assert.ok(B.f.renderers, "渲染器注册表存在");
  for (const k of [
    "pageGeneral", "pageAppearance", "pageDock", "pageModules", "pageWeather",
    "pageQuota", "pageHotkeys", "pageAbout", "pageAgents",
  ]) {
    assert.equal(typeof B.f.renderers[k], "function", `${k} 已注册`);
  }
});

test("prefs 拆分：各页面渲染器返回 HTML 且关键值已转义", () => {
  const I = setup();
  const R = I.__prefs.f.renderers;
  const pages = [
    "pageGeneral", "pageAppearance", "pageDock", "pageModules", "pageWeather",
    "pageQuota", "pageHotkeys", "pageAbout", "pageAgents",
  ];
  for (const k of pages) {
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

/* ── 1.1 回归：三处动作不再 renderPage().then(...)，同步渲染并正常 resolve ── */

test("1.1 recenter：invoke recenter_atoll 后同步渲染，act 正常 resolve（无 renderPage().then 链）", async () => {
  const I = setup();
  const B = I.__prefs;
  await B.api.act("recenter", {});
  assert.ok(B.invokeCalls.some(([cmd]) => cmd === "recenter_atoll"), "已下发复位命令");
  assert.ok(B.refs.root.innerHTML.length > 0, "复位后已同步重渲染");
});

test("1.1 place-pick：选中城市后落盘 weather.place/lat/lon，act 正常 resolve", async () => {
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

test("1.1 latlon-save：经纬度合法时落盘，act 正常 resolve；非法值不落盘", async () => {
  const I = setup({ wxLatInput: "46.7", wxLonInput: "82.9" });
  const B = I.__prefs;
  await B.api.act("latlon-save", {});
  const wx = B.saveCalls.find((p) => p.weather);
  assert.ok(wx, "合法经纬度已落盘");
  assert.ok(Math.abs(wx.weather.lat - 46.7) < 1e-9);
  assert.ok(Math.abs(wx.weather.lon - 82.9) < 1e-9);

  const I2 = setup({ wxLatInput: "200", wxLonInput: "82.9" });
  const B2 = I2.__prefs;
  await B2.api.act("latlon-save", {});
  assert.ok(!B2.saveCalls.some((p) => p.weather), "非法纬度不落盘");
});

test("1.1 ag-pick：changed 派发把进程名写进适配器表单", async () => {
  const I = setup();
  const B = I.__prefs;
  await B.api.changed("ag-pick", "code.exe", { value: "code.exe" });
  assert.equal(B.state.agentAdapters.form.process, "code.exe");
});

test("1.1 Agents 页渲染器：进程下拉走 data-change=\"ag-pick\"，不再用 data-in", () => {
  const I = setup();
  I.__prefs.state.agentAdapters.formOpen = true;
  const html = I.__prefs.f.renderers.pageAgents();
  assert.ok(html.includes('data-change="ag-pick"'), "绑定 change 动作");
  assert.ok(!html.includes('data-in="ag-pick"'), "旧 data-in 属性已移除");
});
