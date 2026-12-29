const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

function setup(extra) {
  const sb = makeSandbox(extra || {});
  const I = load(sb, "js/core/i18n.js");
  load(sb, "js/shared/atoll-mark.js");
  return { I, sb };
}

function makeEl(classes, attrs) {
  const cls = new Set(String(classes || "").split(/\s+/).filter(Boolean));
  const at = Object.assign({}, attrs || {});
  const calls = [];
  return {
    dataset: {},
    _calls: calls,
    _attrs: at,
    offsetWidth: 0,
    classList: {
      contains: (c) => cls.has(c),
      add: (c) => cls.add(c),
      remove: (c) => cls.delete(c),
    },
    getAttribute: (k) => (k in at ? at[k] : null),
    setAttribute: (k, v) => {
      calls.push([k, String(v)]);
      at[k] = String(v);
    },
    hasAttribute: (k) => k in at,
    removeAttribute: (k) => {
      calls.push(["-" + k]);
      delete at[k];
    },
  };
}

const rootOf = (els) => ({ querySelectorAll: () => els });

test("atoll-mark：html() 输出结构（mini / 零 id / 零 img / 环礁光灵内联 SVG）", () => {
  const { I } = setup();
  const html = I.atoll.html("mini", "idle");
  assert.match(html, /class="live-atoll mini"/);
  assert.match(html, /data-mood="idle"/);
  assert.match(html, /role="img"/);
  assert.match(html, /aria-label="环礁：待命"/);
  assert.match(html, /title="环礁助手 · 待命 · 点击打开对话框"/);
  assert.match(html, /viewBox="0 0 100 100"/);
  assert.match(html, /class="la-reef"/);
  assert.match(html, /class="la-reef-rim"/);
  assert.match(html, /class="la-crest"/);
  assert.match(html, /class="la-ear la-ear-l"/);
  assert.match(html, /class="la-body"/);
  assert.match(html, /class="la-visor"/);
  assert.match(html, /class="la-face"/);
  assert.match(html, /class="la-eyes-open"/);
  assert.match(html, /class="la-eyes-happy"/);
  assert.match(html, /class="la-eyes-sleep"/);
  assert.match(html, /class="la-eyes-err"/);
  assert.match(html, /class="la-voice-bars"/);
  assert.match(html, /class="la-bean"/);
  assert.match(html, /class="la-pearl-spec"/);
  assert.match(html, /class="la-sweep"/);
  assert.match(html, /class="la-pool"/);
  assert.match(html, /class="la-ripple"/);
  assert.ok(!/id=/.test(html), "不得含 id 属性（多实例不撞 id）");
  assert.ok(!/<img/i.test(html), "不再用 PNG");
  assert.ok(!/<defs|<linearGradient|<radialGradient|<filter/i.test(html), "无 defs / 渐变 / 滤镜");
  assert.equal((html.match(/<svg/g) || []).length, 1, "单实例只 1 个 svg");
  assert.ok(html.indexOf('class="live-atoll') === 0 || html.indexOf("<span") === 0);
});

test("atoll-mark：hero decorative 不带 role / label / title，加 aria-hidden", () => {
  const { I } = setup();
  const html = I.atoll.html("hero", "think", { decorative: true, gaze: true });
  assert.match(html, /class="live-atoll hero gaze"/);
  assert.match(html, /data-mood="think"/);
  assert.match(html, /aria-hidden="true"/);
  assert.ok(!/role=/.test(html));
  assert.ok(!/aria-label=/.test(html));
  assert.ok(!/\stitle=/.test(html));
});

test("atoll-mark：ast 变体带 role/label 但不带 title；未知 mood 回退 idle", () => {
  const { I } = setup();
  const html = I.atoll.html("ast", "err");
  assert.match(html, /class="live-atoll ast"/);
  assert.match(html, /aria-label="环礁：异常"/);
  assert.ok(!/\stitle=/.test(html));
  const bad = I.atoll.html("mini", "happy"); // happy 不是状态
  assert.match(bad, /data-mood="idle"/);
  assert.match(I.atoll.html("weird", "sleep"), /class="live-atoll mini"/);
});

test("atoll-mark：label / tip 走 i18n，中英切换即时生效", () => {
  const { I } = setup();
  assert.equal(I.atoll.label("alert"), "环礁：有待处理提醒");
  assert.equal(I.atoll.tip("idle"), "环礁助手 · 待命 · 点击打开对话框");
  I.i18n.set("en");
  assert.equal(I.atoll.label("speak"), "Atoll: speaking");
  assert.equal(I.atoll.tip("sleep"), "Atoll Assistant · resting · Click to open dialog");
  assert.match(I.atoll.html("mini", "think"), /aria-label="Atoll: thinking"/);
});

