const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

test("icons：row.state 白名单归一，未知 / 脏状态回落 idle，串不进 class", () => {
  const sb = makeSandbox();
  const I = load(sb, "js/core/ns.js");
  load(sb, "js/icons.js");

  const dirty = I.agentBadgeClass({ state: "evil;--x", app: "X" });
  assert.ok(dirty.includes("idle"), "非法状态回落 idle");
  assert.ok(!dirty.includes("evil"), "脏状态串不进 class");

  const run = I.agentBadgeClass({ state: "run", app: "X" });
  assert.ok(run.includes("run"), "合法状态保留");

  for (const st of ["wait", "err", "idle"]) {
    const cls = I.agentBadgeClass({ state: st, app: "X" });
    assert.ok(cls.includes(st), `${st} 在白名单内`);
  }
});
