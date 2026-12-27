const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

test("cfg：深合并默认值，save patch 不抹未配置键", async () => {
  const sb = makeSandbox();
  let saved = null;
  sb.Atoll.log = () => {};
  sb.Atoll.invoke = async (cmd, args) => {
    if (cmd === "get_config") return { theme: "ink" };
    if (cmd === "save_config") saved = args.next;
    return undefined;
  };
  const I = load(sb, "js/core/cfg.js");

  await I.cfg.load();
  assert.equal(I.cfg.get().theme, "ink");
  assert.deepEqual(I.cfg.get().bar.right, ["calendar", "weather", "quota", "clip", "search", "clipboard", "assistant"]);
  assert.equal(I.cfg.get().ui.hover_close_ms, 1500);

  await I.cfg.save({ ui: { hover_close_ms: 900 } });
  assert.equal(saved.ui.hover_close_ms, 900);
  assert.deepEqual(saved.bar.right, ["calendar", "weather", "quota", "clip", "search", "clipboard", "assistant"]);
  assert.equal(I.cfg.get().ui.hover_close_ms, 900);
});

test("cfg：读配置失败回退默认值", async () => {
  const sb = makeSandbox();
  sb.Atoll.log = () => {};
  sb.Atoll.invoke = async () => {
    throw new Error("backend down");
  };
  const I = load(sb, "js/core/cfg.js");
  await I.cfg.load();
  assert.equal(I.cfg.get().theme, null);
  assert.equal(I.cfg.get().appearance.font_size, 14);
});

test("cfg：save 后端失败时向上抛错且不污染本地配置，后续保存仍能成功", async () => {
  const sb = makeSandbox();
  let failNext = true;
  sb.Atoll.log = () => {};
  sb.Atoll.invoke = async (cmd, args) => {
    if (cmd === "get_config") return { theme: "ink" };
    if (cmd === "save_config") {
      if (failNext) throw new Error("disk full");
      return undefined;
    }
  };
  const I = load(sb, "js/core/cfg.js");
  await I.cfg.load();

  await assert.rejects(I.cfg.save({ ui: { hover_close_ms: 500 } }), /disk full/);
  assert.equal(I.cfg.get().ui.hover_close_ms, 1500, "落盘失败后本地 cfg 不得残留未保存值");

  failNext = false;
  await I.cfg.save({ ui: { hover_close_ms: 800 } });
  assert.equal(I.cfg.get().ui.hover_close_ms, 800);
});

test("cfg：快速连续两次 save 串行执行，第二次基于第一次结果合并，互不丢字段", async () => {
  const sb = makeSandbox();
  const seen = [];
  let active = 0;
  let maxConcurrent = 0;
  sb.Atoll.log = () => {};
  sb.Atoll.invoke = async (cmd, args) => {
    if (cmd === "get_config") return {};
    if (cmd === "save_config") {
      active++;
      maxConcurrent = Math.max(maxConcurrent, active);
      await new Promise((r) => setTimeout(r, 15));
      seen.push(args.next);
      active--;
    }
  };
  const I = load(sb, "js/core/cfg.js");
  await I.cfg.load();

  await Promise.all([
    I.cfg.save({ appearance: { scale: 1.1 } }),
    I.cfg.save({ ui: { hover_close_ms: 600 } }),
  ]);

  assert.equal(maxConcurrent, 1, "两次 save_config 不得并发在途");
  assert.equal(seen.length, 2);
  assert.equal(seen[1].appearance.scale, 1.1, "第二次保存必须包含第一次刚保存的字段");
  assert.equal(seen[1].ui.hover_close_ms, 600);
  assert.equal(I.cfg.get().appearance.scale, 1.1);
  assert.equal(I.cfg.get().ui.hover_close_ms, 600);
});