test("atoll-mark：setMood 只写变化值，decorative 不写 label/title", () => {
  const { I } = setup();
  const mini = makeEl("live-atoll mini", { role: "img", "aria-label": "环礁：待命", title: "old" });
  const hero = makeEl("live-atoll hero gaze", { "aria-hidden": "true" });
  const root = rootOf([mini, hero]);

  I.atoll.setMood(root, "think");
  assert.equal(mini.dataset.mood, "think");
  assert.equal(mini.getAttribute("aria-label"), "环礁：思考中");
  assert.equal(mini.getAttribute("title"), "环礁助手 · 思考中 · 点击打开对话框");
  assert.equal(hero.dataset.mood, "think");
  assert.equal(hero.getAttribute("aria-label"), null, "decorative 不得出现 aria-label");
  assert.equal(hero.getAttribute("aria-hidden"), "true");

  mini._calls.length = 0;
  hero._calls.length = 0;
  I.atoll.setMood(root, "think"); // 值没变 → 不产生 DOM 写入
  assert.equal(mini._calls.length, 0);
  assert.equal(hero._calls.length, 0);

  I.atoll.setMood(root, "sleep");
  assert.equal(mini.dataset.mood, "sleep");
  assert.equal(mini.getAttribute("aria-label"), "环礁：小憩中");
});

test("atoll-mark：act 写 data-act、返回时长、超时自清（不依赖 animationend）", () => {
  const { I, sb } = setup();
  const timers = [];
  sb.setTimeout = (fn, ms) => {
    timers.push({ fn, ms, id: timers.length + 1 });
    return timers.length;
  };
  sb.clearTimeout = (id) => {
    const hit = timers.find((t) => t.id === id);
    if (hit) hit.cleared = true;
  };
  const mini = makeEl("live-atoll mini", { role: "img" });
  const root = rootOf([mini]);

  assert.equal(I.atoll.act(root, "blink"), 420);
  assert.equal(mini.dataset.act, "blink");
  assert.equal(timers[0].ms, 420);
  assert.equal(I.atoll.act(root, "tide"), 3200);
  assert.equal(mini.dataset.act, "tide");
  assert.ok(timers[0].cleared, "上一次的清理定时器要被取消");
  assert.equal(I.atoll.act(root, "hop"), 620);
  assert.equal(I.atoll.act(root, "nosuch"), 600);

  // 手动触发最后一次定时器回调 → data-act 自清
  const last = timers[timers.length - 1];
  last.fn();
  assert.equal(mini.dataset.act, undefined);
  assert.equal(mini._laT, 0);
  assert.equal(I.atoll.act(root, ""), 0);
});

test("atoll-mark：clearActs 清 data-act 与定时器；同 act 重触发先移除再写", () => {
  const { I, sb } = setup();
  const timers = [];
  sb.setTimeout = (fn, ms) => {
    timers.push({ fn, ms, id: timers.length + 1 });
    return timers.length;
  };
  sb.clearTimeout = (id) => {
    const hit = timers.find((t) => t.id === id);
    if (hit) hit.cleared = true;
  };
  const el = makeEl("live-atoll mini", { role: "img" });
  const root = rootOf([el]);
  I.atoll.act(root, "gaze");
  I.atoll.act(root, "gaze");
  assert.equal(el.dataset.act, "gaze");
  assert.ok(timers[0].cleared);
  I.atoll.clearActs(root);
  assert.equal(el.dataset.act, undefined);
  assert.equal(el._laT, 0);
});

test("atoll-mark：reduced-motion 下 act 为 no-op（返回 0，不写 data-act）", () => {
  const mq = { matches: false, addEventListener() {} };
  const { I } = setup({ matchMedia: () => mq });
  assert.equal(I.atoll.reduced(), false);
  const el = makeEl("live-atoll mini", { role: "img" });
  const root = rootOf([el]);
  assert.equal(I.atoll.act(root, "blink"), 420);
  I.atoll.clearActs(root);
  mq.matches = true;
  assert.equal(I.atoll.reduced(), true);
  assert.equal(I.atoll.act(root, "blink"), 0);
  assert.equal(el.dataset.act, undefined);
});

test("atoll-mark：没有 matchMedia 时 reduced() 安全返回 false", () => {
  const { I } = setup();
  assert.equal(I.atoll.reduced(), false);
  assert.equal(I.atoll.ACT_MS.hop, 620);
});

test("atoll-mark：降级切换触发 onMotionChange 回调", () => {
  let handler = null;
  const mq = {
    matches: false,
    addEventListener: (name, fn) => {
      if (name === "change") handler = fn;
    },
  };
  const { I } = setup({ matchMedia: () => mq });
  const seen = [];
  I.atoll.onMotionChange((v) => seen.push(v));
  assert.ok(typeof handler === "function");
  mq.matches = true;
  handler({ matches: true });
  assert.deepEqual(seen, [true]);
  assert.equal(I.atoll.reduced(), true);
});
