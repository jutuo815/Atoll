/* Atoll 壳 · 面板 / 抽屉：渲染、高度测量、展开状态机、切页（shell 拆分产物） */
(function (I) {
  const B = I.__shell;
  const C = B.consts;
  const S = B.S;
  const R = B.refs;
  const f = B.f;
  const { island, shell, bar, drawer, drawerInner, panel, pbody, dots, collapseBtn } = R;

  /* 上次打开额度页顺手刷新的时间戳（节流用） */
  let quotaKickAt = B.flags.quotaKickAt;

  function paintDots() {
    dots.innerHTML = S.mods
      .map(
        (m, i) =>
          `<button class="pg${i === S.idx ? " on" : ""}" data-page="${i}" title="${I.esc(
            m.title
          )}" aria-label="${I.esc(m.title)}"></button>`
      )
      .join("");
  }

  let lastPanelHtml = "";

  function renderPanel(reuse) {
    if (S.mods.length && S.idx >= S.mods.length) S.idx = 0;
    const spec = f.current();
    if (!spec) {
      pbody.innerHTML = "";
      lastPanelHtml = "";
      delete pbody.dataset.rendered;
      pbody.style.height = "";
      f.paintDots();
      f.paintActive();
      return;
    }
    const snap = I.store.get(spec.id) || {};
    if (
      reuse &&
      typeof spec.patch === "function" &&
      pbody.dataset.rendered === spec.id &&
      (spec.id !== "agents" || pbody.querySelector(".agent-list"))
    ) {
      try {
        spec.patch(pbody, { data: snap.data, snap });
      } catch (e) {
        I.log(`patch(${spec.id}) 异常：${e && e.message ? e.message : e}`);
      }
      f.paintDots();
      f.paintActive();
      if (S.hoverAgent && spec.id === "agents") f.setAgentHighlight(S.hoverAgent);
      return;
    }
    const html = I.frame.card(spec);
    const unchanged = pbody.dataset.rendered === spec.id && html === lastPanelHtml;
    lastPanelHtml = html;
    if (!unchanged) {
      // 快照到了但面板 HTML 没变时不动 DOM：保住滚动位置、焦点、已加载缩略图和 CSS 动画
      pbody.innerHTML = html;
      pbody.dataset.rendered = spec.id;
    }
    if (spec.id === "quota" && Date.now() - quotaKickAt > 5000) {
      quotaKickAt = Date.now();
      I.store.refresh("quota");
    }
    f.paintDots();
    f.paintActive();
    if (S.hoverAgent && spec.id === "agents") f.setAgentHighlight(S.hoverAgent);
    if (!unchanged && typeof spec.onMount === "function") {
      try {
        spec.onMount(pbody, { data: snap.data, snap });
      } catch (e) {
        I.log(`onMount(${spec.id}) 抛错：${e && e.message ? e.message : e}`);
      }
    }
  }

  function setAgentHighlight(app) {
    S.hoverAgent = app || null;
    pbody.querySelectorAll(".agent-row.hl").forEach((n) => n.classList.remove("hl"));
    if (!app) return;
    const rows = pbody.querySelectorAll(".agent-row");
    for (const row of rows) {
      if (row.dataset.app === app) {
        row.classList.add("hl");
        break;
      }
    }
  }

  function crossfade() {
    pbody.classList.remove("fade");
    void pbody.offsetWidth;
    pbody.classList.add("fade");
    clearTimeout(S.fadeTimer);
    S.fadeTimer = setTimeout(() => {
      S.fadeTimer = 0;
      pbody.classList.remove("fade");
    }, 180);
  }

  function measureDrawerH() {
    const cs = getComputedStyle(panel);
    const pad = (parseFloat(cs.paddingTop) || 0) + (parseFloat(cs.paddingBottom) || 0);
    const divEl = drawerInner.firstElementChild;
    const divH = divEl ? divEl.offsetHeight || 1 : 1;
    return Math.round(divH + pad + S.contentH);
  }

  function syncDrawerHeight(oldH, forceSize) {
    if (!S.expanded) return;
    if (f.vertical()) {
      const h = S.railH;
      S.drawerH = h;
      if (forceSize || oldH !== h) f.syncSize();
      return;
    }
    const h = measureDrawerH();
    if (!h) return;
    S.drawerH = h;
    drawer.style.height = `${h}px`;
    if (forceSize || oldH !== h) f.syncSize();
  }

  /** 展开态：竖排轨道高度跟着统一最大面板内容长高（夹在 收起基线 ~ RAIL_MAX），再按新高度定面板 */
  function fitRailToPanel() {
    const base = S.railBase || C.RAIL_MIN;
    S.railH = f.clamp(Math.ceil(36 + (S.contentH || 0)), base, C.RAIL_MAX);
    bar.style.height = `${S.railH}px`;
    f.layoutPanel(true);
    S.drawerH = S.railH;
  }

  function setExpanded(next, why) {
    if (S.expanded === next) return;
    I.log(`setExpanded(${next})${why ? " ← " + why : ""}`);
    clearTimeout(S.closeTimer);
    S.closeTimer = 0;

    if (next) {
      S.expanded = true;
      S.windowOpen = true;
      S.suppressHover = false;
      clearTimeout(S.leaveTimer);
      S.leaveTimer = 0;
      island.dataset.mode = "busy";
      drawer.setAttribute("aria-hidden", "false");
      f.renderPanel();
      f.layoutPanel(false);
      if (f.vertical()) {
        f.fitRailToPanel();
        drawer.style.width = `${C.DRAWER_W}px`;
      } else {
        S.drawerH = f.measureDrawerH();
        drawer.style.height = `${S.drawerH}px`;
      }
      f.syncSize();
      return;
    }

    S.expanded = false;
    island.dataset.mode = "quiet";
    drawer.setAttribute("aria-hidden", "true");
    if (f.vertical()) {
      drawer.style.width = "0px";
      S.railH = S.railBase || S.railH;
      bar.style.height = `${S.railH}px`;
    } else {
      drawer.style.height = "0px";
    }
    clearTimeout(S.hoverTimer);
    S.hoverTimer = 0;
    clearTimeout(S.hoverSwitchTimer);
    S.hoverSwitchTimer = 0;
    S.hoverKey = null;
    f.setAgentHighlight(null);
    f.paintActive();
    S.closeTimer = setTimeout(() => {
      S.closeTimer = 0;
      if (S.expanded) return;
      S.windowOpen = false;
      f.syncSize();
    }, C.DRAWER_MS + 24);
  }

  /** 当前页内容变了（切页 / 快照刷新 / 配置变化）后重新量高 */
  function relayout() {
    if (!S.expanded) {
      f.syncSize();
      return;
    }
    if (f.vertical()) {
      const oldRh = S.railH;
      f.layoutPanel(true);
      f.fitRailToPanel();
      if (oldRh !== S.railH) f.syncSize();
      return;
    }
    const oldH = S.drawerH;
    f.layoutPanel(true);
    f.syncDrawerHeight(oldH, false);
  }

  let pageTimer = B.flags.pageTimer;
  function queueHeight(delay) {
    clearTimeout(pageTimer);
    pageTimer = setTimeout(() => {
      pageTimer = 0;
      if (!S.expanded) return;
      f.relayout();
    }, delay == null ? 80 : delay);
  }

  function goto(idx) {
    const n = S.mods.length;
    if (!n) return;
    S.idx = ((idx % n) + n) % n;
    S.hoverAgent = null;
    f.persistPage(S.mods[S.idx] && S.mods[S.idx].id);
    if (S.expanded) {
      f.renderPanel();
      f.crossfade();
      f.queueHeight(80);
    } else {
      f.paintDots();
    }
  }

  function switchTo(i, agent) {
    if (i < 0 || i >= S.mods.length) return;
    if (i === S.idx) {
      if (agent !== undefined) f.setAgentHighlight(agent);
      return;
    }
    S.idx = i;
    S.hoverAgent = agent || null;
    f.persistPage(S.mods[i] && S.mods[i].id);
    if (S.expanded) {
      f.renderPanel();
      f.crossfade();
      f.queueHeight(80);
      I.log(`hover-switch → ${S.mods[i].id}`);
    } else {
      f.paintDots();
      f.paintActive();
    }
  }

  /** 点击条目：展开并看这一页；不锁死收起，鼠标离开后仍按设定延迟自动合上 */
  function gotoModule(id) {
    const i = f.idxOf(id);
    if (i < 0) {
      I.log(`长条条目 ${id} 没有对应面板页（模块可能被关掉了）`);
      return;
    }
    S.idx = i;
    S.hoverAgent = null;
    f.persistPage(id);
    S.suppressHover = false;
    S.hoverSuppressUntil = 0;
    if (!S.expanded) {
      f.setExpanded(true, `goto ${id}`);
      return;
    }
    f.renderPanel();
    f.crossfade();
    f.queueHeight(80);
  }

  function panelInner() {
    const cs = getComputedStyle(panel);
    const ps = getComputedStyle(pbody);
    const pad =
      (parseFloat(cs.paddingLeft) || 0) +
      (parseFloat(cs.paddingRight) || 0) +
      (parseFloat(ps.paddingLeft) || 0) +
      (parseFloat(ps.paddingRight) || 0);
    const base = f.vertical() ? C.DRAWER_W : S.w;
    return Math.max(180, base - pad);
  }

  function panelCapH() {
    const avail = (window.screen && window.screen.availHeight) || 900;
    return Math.max(C.PANEL_MIN, Math.min(C.PANEL_MAX, Math.round(avail - C.BAR_H - 48)));
  }

  function panelMaxH() {
    if (f.vertical()) {
      const avail = (window.screen && window.screen.availHeight) || 900;
      return Math.max(170, Math.min(C.RAIL_MAX - 36, Math.round(avail - 48)));
    }
    return panelCapH();
  }
  function panelMinH() {
    return f.vertical() ? Math.min(C.PANEL_MIN, panelMaxH()) : C.PANEL_MIN;
  }

  function naturalHeight(spec, width, maxH, minH, force) {
    const key = `${spec.id}|${Math.round(width)}|${Math.round(maxH)}`;
    if (!force && B.HEIGHTS.has(key)) return B.HEIGHTS.get(key);
    let h = 360;
    if (!spec.noMeasure) {
      const box = document.createElement("div");
      box.className = "measure";
      box.style.width = `${width}px`;
      document.body.appendChild(box);
      box.innerHTML = I.frame.card(spec);
      h = box.scrollHeight;
      box.remove();
    }
    const raw = Math.ceil(h);
    const rec = { raw, h: Math.max(minH, Math.min(maxH, raw)) };
    B.HEIGHTS.set(key, rec);
    return rec;
  }

  function measurePanel(force) {
    const width = panelInner();
    const maxH = panelMaxH();
    const minH = panelMinH();
    let maxContent = minH;
    let curRaw = 0;
    const cur = f.current();
    for (const spec of S.mods) {
      const rec = naturalHeight(spec, width, maxH, minH, force);
      if (rec.h > maxContent) maxContent = rec.h;
      if (cur && cur.id === spec.id) curRaw = rec.raw;
    }
    const changed = maxContent !== S.contentH || maxContent !== S.maxContentH;
    S.maxContentH = maxContent;
    S.contentH = maxContent;
    S.rawH = curRaw;
    if (changed) {
      const scrollNote = cur && curRaw > maxH ? " · 当前页页内滚动" : "";
      I.log(`面板高度 ${maxContent}px（统一最大 · ${S.mods.length} 个模块${scrollNote}）`);
    }
  }

  function layoutPanel(force) {
    measurePanel(force);
    const spec = f.current();
    const maxH = panelMaxH();
    const scroll = !!spec && (!!spec.noMeasure || S.rawH > maxH);
    pbody.classList.toggle("scroll", scroll);
    if (S.expanded) pbody.style.height = `${S.contentH}px`;
    panel.classList.toggle("scrollable", scroll && pbody.scrollHeight > pbody.clientHeight + 1);
  }

  function focusApp(app) {
    I.invoke("focus_app", { app })
      .then((msg) => I.log(`focus：${msg}`))
      .catch((err) => I.log(`focus_app 失败 ${app}：${err}`));
  }

  let measureTimer = B.flags.measureTimer;
  function scheduleMeasure() {
    if (measureTimer) return;
    measureTimer = setTimeout(() => {
      measureTimer = 0;
      if (!S.expanded) return;
      f.relayout();
    }, 150);
  }

  f.paintDots = paintDots;
  f.renderPanel = renderPanel;
  f.setAgentHighlight = setAgentHighlight;
  f.crossfade = crossfade;
  f.measureDrawerH = measureDrawerH;
  f.syncDrawerHeight = syncDrawerHeight;
  f.fitRailToPanel = fitRailToPanel;
  f.setExpanded = setExpanded;
  f.relayout = relayout;
  f.queueHeight = queueHeight;
  f.goto = goto;
  f.switchTo = switchTo;
  f.gotoModule = gotoModule;
  f.panelInner = panelInner;
  f.panelCapH = panelCapH;
  f.panelMaxH = panelMaxH;
  f.panelMinH = panelMinH;
  f.naturalHeight = naturalHeight;
  f.measurePanel = measurePanel;
  f.layoutPanel = layoutPanel;
  f.focusApp = focusApp;
  f.scheduleMeasure = scheduleMeasure;
})(window.Atoll);
