const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

function setup() {
  const sb = makeSandbox();
  load(sb, "js/shared/atoll-state.js");
  return sb.Atoll.atollState;
}

test("atoll-state：cloudHold 公式（上下限 / 码点计数）", () => {
  const S = setup();
  assert.equal(S.cloudHold("提醒：喝水"), 2600); // 5 字 → 2150 → 下限 2600
  assert.equal(S.cloudHold("x".repeat(17)), 3470); // 17 字
  assert.equal(S.cloudHold("Antigravity 正在等你处理"), 3580); // 18 码点
  assert.equal(S.cloudHold("25分钟后：给客户回电话并确认合同细节"), 3690); // 19 码点
  assert.equal(S.cloudHold("x".repeat(21)), 3910);
  assert.equal(S.cloudHold("x".repeat(70)), 9000); // 封顶
  assert.equal(S.cloudHold("x".repeat(20)), 3800);
  assert.equal(S.cloudHold(""), 2600);
  assert.equal(S.cloudHold("😀" + "a".repeat(9)), 2700); // 10 码点（不是 11）
});

test("atoll-state：speakHold 公式", () => {
  const S = setup();
  assert.equal(S.speakHold("a"), 1800); // 下限
  assert.equal(S.speakHold("a".repeat(10)), 2900);
  assert.equal(S.speakHold("a".repeat(50)), 11300);
  assert.equal(S.speakHold("a".repeat(200)), 12000); // 上限
});

test("atoll-state：isNight 本地小时 23–7", () => {
  const S = setup();
  const at = (h, m) => new Date(2026, 0, 1, h, m || 0).getTime();
  assert.equal(S.isNight(at(23, 30)), true);
  assert.equal(S.isNight(at(0, 0)), true);
  assert.equal(S.isNight(at(6, 59)), true);
  assert.equal(S.isNight(at(7, 0)), false);
  assert.equal(S.isNight(at(22, 59)), false);
});

test("atoll-state：deriveMood 阶梯 R1→R7（第一个命中即返回）", () => {
  const S = setup();
  const now = 1_000_000;
  // R1 paused 压过一切
  assert.equal(S.deriveMood({ now, paused: true, speakUntil: now + 9999, hasItem: true }), "sleep");
  // R2 speak
  assert.equal(S.deriveMood({ now, speakUntil: now + 1, hasItem: true }), "speak");
  // R3 alert 压过夜间
  assert.equal(S.deriveMood({ now, hasItem: true, night: true }), "alert");
  // R4 夜间压过 err / think
  assert.equal(S.deriveMood({ now, night: true, errSince: now - 5000, running: 3 }), "sleep");
  // R5 err 需持续 ≥ 1200ms
  assert.equal(S.deriveMood({ now, errSince: now - 1200 }), "err");
  assert.equal(S.deriveMood({ now, errSince: now - 1199, running: 0 }), "idle");
  assert.equal(S.deriveMood({ now, errSince: now - 1199, running: 1 }), "think");
  // R6 running ≥ 1 或保持窗口内 → think
  assert.equal(S.deriveMood({ now, running: 1 }), "think");
  assert.equal(S.deriveMood({ now, thinkUntil: now + 4000 }), "think");
  assert.equal(S.deriveMood({ now, thinkUntil: now - 1 }), "idle");
  // R7 idle
  assert.equal(S.deriveMood({ now }), "idle");
});

test("atoll-state：deriveWindowMood 阶梯 W1→W4（夜间不 sleep）", () => {
  const S = setup();
  const now = 2_000_000;
  assert.equal(S.deriveWindowMood({ now, speakUntil: now + 1, busy: true, thinkDeadline: now + 999 }), "speak");
  assert.equal(S.deriveWindowMood({ now, busy: true, thinkDeadline: now + 999, errUntil: now + 999 }), "think");
  assert.equal(S.deriveWindowMood({ now, busy: true, thinkDeadline: now - 1, errUntil: now + 999 }), "err");
  assert.equal(S.deriveWindowMood({ now, errUntil: now + 999 }), "err");
  assert.equal(S.deriveWindowMood({ now, busy: true, thinkDeadline: now - 1 }), "idle");
  assert.equal(S.deriveWindowMood({ now }), "idle");
});

