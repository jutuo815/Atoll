/* 快照仓：前端只读这一份东西（ADR-002）
 *
 * · 启动时 invoke("snapshot_all") 拉全量；
 * · 之后靠 "atoll://snapshot" 事件增量更新；
 * · 拿不到就返回 { status: "loading" }，不做任何猜测。
 */
(function (I) {
  const snaps = new Map(); // id -> snapshot
  const catalog = new Map(); // id -> { id, title, enabled, threads_live, ... }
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

  function ingest(snap) {
    if (!snap || !snap.id) return;
    snaps.set(snap.id, snap);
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
    const bundle = await I.invoke("snapshot_all");
    if (bundle) {
      for (const c of bundle.catalog || []) catalog.set(c.id, c);
      order = (bundle.catalog || []).map((c) => c.id);
      for (const s of bundle.modules || []) snaps.set(s.id, s);
    }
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
  };
})(window.Atoll);
