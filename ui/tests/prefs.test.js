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

function setup() {
  const sb = makeSandbox();
  sb.addEventListener = () => {};
  sb.document = {
    documentElement: { dataset: {}, style: {}, lang: "" },
    querySelectorAll: () => [],
    getElementById: () => elStub(),
    addEventListener() {},
  };
  const I = load(sb, "js/core/ns.js");
  I.cfg = {
    get: () => ({
      ui: {}, appearance: {}, weather: {}, clip: {}, search: {}, stash: {},
      bar: { left: [], right: [] }, agents: {}, modules: {},
    }),
    load: async () => {},
    save: async () => {},
  };
  I.invoke = async () => undefined;
  I.listen = async () => () => {};
  I.theme = { apply() {}, set() {}, toggle() {} };
  I.appearance = { apply() {} };
  load(sb, "js/core/i18n.js");
  load(sb, "js/core/registry.js");
  load(sb, "js/prefs/bridge.js");
  load(sb, "js/prefs/pages-a.js");
  load(sb, "js/prefs/pages-b.js");
  load(sb, "js/prefs/control.js");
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