test("atoll-state：stepErr 慢起快落（首次记录起点，遇好立即清零）", () => {
  const S = setup();
  assert.equal(S.stepErr(0, true, 1000), 1000);
  assert.equal(S.stepErr(1000, true, 2000), 1000);
  assert.equal(S.stepErr(1000, false, 2500), 0);
  assert.equal(S.stepErr(0, false, 2500), 0);
});

test("atoll-state：pickAct 权重 / 禁连续重复 / scan 每 5 次 ≤ 1", () => {
  const S = setup();
  assert.equal(S.pickAct("", [], () => 0), "blink");
  assert.equal(S.pickAct("blink", [], () => 0), "gaze");
  assert.equal(S.pickAct("", [], () => 0.9), "scan");

  // 任意 rand 都不能与上一次相同
  for (const prev of ["blink", "gaze", "tide", "scan"]) {
    for (let r = 0; r < 1; r += 0.05) {
      assert.notEqual(S.pickAct(prev, [], () => r), prev, `prev=${prev} r=${r}`);
    }
  }
  // 最近 5 次出现过 scan → 本轮不再选 scan
  const seq = ["scan", "blink", "gaze", "tide", "blink"];
  for (let r = 0; r < 1; r += 0.02) {
    assert.notEqual(S.pickAct("tide", seq, () => r), "scan");
  }
  // 统计分布（确定性 LCG）
  let seed = 12345;
  const rand = () => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed / 2147483648;
  };
  const counts = { blink: 0, gaze: 0, tide: 0, scan: 0 };
  let prev = "";
  const hist = [];
  const N = 800;
  for (let i = 0; i < N; i++) {
    const a = S.pickAct(prev, hist.slice(-5), rand);
    assert.notEqual(a, prev, "不得连续两次同一动作");
    counts[a] += 1;
    hist.push(a);
    prev = a;
  }
  const sum = counts.blink + counts.gaze + counts.tide + counts.scan;
  assert.equal(sum, N);
  assert.ok(counts.blink > counts.gaze && counts.gaze > counts.tide, "权重顺序 blink > gaze > tide");
  assert.ok(counts.scan <= N * 0.2, `scan 占比应 ≤20%，实际 ${(counts.scan / N * 100).toFixed(1)}%`);
});

test("atoll-state：gazeAngle 夹在 ±26°", () => {
  const S = setup();
  assert.equal(S.gazeAngle(1, -1), 0); // 指针在 -45° 方向 → 豆归位
  assert.ok(Math.abs(S.gazeAngle(Math.cos(-55 * Math.PI / 180), Math.sin(-55 * Math.PI / 180)) + 10) < 1e-6);
  assert.equal(S.gazeAngle(1, 0), 26);
  assert.equal(S.gazeAngle(0, 1), 26);
  assert.equal(S.gazeAngle(-1, 0), -26);
  assert.equal(S.gazeAngle(0, -1), -26);
  for (let deg = -180; deg < 180; deg += 7) {
    const d = S.gazeAngle(Math.cos((deg * Math.PI) / 180), Math.sin((deg * Math.PI) / 180));
    assert.ok(d >= -26 && d <= 26, `deg=${deg} → ${d}`);
  }
});

test("atoll-state：gazeOffset 归一化到单位圆内", () => {
  const S = setup();
  assert.deepEqual(S.gazeOffset(0, 0), { x: 0, y: 0 });
  const half = S.gazeOffset(70, 0);
  assert.ok(Math.abs(half.x - 0.5) < 1e-6 && Math.abs(half.y) < 1e-6);
  const far = S.gazeOffset(300, 400, 100);
  assert.ok(Math.abs(Math.hypot(far.x, far.y) - 1) < 1e-6);
  assert.ok(Math.abs(far.x - 0.6) < 1e-6 && Math.abs(far.y - 0.8) < 1e-6);
});

