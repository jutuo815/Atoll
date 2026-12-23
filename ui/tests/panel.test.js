const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

function makePbody() {
  let html = "";
  let writes = 0;
  return {
    dataset: {},
    style: {},
    get innerHTML() {
      return html;
    },
    set innerHTML(v) {
      html = v;
      writes++;
    },
    writes: () => writes,
    querySelector: () => null,
  };
}

function setup() {
  const sb = makeSandbox();
  const pbody = makePbody();
  let cardHtml = "<div>v1</div>";
  let mountCount = 0;
  const patched = [];
  const dummyEl = () => ({
    innerHTML: "",
    dataset: {},
    style: {},
    querySelector: () => null,
    setAttribute() {},
    addEventListener() {},
    classList: { toggle() {}, add() {}, remove() {} },
  });
  const refs = {};
  for (const k of ["island", "shell", "bar", "drawer", "drawerInner", "panel", "dots", "collapseBtn"]) refs[k] = dummyEl();
  refs.pbody = pbody;

  const spec = {
    id: "clipboard",
    render: () => cardHtml,
    onMount: () => {
      mountCount++;
    },
  };
  sb.Atoll.log = () => {};
  sb.Atoll.esc = (s) => String(s);
  sb.Atoll.invoke = async () => {};
  sb.Atoll.store = { get: () => ({ status: "ok", data: { n: 1 } }), refresh: () => {} };
  sb.Atoll.frame = { card: () => cardHtml };
  sb.Atoll.__shell = {
    consts: {},
    S: { mods: [], idx: 0, expanded: true, hoverAgent: null, flags: {} },
    refs,
    flags: {},
    f: {
      current: () => spec,
      paintActive() {},
      activeModules: () => [],
    },
  };
  load(sb, "js/shell/panel.js");
  const f = sb.Atoll.__shell.f;
  return { f, pbody, spec, patched, mountCount: () => mountCount, setHtml: (h) => (cardHtml = h) };
}

test("panel：reuse 且面板 HTML 未变化时不重写 innerHTML、不重复跑 onMount", () => {
  const { f, pbody, mountCount } = setup();
  f.renderPanel(true);
  assert.equal(pbody.writes(), 1);
  assert.equal(mountCount(), 1);
  f.renderPanel(true);
  f.renderPanel(true);
  assert.equal(pbody.writes(), 1, "HTML 相同时重复 renderPanel(true) 不应重建 DOM");
  assert.equal(mountCount(), 1);
});

test("panel：非 agents 模块提供 patch 时 reuse 也走增量 patch", () => {
  const { f, pbody, spec } = setup();
  let n = 0;
  spec.patch = (root, ctx) => {
    n++;
    assert.equal(root, pbody);
    assert.equal(ctx.data.n, 1);
  };
  f.renderPanel(true);
  assert.equal(pbody.writes(), 1);
  f.renderPanel(true);
  assert.equal(n, 1, "定义了 patch 的模块在复用时必须调用 patch");
  assert.equal(pbody.writes(), 1);
});
