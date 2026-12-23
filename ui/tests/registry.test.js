const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

function setup() {
  const sb = makeSandbox();
  const warns = [];
  sb.console = { warn: (m) => warns.push(m), log: () => {}, error: () => {} };
  const I = load(sb, "js/core/registry.js");
  return { reg: I.registry, warns };
}

const base = () => ({ id: "weather", title: "天气", icon: "<svg/>", render: () => "" });

test("registry：必填字段缺失抛错", () => {
  const { reg } = setup();
  for (const k of ["id", "title", "icon", "render"]) {
    const spec = base();
    delete spec[k];
    assert.throws(() => reg.defineModule(spec), new RegExp(k));
  }
});

test("registry：重复 id 抛错", () => {
  const { reg } = setup();
  reg.defineModule(base());
  assert.throws(() => reg.defineModule(base()), /重复/);
});

test("registry：现行钩子默认值补全（patch/syncBar/refreshRoutes）", () => {
  const { reg } = setup();
  const m = reg.defineModule(base());
  assert.equal(m.patch, null);
  assert.equal(m.syncBar, null);
  assert.equal(m.refreshRoutes, null);
  assert.equal(m.order, 100);
  assert.equal(m.tint, "");
});

test("registry：未知字段 console.warn，遗留字段降级提示", () => {
  const { reg, warns } = setup();
  reg.defineModule({ ...base(), typo: 1, interval: 30 });
  assert.ok(warns.some((w) => w.includes("未知字段") && w.includes("typo")));
  assert.ok(warns.some((w) => w.includes("遗留兼容") && w.includes("interval")));
});

test("registry：get / list 可用", () => {
  const { reg } = setup();
  reg.defineModule(base());
  assert.equal(reg.get("weather").id, "weather");
  assert.equal(reg.get("nope"), null);
  assert.equal(reg.list().length, 1);
});
