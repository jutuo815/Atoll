/* 快照仓：前端只读这一份东西（ADR-002）
 *
 * · 启动时 invoke("snapshot_all") 拉全量；
 * · 之后靠 "atoll://snapshot" 事件增量更新；
 * · 拿不到就返回 { status: "loading" }，不做任何猜测。
 *
 * 单调性：后端每条快照带 `seq:u64`（snapshot.rs），按模块单调递增。
 * 前端按模块记录最近一次接受的 seq；旧（seq 更小）或重复（seq 相等）
 * 的乱序/重复事件直接丢弃，不让晚到的旧快照盖掉新状态。
 * 不带 seq 的旧载荷（seq 缺失/非数字）按兼容口径照常接受。
 */
(function (I) {
  const snaps = new Map(); // id -> snapshot
  const catalog = new Map(); // id -> { id, title, enabled, threads_live, ... }
  const seqs = new Map(); // id -> 最近一次接受快照的 seq
  let order = []; // 后端给的模块顺序
  const subs = new Set();

  const EMPTY = { status: "loading", data: null, updated_at: 0, took_ms: 0, error: null, seq: 0 };

  function get(id) {
    return snaps.get(id) || EMPTY;
  }

  function isEnabled(id) {
    const c = catalog.get(id);
    return c ? c.enabled : true;
  }

  function fire(id) {
    for (const fn of subs) {
      try {
        fn(id);
      } catch (e) {
        I.log(`订阅者异常 ${e && e.message}`);
      }
    }
  }

  const numSeq = (snap) => (typeof snap.seq === "number" && Number.isFinite(snap.seq) ? snap.seq : null);

  /**
   * 接受一条快照。返回 true 表示入库，false 表示被单调性校验丢弃。
   * 规则：两边 seq 都是有限数字时，seq <= 最近已接受 seq 即丢弃（旧/重复）。
   */
  function accept(snap) {
    if (!snap || !snap.id) return false;
    const seq = numSeq(snap);
    const last = seqs.get(snap.id);
    if (seq !== null && last !== undefined && seq <= last) {
      I.log(`snapshot ${snap.id} 丢弃旧/重复 seq=${seq}（最近 ${last}）`);
      return false;
    }
    snaps.set(snap.id, snap);
    if (seq !== null) seqs.set(snap.id, seq);
    return true;
  }

  function ingest(snap) {
    if (!accept(snap)) return;
    // 只记异常状态，正常刷新不写日志
    if (snap.status !== "ok") I.log(`snapshot ${snap.id} → ${snap.status} ${snap.error || ""}`);
    fire(snap.id);
  }

  /** kind 只会是 "ok" / "error" / "todo" / "loading" */
  function statusOf(id) {
    return get(id).status || "loading";
  }

  function hasData(id) {
    const s = get(id);
    return !!s.data && typeof s.data === "object";
  }

  async function boot() {
    // 先订阅事件再拉全量：await snapshot_all 期间推来的新事件直接入库；
    // 随后到达的全量里 seq 更小的条目会被 accept 自动丢弃，不会盖掉实时状态。
    if (I.listen) {
      try {
        await I.listen("atoll://snapshot", (ev) => ingest(ev.payload));
        I.log("事件订阅成功 atoll://snapshot");
      } catch (e) {
        I.log(`事件订阅失败（看下 capabilities 里有没有 core:event:default）：${e}`);
      }
    } else {
      I.log("没有 __TAURI__.event：不是 Tauri 环境？");
    }
    const bundle = await I.invoke("snapshot_all");
    if (bundle) {
      for (const c of bundle.catalog || []) catalog.set(c.id, c);
      order = (bundle.catalog || []).map((c) => c.id);
      for (const s of bundle.modules || []) accept(s); // 全量基线：记录 seq，不覆盖已到的更新事件
    }
    I.log(`store ready: ${snaps.size} 快照 / ${catalog.size} 模块`);
    fire(null);
    return bundle;
  }

  async function reloadCatalog() {
    const list = await I.invoke("module_catalog");
    if (Array.isArray(list)) {
      catalog.clear();
      for (const c of list) catalog.set(c.id, c);
      order = list.map((c) => c.id);
      fire(null);
    }
  }

  async function refresh(id) {
    try {
      await I.invoke("refresh_module", { id });
    } catch (e) {
      I.log(`refresh ${id} 失败：${e}`);
    }
  }

  async function setEnabled(id, on) {
    await I.invoke("set_module_enabled", { id, enabled: on });
    await reloadCatalog();
  }

  I.store = {
    boot,
    get,
    statusOf,
    hasData,
    isEnabled,
    order: () => order.slice(),
    catalogOf: (id) => catalog.get(id) || null,
    subscribe: (fn) => (subs.add(fn), () => subs.delete(fn)),
    poke: (id) => fire(id),
    refresh,
    setEnabled,
    reloadCatalog,
    // 测试/调试口径：最近接受的 seq（未接受过为 undefined）
    lastSeq: (id) => seqs.get(id),
  };
})(window.Atoll);
