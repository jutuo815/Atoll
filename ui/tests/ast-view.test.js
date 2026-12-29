const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

function setup() {
  const sb = makeSandbox();
  const I = load(sb, "js/core/i18n.js");
  load(sb, "js/shared/atoll-mark.js");
  load(sb, "js/shared/ast-view.js");
  return { I, V: I.astView };
}

const H = 3600000;
const NOW = new Date("2026-12-29T15:00:00").getTime();
const todo = (id, over) =>
  Object.assign({ id, title: "t" + id, done: false, due_at: null, due_label: "", created_at: 0 }, over || {});

test("ast-view：dueTone 判定（逾期 / 两小时内 / 今天 / 之后 / 无期限）", () => {
  const { V } = setup();
  assert.equal(V.dueTone(todo(1, { due_at: NOW - H }), NOW), "overdue");
  assert.equal(V.dueTone(todo(2, { due_at: NOW + 40 * 60000 }), NOW), "soon");
  assert.equal(V.dueTone(todo(3, { due_at: NOW + 3 * H }), NOW), "today");
  assert.equal(V.dueTone(todo(4, { due_at: NOW + 48 * H }), NOW), "later");
  assert.equal(V.dueTone(todo(5), NOW), "");
  assert.equal(V.dueTone({ due_at: "x" }, NOW), "");
});

test("ast-view：groupTodos 顺序 = 逾期 → 今天（含 soon）→ 随时 → 之后 → 已完成", () => {
  const { V } = setup();
  const groups = V.groupTodos(
    [
      todo(1, { due_at: NOW + 72 * H }),
      todo(2),
      todo(3, { done: true }),
      todo(4, { due_at: NOW + 30 * 60000 }),
      todo(5, { due_at: NOW - H }),
      todo(6, { due_at: NOW + 4 * H }),
    ],
    NOW
  );
  assert.deepEqual(groups.map((g) => g.key), ["overdue", "today", "none", "later", "done"]);
  assert.deepEqual(groups[1].items.map((t) => t.id), [4, 6]);
  assert.equal(groups[4].items.length, 1);
  assert.deepEqual(V.groupTodos([], NOW), []);
});

test("ast-view：todoRow 结构（复选钮 / due 色调 / 可选删除钮 / 转义）", () => {
  const { V } = setup();
  const plain = V.todoRow(todo(7, { title: "<b>喝水</b>", due_at: NOW - H, due_label: "今天 10:00" }), { now: NOW });
  assert.match(plain, /class="ast-row"/);
  assert.match(plain, /data-ast-toggle="7"/);
  assert.match(plain, /aria-pressed="false"/);
  assert.match(plain, /class="ast-due overdue"/);
  assert.match(plain, /&lt;b&gt;喝水&lt;\/b&gt;/);
  assert.doesNotMatch(plain, /data-del-todo/);

  const withDel = V.todoRow(todo(8, { done: true }), { now: NOW, del: true });
  assert.match(withDel, /class="ast-row done"/);
  assert.match(withDel, /class="ast-ring on"/);
  assert.match(withDel, /aria-pressed="true"/);
  assert.match(withDel, /data-del-todo="8"/);
});

test("ast-view：todoList 空态与 limit（只保留前 N 条，不动顺序）", () => {
  const { V } = setup();
  assert.match(V.todoList([], { now: NOW }), /class="ast-empty"/);
  const list = V.todoList(
    [todo(1, { due_at: NOW - H }), todo(2, { due_at: NOW + 30 * 60000 }), todo(3), todo(4, { done: true })],
    { now: NOW, limit: 2 }
  );
  const ids = (list.match(/data-ast-toggle="(\d+)"/g) || []).map((s) => s.replace(/\D/g, ""));
  assert.deepEqual(ids, ["1", "2"]);
  assert.doesNotMatch(list, /已完成/);
});

test("ast-view：memRow / memList（分类标签走 i18n，空态）", () => {
  const { I, V } = setup();
  const row = V.memRow({ id: 3, content: "习惯用中文", category: "preference" }, { del: true });
  assert.match(row, /class="ast-cat">偏好</);
  assert.match(row, /data-del-mem="3"/);
  assert.match(V.memRow({ id: 4, content: "x", category: "weird" }), />weird</);
  assert.match(V.memList([], {}), /class="ast-empty"/);
  I.i18n.set("en");
  assert.match(V.memRow({ id: 5, content: "x", category: "fact" }), />Fact</);
});

test("ast-view：readouts 只出读数项（不带外层容器），tone 落类", () => {
  const { V } = setup();
  const html = V.readouts([
    { k: "待办", v: 5 },
    { k: "今日到期", v: 2, tone: "warn" },
    { k: "记忆", v: 0 },
  ]);
  assert.doesNotMatch(html, /class="ast-ro"/);
  assert.equal((html.match(/class="ast-ro-i/g) || []).length, 3);
  assert.match(html, /class="ast-ro-i warn"/);
  assert.match(html, /<b>5<\/b><span>待办<\/span>/);
});

test("ast-view：statePill 跟 i18n 走中英，片段里零 id / 零 src / 零 href", () => {
  const { I, V } = setup();
  assert.match(V.statePill("think"), /data-mood="think"/);
  assert.match(V.statePill("think"), /思考中/);
  assert.match(V.statePill("nope"), /data-mood="idle"/);
  I.i18n.set("en");
  assert.match(V.statePill("err"), /error/);

  const all = V.todoList([todo(1, { due_at: NOW, due_label: "18:30" })], { now: NOW, del: true }) + V.memList([{ id: 2, content: "c", category: "fact" }], { del: true });
  assert.doesNotMatch(all, /\sid="/);
  assert.doesNotMatch(all, /src=/);
  assert.doesNotMatch(all, /href=/);
});