test("atoll-state：sortQueue 稳定排序，trimQueue 截断到 3 条", () => {
  const S = setup();
  const items = [
    { key: "a", prio: 50 },
    { key: "b", prio: 50 },
    { key: "c", prio: 80 },
    { key: "d", prio: 10 },
  ];
  assert.deepEqual(S.sortQueue(items).map((x) => x.key), ["c", "a", "b", "d"]);
  assert.equal(S.trimQueue(items).length, 3);
  assert.deepEqual(S.trimQueue(items).map((x) => x.key), ["c", "a", "b"]);
  assert.equal(S.PRIO.due, 100);
  assert.equal(S.PRIO.agWait, 90);
  assert.equal(S.PRIO.wxWarn, 85);
  assert.equal(S.PRIO.wxNowcast, 80);
  assert.equal(S.PRIO.quotaLow, 70);
  assert.equal(S.PRIO.soonTodo, 60);
});

test("atoll-state：collectReminders 六类候选 + prio 降序入队取前 3", () => {
  const S = setup();
  const now = 1_700_000_000_000;
  const ctx = {
    now,
    cfg: { quota: { alert_enabled: true, alert_percent: 20 }, weather: {} },
    ast: {
      due_reminders: [{ id: 7, title: "喝水" }],
      todos: [{ id: 3, title: "开会", due_at: now + 10 * 60000 }],
    },
    agentsRows: [{ app: "Codex", needs_action: true }],
    weather: { warn: [{ name: "暴雨橙色预警" }], nowcast: { text: "10分钟后有雨", start_min: 8 } },
    quotaRows: [{ name: "Codex", pct: 12 }],
  };
  const items = S.collectReminders(ctx);
  assert.deepEqual(
    items.map((x) => x.key),
    ["due:7", "ag-wait:Codex", "wx-warn:暴雨橙色预警", "wx-nc:10分钟后有雨", "quota-low:Codex:12%", "soon-todo:3"]
  );
  assert.deepEqual(items.map((x) => x.prio), [100, 90, 85, 80, 70, 60]);
  assert.ok(items.every((x) => x.tone === "warn" && x.mood === "alert"));
  assert.equal(items[0].text, "提醒：喝水");
  assert.equal(items[0].todoId, 7);
  assert.equal(items[1].text, "Codex 正在等你处理");
  assert.equal(items[4].text, "Codex 额度仅剩 12%");
  assert.equal(items[5].text, "10分钟后：开会");
  // 入队排序后只保留最高 3 条
  assert.deepEqual(S.trimQueue(items).map((x) => x.key), ["due:7", "ag-wait:Codex", "wx-warn:暴雨橙色预警"]);
});

test("atoll-state：collectReminders 的排除规则（天气静默 / 额度预警关 / 无标题 / 超 30 分钟）", () => {
  const S = setup();
  const now = 1_700_000_000_000;
  const base = {
    now,
    cfg: { quota: { alert_enabled: false }, weather: { alert_notify: false } },
    ast: {
      due_reminders: [{ id: 1, title: "" }, { id: 2, title: "交房租" }],
      todos: [
        { id: 5, title: "太远", due_at: now + 90 * 60000 },
        { id: 6, title: "已完成", due_at: now + 5 * 60000, done: true },
      ],
    },
    agentsRows: [{ app: "A", state: "run" }],
    weather: { warn: [{ name: "大雾" }], nowcast: { text: "马上有雨", start_min: 90 } },
    quotaRows: [{ name: "Q", pct: 3 }],
  };
  const items = S.collectReminders(base);
  assert.deepEqual(items.map((x) => x.key), ["due:2"]);
  // 打开天气/额度开关后补齐
  const on = S.collectReminders({ ...base, cfg: { quota: { alert_enabled: true }, weather: {} } });
  assert.deepEqual(on.map((x) => x.key), ["due:2", "wx-warn:大雾", "quota-low:Q:3%"]);
});

test("atoll-state：nextRecheck 取最近到期点（think 有 Agent 在跑时不排期）", () => {
  const S = setup();
  const now = 500_000;
  assert.equal(S.nextRecheck({ now }), 0);
  assert.equal(S.nextRecheck({ now, errSince: now - 500 }), now - 500 + 1200);
  assert.equal(S.nextRecheck({ now, errFlashUntil: now + 2000, speakUntil: now + 500 }), now + 500);
  assert.equal(S.nextRecheck({ now, thinkUntil: now + 4000, running: 0 }), now + 4000);
  assert.equal(S.nextRecheck({ now, thinkUntil: now + 4000, running: 2 }), 0);
  assert.equal(S.nextRecheck({ now, speakUntil: now - 10 }), 0);
});
