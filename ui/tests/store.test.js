const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

function setup() {
  const sb = makeSandbox();
  const listeners = new Map();
  sb.Atoll.log = () => {};
  sb.Atoll.invoke = async (cmd) => {
    if (cmd === "snapshot_all") {
      return { catalog: [{ id: "a" }], modules: [{ id: "a", seq: 5, status: "ok", data: { v: 5 } }] };
    }
    return undefined;
  };
  sb.Atoll.listen = async (evt, cb) => {
    listeners.set(evt, cb);
    return () => listeners.delete(evt);
  };
  const I = load(sb, "js/core/store.js");
  const emit = (payload) => listeners.get("atoll://snapshot")({ payload });
  return { store: I.store, emit, listeners };
}

test("store：boot 建立 seq 基线，旧/重复 seq 事件被丢弃", async () => {
  const { store, emit } = setup();
  await store.boot();
  assert.equal(store.get("a").seq, 5);
  assert.equal(store.lastSeq("a"), 5);

  emit({ id: "a", seq: 4, status: "ok", data: { v: 4 } }); // 旧快照
  assert.equal(store.get("a").data.v, 5);
  emit({ id: "a", seq: 5, status: "ok", data: { v: 5 } }); // 重复
  assert.equal(store.get("a").data.v, 5);
  emit({ id: "a", seq: 6, status: "ok", data: { v: 6 } }); // 新快照
  assert.equal(store.get("a").data.v, 6);
  assert.equal(store.lastSeq("a"), 6);
});

test("store：缺 seq 的旧载荷兼容接受；EMPTY 兜底", async () => {
  const { store, emit } = setup();
  await store.boot();
  emit({ id: "b", status: "ok", data: { x: 1 } }); // 无 seq
  assert.equal(store.hasData("b"), true);
  assert.equal(store.statusOf("nope"), "loading");
  assert.equal(store.hasData("nope"), false);
  assert.deepEqual(store.order(), ["a"]);
});

test("store：订阅取消函数生效", () => {
  const { store } = setup();
  let n = 0;
  const unsub = store.subscribe(() => n++);
  store.poke("x");
  assert.equal(n, 1);
  unsub();
  store.poke("x");
  assert.equal(n, 1);
});

test("store：boot 先订阅再拉全量，snapshot_all 在途期间的新事件不丢也不被旧基线覆盖", async () => {
  const sb = makeSandbox();
  sb.Atoll.log = () => {};
  const calls = [];
  let push = null;
  let resolveSnapshot;
  const snapshotPromise = new Promise((r) => (resolveSnapshot = r));
  sb.Atoll.listen = async (evt, cb) => {
    calls.push("listen");
    push = cb;
    return () => {};
  };
  sb.Atoll.invoke = async (cmd) => {
    if (cmd === "snapshot_all") {
      calls.push("snapshot_all");
      // 在 snapshot_all 尚未返回时，后端推来更新的 seq=9
      push({ payload: { id: "a", seq: 9, status: "ok", data: { v: 9 } } });
      return snapshotPromise;
    }
    return undefined;
  };
  const I = load(sb, "js/core/store.js");
  const done = I.store.boot();
  await new Promise((r) => setTimeout(r, 5)); // 等 await listen 完成后进入 snapshot_all
  assert.deepEqual(calls.slice(0, 2), ["listen", "snapshot_all"], "必须先 listen 再 invoke snapshot_all");
  resolveSnapshot({ catalog: [{ id: "a" }], modules: [{ id: "a", seq: 5, status: "ok", data: { v: 5 } }] });
  await done;
  assert.equal(I.store.get("a").seq, 9, "全量里较旧的 seq=5 不得覆盖已收到的 seq=9");
  assert.equal(I.store.get("a").data.v, 9);
});
