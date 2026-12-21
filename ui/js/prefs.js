/* 设置窗的启动脚本
 *
 * 做的事情很少：把岛的那套「配置 + 模块目录 + 快照」搬到这个窗口里，
 * 然后直接复用 js/modules/settings.js 的 render（同一个文件、两份入口，
 * 所以设置页永远不会和岛里的写法跑偏）。
 *
 * 这里没有 app.js 的布局逻辑（长条/面板/热区/NOACTIVATE 那一套），
 * 只做三件事：量不了的东西用不着 → 渲染 → 点芯片改配置。
 */
(function (I) {
  const root = I.el("pwRoot");
  const snaps = {}; // id → 模块快照（设置页要用 quota 的快照说额度文件在哪）
  let catalog = []; // 模块目录（含 enabled）
  let cfgPath = "";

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
    };
  }

  let mounted = false;

  function render() {
    const spec = I.registry.get("prefs");
    if (!spec) {
      root.innerHTML = `<div class="set-blk"><div class="set-h">设置模块没加载</div></div>`;
      return;
    }
    root.innerHTML = spec.render({ data: cfgData(), snap: snaps, esc: I.esc, hhmm: I.hhmm });
    if (!mounted && spec.onMount) {
      spec.onMount(root, { data: cfgData() });
      mounted = true;
    }
  }

  /* ── 点芯片：改配置（和岛的 applySet 一一对应，只是这里没有布局要重排）── */
  async function apply(act, d) {
    const cfg = I.cfg.get();

    if (act === "theme") {
      I.theme.set(d.val);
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
      await I.cfg.save({ window: { cx: null, cy: 0 } });
      return render();
    }
    if (act === "place") {
      await I.cfg.save({
        weather: { place: d.place, lat: Number(d.lat), lon: Number(d.lon) },
      });
      I.store.refresh("weather");
      return render();
    }
    if (act === "left" || act === "right") {
      const list = new Set((cfg.bar || {})[act] || []);
      list.has(d.id) ? list.delete(d.id) : list.add(d.id);
      const nextBar = { left: (cfg.bar || {}).left || [], right: (cfg.bar || {}).right || [] };
      nextBar[act] = [...list];
      await I.cfg.save({ bar: nextBar });
      return render();
    }
    if (act === "module") {
      const on = !isEnabled(d.id);
      await I.cfg.save({ modules: { ...(cfg.modules || {}), [d.id]: on } });
      await I.store.reloadCatalog();
      return render();
    }
    if (act === "tr-route") {
      await I.cfg.save({ clip: { ...(cfg.clip || {}), route: d.val } });
      return render();
    }
    if (act === "tr-model") {
      await I.cfg.save({ clip: { ...(cfg.clip || {}), gw_model: d.val } });
      I.log(`翻译路由切到 ${d.val}`);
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

    try {
      const bundle = (await I.invoke("snapshot_all")) || {};
      catalog = (bundle.catalog || []).slice();
      for (const s of bundle.modules || []) snaps[s.id] = s;
    } catch (e) {
      I.log(`设置窗读快照失败：${e}`);
    }

    render();

    // 主题一改，别的窗口也要跟着换（岛自己监听 cfg-changed）
    document.addEventListener("click", async (e) => {
      const btn = e.target.closest("[data-set]");
      if (btn) {
        try {
          await apply(btn.dataset.set, btn.dataset);
        } catch (err) {
          I.log(`设置项 ${btn.dataset.set} 失败：${err}`);
        }
        return;
      }
    });

    I.el("pwClose").addEventListener("click", () => {
      I.invoke("prefs_close").catch(() => {});
    });

    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape") I.invoke("prefs_close").catch(() => {});
    });
  }

  boot();
})(window.Atoll);
