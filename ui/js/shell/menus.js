/* Atoll 壳 · 行 / 模块右键菜单（shell 拆分产物） */
(function (I) {
  const B = I.__shell;
  const S = B.S;
  const R = B.refs;
  const f = B.f;
  const { pbody, bar } = R;

  function closeMenu() {
    if (B.flags.menuEl && B.flags.menuEl.parentNode) B.flags.menuEl.parentNode.removeChild(B.flags.menuEl);
    B.flags.menuEl = null;
    document.querySelectorAll(".agent-row.menu-open").forEach((n) => n.classList.remove("menu-open"));
    document.querySelectorAll(".phead .more.menu-open").forEach((n) => n.classList.remove("menu-open"));
  }

  function placeMenu(m, anchor, below) {
    const r = anchor.getBoundingClientRect();
    const w = m.offsetWidth;
    const h = m.offsetHeight;
    let top = below === false ? r.top - h - 6 : r.bottom + 6;
    if (top + h > window.innerHeight - 6) top = r.top - h - 6;
    m.style.left = `${Math.max(6, Math.min(r.right - w, window.innerWidth - w - 6))}px`;
    m.style.top = `${Math.max(6, top)}px`;
  }

  function openRowMenu(app, rowEl) {
    f.closeMenu();
    clearTimeout(S.leaveTimer);
    const rows = (((I.store.get("agents") || {}).data || {}).rows || []);
    const list = rows.map((r) => r.app);
    const i = list.indexOf(app);

    const m = document.createElement("div");
    m.className = "row-menu";
    m.innerHTML = `
      <button data-row-act="focus">跳到窗口</button>
      <button data-row-act="up" ${i <= 0 ? "disabled" : ""}>上移</button>
      <button data-row-act="down" ${i < 0 || i >= list.length - 1 ? "disabled" : ""}>下移</button>
      <div class="sep"></div>
      <button data-row-act="hide">隐藏这条</button>`;
    m.dataset.app = app;
    document.body.appendChild(m);
    B.flags.menuEl = m;
    if (rowEl) rowEl.classList.add("menu-open");
    if (rowEl) f.placeMenu(m, rowEl, true);
  }

  function openModMenu(id, btn) {
    f.closeMenu();
    clearTimeout(S.leaveTimer);
    const m = document.createElement("div");
    m.className = "row-menu";
    m.innerHTML = `
      <button data-mod-act="refresh">刷新这个模块</button>
      <button data-mod-act="hide">隐藏此模块</button>
      <div class="sep"></div>
      <button data-mod-act="prefs">打开设置…</button>`;
    m.dataset.mod = id;
    document.body.appendChild(m);
    B.flags.menuEl = m;
    if (btn) btn.classList.add("menu-open");
    if (btn) f.placeMenu(m, btn, true);
  }

  async function rowAct(act, app) {
    const cfg = I.cfg.get();
    const cur = cfg.agents || { hidden: [], order: [] };
    const rows = (((I.store.get("agents") || {}).data || {}).rows || []);

    const order = (cur.order || []).slice();
    rows.forEach((r) => {
      if (!order.includes(r.app)) order.push(r.app);
    });

    if (act === "up" || act === "down") {
      const visible = rows.map((r) => r.app);
      const vi = visible.indexOf(app);
      const target = act === "up" ? visible[vi - 1] : visible[vi + 1];
      const i = order.indexOf(app);
      const j = target ? order.indexOf(target) : -1;
      if (i < 0 || j < 0) return;
      [order[i], order[j]] = [order[j], order[i]];
      await I.cfg.save({ agents: { hidden: cur.hidden || [], order } });
    } else if (act === "hide") {
      const hidden = (cur.hidden || []).slice();
      if (!hidden.includes(app)) hidden.push(app);
      await I.cfg.save({ agents: { hidden, order } });
    } else if (act === "focus") {
      f.focusApp(app);
      return;
    }

    f.closeMenu();
    I.store.refresh("agents");
  }

  /** 岛右键菜单：暂停 / 恢复 Island + 切换主题 */
  function openIslandMenu(e) {
    f.closeMenu();
    const paused = f.paused();
    const m = document.createElement("div");
    m.className = "row-menu";
    m.innerHTML = `
      <button data-island-act="pause">${paused ? "恢复 Island" : "暂停 Island"}</button>
      <button data-island-act="theme">切换主题</button>`;
    document.body.appendChild(m);
    B.flags.menuEl = m;
    const anchor = (e && e.target && e.target.closest && e.target.closest(".bar")) || bar;
    f.placeMenu(m, anchor, true);
  }

  async function islandAct(act) {
    f.closeMenu();
    if (act === "pause") {
      const cfg = I.cfg.get();
      const cur = !!(cfg.ui && cfg.ui.paused);
      await I.cfg.save({ ui: Object.assign({}, cfg.ui, { paused: !cur }) });
      f.syncPaused();
      return;
    }
    if (act === "theme") {
      I.theme.toggle();
      f.renderPanel();
    }
  }

  async function modAct(act, id) {
    f.closeMenu();
    if (act === "refresh") {
      I.store.refresh(id);
      return;
    }
    if (act === "prefs") {
      I.invoke("prefs_open").catch((e) => I.log(`开设置窗失败：${e}`));
      return;
    }
    if (act === "hide") {
      const cfg = I.cfg.get();
      await I.cfg.save({ modules: Object.assign({}, cfg.modules, { [id]: false }) });
      await I.store.reloadCatalog();
    }
  }

  document.addEventListener("pointerdown", (e) => {
    if (
      B.flags.menuEl &&
      !e.target.closest(".row-menu") &&
      !e.target.closest("[data-row-more]") &&
      !e.target.closest("[data-mod-more]")
    ) {
      f.closeMenu();
    }
  }, { signal: B.ac.signal });

  document.addEventListener("click", (e) => {
    const btn = e.target.closest("[data-row-act]");
    if (btn && B.flags.menuEl) {
      e.stopPropagation();
      f.rowAct(btn.dataset.rowAct, B.flags.menuEl.dataset.app);
      return;
    }
    const modBtn = e.target.closest("[data-mod-act]");
    if (modBtn && B.flags.menuEl) {
      e.stopPropagation();
      f.modAct(modBtn.dataset.modAct, B.flags.menuEl.dataset.mod);
      return;
    }
    const islBtn = e.target.closest("[data-island-act]");
    if (islBtn && B.flags.menuEl) {
      e.stopPropagation();
      f.islandAct(islBtn.dataset.islandAct);
    }
  }, { signal: B.ac.signal });

  f.closeMenu = closeMenu;
  f.placeMenu = placeMenu;
  f.openRowMenu = openRowMenu;
  f.openModMenu = openModMenu;
  f.openIslandMenu = openIslandMenu;
  f.rowAct = rowAct;
  f.modAct = modAct;
  f.islandAct = islandAct;
})(window.Atoll);
