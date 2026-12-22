/* 设置窗的启动脚本
 *
 * 做的事情很少：把岛的那套「配置 + 模块目录 + 快照」搬到这个窗口里，
 * 然后直接复用 js/modules/settings.js 的 render（同一个文件、两份入口，
 * 所以设置页永远不会和岛里的写法跑偏）。
 *
 * 这里没有 app.js 的布局逻辑（长条/面板/热区/NOACTIVATE 那一套），
 * 只做三件事：渲染 → 点芯片 / 填输入框改配置 → 监听 cfg-changed 重拉重画。
 */
(function (I) {
  const root = I.el("pwRoot");
  let snaps = {}; // id → 模块快照（设置页要用 quota 的快照说额度文件在哪）
  let catalog = []; // 模块目录（含 enabled）
  let cfgPath = "";
  let applying = false;
  let lastSaveAt = 0;

  /** 模块开关的唯一真相：配置里写了就用配置，没写就听后端的默认值 */
  function isEnabled(id) {
    const c = catalog.find((x) => x.id === id);
    const m = (I.cfg.get().modules || {})[id];
    if (m !== undefined) return !!m;
    return !!(c && c.enabled);
  }

  /** settings.js 只用到 get / isEnabled / order / refresh / reloadCatalog，给个最小实现 */
  I.store = {
    get: (id) => snaps[id] || { id, data: null, status: "loading" },
    isEnabled,
    order: () => catalog.filter((c) => isEnabled(c.id)).map((c) => c.id),
    refresh: (id) => I.invoke("refresh_module", { id }).catch(() => {}),
    reloadCatalog: async () => {
      catalog = (await I.invoke("module_catalog")) || [];
      return catalog;
    },
    all: () => Object.values(snaps),
  };

  /* ── 渲染 ─────────────────────────────────────────────── */
  function cfgData() {
    const cfg = I.cfg.get();
    return {
      ...cfg,
      path: cfgPath,
      bar: cfg.bar || { left: [], right: [] },
      weather: cfg.weather || {},
      clip: cfg.clip || {},
      search: cfg.search || {},
      agents: cfg.agents || { hidden: [], order: [] },
    };
  }

  function render() {
    const spec = I.registry.get("prefs");
    if (!spec) {
      root.innerHTML = `<div class="set-blk"><div class="set-h">设置模块没加载</div></div>`;
      return;
    }
    root.innerHTML = spec.render({ data: cfgData(), snap: snaps, esc: I.esc, hhmm: I.hhmm });
    // 每次 render 后都调（幂等）：路由组缓存直接回填，没拉过才去问网关
    if (spec.onMount) {
      try {
        spec.onMount(root, { data: cfgData() });
      } catch (e) {
        I.log(`设置 onMount 异常：${e && e.message ? e.message : e}`);
      }
    }
  }

  /* ── 重拉配置 + 快照（别的窗口改了配置，或自己保存后广播回来）── */
  async function reloadState() {
    await I.cfg.load();
    I.theme.apply();
    try {
      const bundle = (await I.invoke("snapshot_all")) || {};
      catalog = (bundle.catalog || []).slice();
      snaps = {};
      for (const s of bundle.modules || []) snaps[s.id] = s;
    } catch (e) {
      I.log(`设置窗读快照失败：${e}`);
    }
  }

  function readVal(id) {
    const el = document.getElementById(id);
    return el ? String(el.value || "").trim() : "";
  }

  /** 和后端 hotkey::parse 同一套口径：至少一个修饰键 + 恰好一个主键 */
  function validHotkey(s) {
    const parts = String(s || "")
      .toLowerCase()
      .split("+")
      .map((x) => x.trim())
      .filter(Boolean);
    if (parts.length < 2) return false;
    const mods = ["alt", "ctrl", "control", "shift", "win", "super", "meta"];
    let keys = 0;
    for (const p of parts) {
      if (mods.includes(p)) continue;
      const ok =
        /^[a-z0-9]$/.test(p) ||
        /^f([1-9]|1[0-2])$/.test(p) ||
        ["`", "·", "backquote", "oem_3", ".", "period", ",", "comma", "space", "spacebar", "tab", "enter", "return"].includes(p);
      if (!ok) return false;
      keys++;
    }
    return keys === 1 && parts.filter((p) => mods.includes(p)).length >= 1;
  }

  async function savePatch(patch) {
    lastSaveAt = Date.now();
    await I.cfg.save(patch);
    lastSaveAt = Date.now();
  }

  /* ── 点芯片 / 填输入框：改配置 ───────────────────────── */
  async function apply(act, d) {
    const cfg = I.cfg.get();

    if (act === "theme") {
      lastSaveAt = Date.now();
      I.theme.set(d.val === "auto" ? null : d.val);
      lastSaveAt = Date.now();
      return render();
    }
    if (act === "quit") {
      I.invoke("quit_atoll").catch((e) => I.log(`退出失败：${e}`));
      return;
    }
    if (act === "refresh-all") {
      for (const c of catalog) I.store.refresh(c.id);
      return render();
    }
    if (act === "recenter") {
      await savePatch({ window: { cx: null, cy: 0 } });
      return render();
    }
    if (act === "place") {
      await savePatch({
        weather: { place: d.place, lat: Number(d.lat), lon: Number(d.lon) },
      });
      I.store.refresh("weather");
      return render();
    }
    if (act === "place-custom") {
      const place = readVal("wxPlaceInput");
      const lat = parseFloat(readVal("wxLatInput"));
      const lon = parseFloat(readVal("wxLonInput"));
      if (!place) return I.toast("先填城市名");
      if (!Number.isFinite(lat) || lat < -90 || lat > 90) return I.toast("纬度要在 -90 到 90 之间");
      if (!Number.isFinite(lon) || lon < -180 || lon > 180) return I.toast("经度要在 -180 到 180 之间");
      await savePatch({ weather: { place, lat, lon } });
      I.store.refresh("weather");
      I.toast(`地点改成 ${place}`);
      return render();
    }
    if (act === "bar-pos") {
      // V2 长条布局：每个模块三选一（左 / 右 / 不在长条）；同一项永远只会在一边
      const cur = cfg.bar || { left: [], right: [] };
      const nextBar = {
        left: (cur.left || []).filter((x) => x !== d.id),
        right: (cur.right || []).filter((x) => x !== d.id),
      };
      if (d.val === "left") nextBar.left.push(d.id);
      else if (d.val === "right") nextBar.right.push(d.id);
      await savePatch({ bar: nextBar });
      return render();
    }
    if (act === "left" || act === "right") {
      // 左右互斥：加到一边就从另一边移走，避免同一模块同时挂两侧
      const cur = cfg.bar || { left: [], right: [] };
      const nextBar = { left: (cur.left || []).slice(), right: (cur.right || []).slice() };
      const own = nextBar[act];
      const opp = act === "left" ? "right" : "left";
      if (own.includes(d.id)) {
        nextBar[act] = own.filter((x) => x !== d.id);
      } else {
        nextBar[act] = own.concat([d.id]);
        nextBar[opp] = nextBar[opp].filter((x) => x !== d.id);
      }
      await savePatch({ bar: nextBar });
      return render();
    }
    if (act === "module") {
      const on = !isEnabled(d.id);
      await savePatch({ modules: { ...(cfg.modules || {}), [d.id]: on } });
      await I.store.reloadCatalog();
      return render();
    }
    if (act === "privacy") {
      await savePatch({ privacy: d.val === "1" });
      I.store.refresh("quota");
      return render();
    }
    if (act === "agent-unhide" || act === "agent-unhide-all") {
      const ag = cfg.agents || { hidden: [], order: [] };
      const hidden =
        act === "agent-unhide-all" ? [] : (ag.hidden || []).filter((x) => x !== d.app);
      await savePatch({ agents: { ...ag, hidden } });
      I.store.refresh("agents");
      return render();
    }
    if (act === "tr-route") {
      await savePatch({ clip: { ...(cfg.clip || {}), route: d.val } });
      return render();
    }
    if (act === "tr-model") {
      await savePatch({ clip: { ...(cfg.clip || {}), gw_model: d.val } });
      I.log(`翻译路由切到 ${d.val}`);
      return render();
    }
    if (act === "tr-refresh") {
      const spec = I.registry.get("prefs");
      if (spec && spec.refreshRoutes) spec.refreshRoutes();
      return;
    }
    if (act === "gw-base") {
      const base = readVal("gwBase");
      if (!/^https?:\/\/.+/i.test(base)) return I.toast("网关地址要以 http:// 或 https:// 开头");
      await savePatch({ clip: { ...(cfg.clip || {}), gw_base: base } });
      const spec = I.registry.get("prefs");
      if (spec && spec.refreshRoutes) spec.refreshRoutes();
      I.toast("网关地址已保存");
      return render();
    }
    if (act === "zen-key") {
      const key = readVal("zenKey");
      if (!key) return I.toast("没填 key（要清空请改 config.json）");
      await savePatch({ clip: { ...(cfg.clip || {}), zen_key: key } });
      I.toast("Zen Key 已保存");
      return render();
    }
    if (act === "hotkeys") {
      const clipKey = readVal("clipHotkey");
      const searchKey = readVal("searchHotkey");
      if (!validHotkey(clipKey)) return I.toast(`截图热键写法不对：${clipKey || "(空)"}`);
      if (!validHotkey(searchKey)) return I.toast(`搜索热键写法不对：${searchKey || "(空)"}`);
      await savePatch({
        clip: { ...(cfg.clip || {}), hotkey: clipKey },
        search: { ...(cfg.search || {}), hotkey: searchKey },
      });
      I.toast("热键已重新注册");
      return render();
    }
  }

  /* ── 启动 ─────────────────────────────────────────────── */
  async function boot() {
    await I.cfg.load();
    I.theme.apply();

    try {
      cfgPath = (await I.invoke("config_path")) || "";
    } catch (e) {
      cfgPath = "";
    }

    await reloadState();
    render();

    // 岛/搜索窗改了配置（位置、主题、隐藏 Agent…）→ 后端广播过来 → 设置窗重拉重画，
    // 不会再用旧内存副本把别处的改动盖掉。自己刚保存的回广播跳过（apply 自己会 render）。
    if (I.listen) {
      I.listen("atoll://cfg-changed", async () => {
        if (applying || Date.now() - lastSaveAt < 250) return;
        await reloadState();
        render();
      });
    }

    document.addEventListener("click", async (e) => {
      const btn = e.target.closest("[data-set]");
      if (!btn) return;
      applying = true;
      try {
        await apply(btn.dataset.set, btn.dataset);
      } catch (err) {
        I.log(`设置项 ${btn.dataset.set} 失败：${err}`);
        if (I.toast) I.toast(`没改成：${err}`);
      } finally {
        applying = false;
      }
    });

    // 输入框里回车＝点同组的保存按钮
    root.addEventListener("keydown", (e) => {
      if (e.key !== "Enter") return;
      const form = e.target.closest && e.target.closest(".set-form");
      if (!form) return;
      const btn = form.querySelector("[data-set]");
      if (btn) {
        e.preventDefault();
        btn.click();
      }
    });

    I.el("pwClose").addEventListener("click", () => {
      I.invoke("prefs_close").catch(() => {});
    });

    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && !(e.target && /INPUT|TEXTAREA/.test(e.target.tagName))) {
        I.invoke("prefs_close").catch(() => {});
      }
    });
  }

  boot();
})(window.Atoll);