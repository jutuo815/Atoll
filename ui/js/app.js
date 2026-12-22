/* Atoll · 壳（V3「永远贴边 + 悬停即看」）
 *
 * 这一层只做四件事，别的都交给模块：
 *   1. 长条 / 竖排轨道：Agent（固定最前）+ 配置里的两段条目 + 收起；可拖拽，松手必吸附三条边之一
 *   2. 一体化抽屉：顶边向下展开；左边向右展开、右边向左展开（数据驱动 data-edge）
 *   3. 交互状态机（V3 取消钉住）：悬停 180ms 展开（可配灵敏度）、展开态 70ms 切页防抖、
 *      离开后 hover_close_ms（默认 1500ms）自动合上（合上前用系统光标坐标复核一次）；
 *      点收起键 / Esc 立即合上；菜单或截图翻译进行中暂停合上
 *   4. 把快照事件转成重绘；把外观（字体/字号/缩放/圆角）和语言的变化实时吃进来
 *
 * 长条放什么不写死在 HTML 里：config.bar.left / config.bar.right 是条目 id 列表，
 * 条目由模块自己的 barItem() 画（见 js/core/registry.js）。
 */
(function (I) {
  const BAR_H = 40;
  const PAD_X = 12; // 顶边形态左右阴影安全留白
  const PAD_BOTTOM = 16; // 顶边形态底部阴影安全留白
  const PAD_TOP_FLOAT = 8;
  const RAIL_W = 48; // 竖排轨道宽度（左/右边专属 48px 形态）
  const RAIL_PAD_TOP = 8;
  const RAIL_PAD_BOTTOM = 10;
  const RAIL_MIN = 240;
  const RAIL_MAX = 560;
  const DRAWER_W = 340; // 竖排展开时的抽屉宽度（向导轨外侧展开）
  const SIDE_SHADOW = 18; // 竖排形态朝屏幕内一侧的阴影安全留白
  const SIDE_TOP = 10;
  const SIDE_BOTTOM = 14;
  const W_MIN = 320;
  const W_MAX = 760;
  const PANEL_MIN = 220;
  const PANEL_MAX = 480;
  const SHRINK_SLACK = 16;
  const SHRINK_AFTER = 1200;
  const DRAWER_MS = 220;

  const island = I.el("atoll");
  const shell = island.querySelector(".shell");
  const bar = I.el("bar");
  const drawer = I.el("drawer");
  const drawerInner = I.el("drawer-inner");
  const panel = I.el("panel");
  const pbody = I.el("pbody");
  const dots = I.el("dots");
  const collapseBtn = I.el("collapse");

  const S = {
    expanded: false,
    holdOpen: false, // 仅供调试钩子 window.__atollTest 固定展开态，正常交互始终离开自动收起
    windowOpen: false, // 窗口当前是否按展开尺寸撑着（收起动画期间保持，播完才缩）
    idx: 0,
    hoverTimer: 0,
    hoverSwitchTimer: 0,
    leaveTimer: 0,
    closeTimer: 0,
    fadeTimer: 0,
    contentH: PANEL_MIN,
    maxContentH: PANEL_MIN, // 所有已启用模块自然内容高度的最大值（展开时共用，切页 0px 跳动）
    ready: new Set(), // 已经拿到第一份 ok 数据的模块（用于首次 loading→ok 时重算统一高度）
    rawH: 0,
    drawerH: 0,
    mods: [],
    w: W_MIN, // 顶边形态：全岛宽度
    railH: 288, // 竖排形态：当前轨道高度（展开时随面板长高，收起回落到 railBase）
    railBase: 288, // 竖排形态：收起时的轨道高度（由条目数量决定）
    shrinkTimer: 0,
    shown: false,
    suppressClick: false,
    hoverKey: null,
    hoverAgent: null,
    suppressHover: false,
    hoverSuppressUntil: 0,
    lastClickTarget: null,
    fullscreen: false,
    sentKey: "", // 上一次真正发给后端的窗口尺寸，避免重复 invoke / 刷日志
  };

  const HEIGHTS = new Map();
  island.style.visibility = "hidden";

  const zoom = () => (I.appearance && I.appearance.zoom ? I.appearance.zoom() : 1);
  const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

  function normalizeEdge(e) {
    return e === "left" || e === "right" ? e : "top";
  }
  function edge() {
    return normalizeEdge(island.dataset.edge);
  }
  function vertical() {
    return edge() !== "top";
  }
  function uiCfg() {
    const c = (I.cfg && I.cfg.get && I.cfg.get()) || {};
    return c.ui || {};
  }
  function closeMs() {
    const v = Number(uiCfg().hover_close_ms);
    return Number.isFinite(v) && v >= 200 ? v : 1500;
  }
  function expandMs() {
    const v = Number(uiCfg().hover_expand_ms);
    return Number.isFinite(v) && v >= 0 ? v : 180;
  }
  function switchMs() {
    const v = Number(uiCfg().hover_switch_ms);
    return Number.isFinite(v) && v >= 0 ? v : 70;
  }

  /* ── 模块顺序：后端 catalog 的顺序为准，缺的排后面 ────── */
  function activeModules() {
    const order = I.store.order();
    const specs = I.registry
      .list()
      .filter((s) => s.id !== "prefs")
      .filter((s) => I.store.isEnabled(s.id));
    const rank = (s) => {
      const i = order.indexOf(s.id);
      return i < 0 ? 900 + s.order : i;
    };
    return specs.sort((a, b) => rank(a) - rank(b));
  }

  function current() {
    return S.mods[S.idx] || null;
  }

  function forgetHeights(id) {
    for (const k of [...HEIGHTS.keys()]) {
      if (k.startsWith(`${id}|`)) HEIGHTS.delete(k);
    }
  }

  function idxOf(id) {
    return S.mods.findIndex((s) => s.id === id);
  }

  /* ── 尺寸（外壳 + 阴影安全留白）────────────────────────── */
  function pads() {
    const e = edge();
    if (e === "left") return { l: 0, r: SIDE_SHADOW, t: SIDE_TOP, b: SIDE_BOTTOM };
    if (e === "right") return { l: SIDE_SHADOW, r: 0, t: SIDE_TOP, b: SIDE_BOTTOM };
    return { l: PAD_X, r: PAD_X, t: 0, b: PAD_BOTTOM };
  }
  function contentW() {
    return vertical() ? RAIL_W + (S.windowOpen ? DRAWER_W : 0) : S.w;
  }
  function contentH() {
    return vertical() ? S.railH : BAR_H + (S.windowOpen ? S.drawerH : 0);
  }
  function winW() {
    const p = pads();
    return contentW() + p.l + p.r;
  }
  function winH() {
    const p = pads();
    return contentH() + p.t + p.b;
  }
  function docked() {
    return edge() === "top";
  }

  function syncSize(dockEdge, dockAnchor) {
    const w = winW() * zoom();
    const h = winH() * zoom();
    const key = `${Math.round(w * 10)}x${Math.round(h * 10)}${dockEdge ? `|${dockEdge}` : ""}`;
    if (key === S.sentKey) return; // 尺寸没变（如托盘每 2s 一次快照触发重绘）就不再打扰后端
    S.sentKey = key;
    I.log(`size ${Math.round(w)}x${Math.round(h)}（${edge()} 壳 ${contentW()}x${contentH()}）`);
    const args = { width: w, height: h };
    // 拖拽跨边时：把临时 edge / anchor 一起给后端，按新边重新 dock_position
    if (dockEdge) {
      args.edge = dockEdge;
      args.anchor = typeof dockAnchor === "number" ? dockAnchor : 0.5;
    }
    I.invoke("set_atoll_size", args).catch((e) => I.log(`SIZEERR ${String(e)}`));
  }

  /* ── 长条 / 轨道 ──────────────────────────────────────── */
  function itemHtml(id) {
    const spec = I.registry.get(id);
    if (!spec || !spec.barItem) return "";
    const snap = I.store.get(id);
    let html = "";
    try {
      html = spec.barItem({ data: snap.data, snap, esc: I.esc, hhmm: I.hhmm }) || "";
    } catch (e) {
      I.log(`bar ${id} 渲染异常 ${e && e.message}`);
    }
    if (!html) return "";
    return `<span class="bi" data-item="${id}" title="${I.esc(spec.title)}">${html}</span>`;
  }

  const AGENT_FALLBACK = `<span class="agbs"><span class="agb">${I.agentSvg({ letter: "·" })}</span></span><span class="txt">暂无运行中的 Agent</span>`;

  /** bar-lead 持久化外壳：Agent 刷新只做节点内属性/文字更新，绝不重建旋转 SVG */
  function renderAgentLead() {
    const lead = I.el("bar-lead");
    const spec = I.registry.get("agents");
    if (!spec || !I.store.isEnabled("agents")) {
      lead.innerHTML = "";
      return;
    }
    let bi = lead.querySelector(":scope > .bi[data-item='agents']");
    if (!bi) {
      bi = document.createElement("span");
      bi.className = "bi";
      bi.dataset.item = "agents";
      lead.innerHTML = "";
      lead.appendChild(bi);
    }
    bi.title = spec.title;
    const snap = I.store.get("agents");
    const ctx = { data: snap.data, snap, esc: I.esc, hhmm: I.hhmm };
    if (typeof spec.syncBar === "function") {
      try {
        spec.syncBar(bi, ctx);
      } catch (e) {
        I.log(`syncBar agents 异常 ${e && e.message}`);
      }
    } else if (typeof spec.barItem === "function") {
      const html = spec.barItem(ctx) || "";
      bi.innerHTML = html || AGENT_FALLBACK;
    } else {
      bi.innerHTML = AGENT_FALLBACK;
    }
  }

  function renderBar() {
    const cfg = I.cfg.get();
    renderAgentLead();
    I.el("bar-left").innerHTML = (cfg.bar.left || [])
      .filter((id) => I.store.isEnabled(id))
      .map(itemHtml)
      .join("");
    I.el("bar-right").innerHTML = (cfg.bar.right || [])
      .filter((id) => I.store.isEnabled(id))
      .map(itemHtml)
      .join("");
    // 竖排时收起键在底部，箭头朝上；顶边时在右侧，箭头朝下
    collapseBtn.title = edge() === "top" ? "收起" : "收起";
    pumpLive();
    paintActive();
    if (vertical()) measureRail();
    else measureBar();
    syncSize();
    if (!S.shown) {
      S.shown = true;
      document.fonts.ready.then(() => {
        if (vertical()) measureRail();
        else measureBar();
        syncSize();
        island.style.visibility = "visible";
      });
    }
  }

  function pumpLive(now) {
    document.querySelectorAll(".bi[data-item]").forEach((el) => {
      const spec = I.registry.get(el.dataset.item);
      if (spec && spec.tickBar) {
        try {
          spec.tickBar(el, now || new Date());
        } catch (e) {
          I.log(`tickBar ${spec.id} 异常 ${e && e.message}`);
        }
      }
    });
  }

  function paintActive() {
    const cur = S.expanded && current() ? current().id : "";
    bar.querySelectorAll(".bi[data-item]").forEach((el) => {
      el.classList.toggle("active", !!cur && el.dataset.item === cur);
    });
  }

  /** 顶边：宽度跟着内容走（变宽立刻动；变窄等 SHRINK_AFTER 且窄过 SHRINK_SLACK） */
  function measureBar() {
    if (vertical()) return;
    const cs = getComputedStyle(bar);
    const gap = parseFloat(cs.columnGap) || 0;
    const pad = (parseFloat(cs.paddingLeft) || 0) + (parseFloat(cs.paddingRight) || 0);
    const all = [...bar.children];
    if (!all.length) return;

    const content =
      all.reduce((a, el) => a + (el.classList.contains("spring") ? 0 : el.getBoundingClientRect().width), 0) +
      gap * Math.max(0, all.length - 1) +
      pad;
    const need = Math.min(W_MAX, Math.max(W_MIN, Math.ceil(content) + 2));

    if (need > S.w) {
      clearTimeout(S.shrinkTimer);
      S.shrinkTimer = 0;
      applyWidth(need, `内容 ${Math.round(content)}px`);
      return;
    }
    if (need < S.w - SHRINK_SLACK && !S.shrinkTimer) {
      S.shrinkTimer = setTimeout(() => {
        S.shrinkTimer = 0;
        if (vertical()) return;
        const cs2 = getComputedStyle(bar);
        const gap2 = parseFloat(cs2.columnGap) || 0;
        const pad2 = (parseFloat(cs2.paddingLeft) || 0) + (parseFloat(cs2.paddingRight) || 0);
        const all2 = [...bar.children];
        if (!all2.length) return;
        const again =
          all2.reduce((a, el) => a + (el.classList.contains("spring") ? 0 : el.getBoundingClientRect().width), 0) +
          gap2 * Math.max(0, all2.length - 1) +
          pad2;
        const want = Math.min(W_MAX, Math.max(W_MIN, Math.ceil(again) + 2));
        if (want < S.w - SHRINK_SLACK) applyWidth(want, `内容只剩 ${Math.round(again)}px`);
      }, SHRINK_AFTER);
    }
  }

  /** 竖排：轨道高度跟着条目数走（48px 宽，柱子自适应 240~560） */
  function measureRail() {
    if (!vertical()) return;
    const cs = getComputedStyle(bar);
    const gap = parseFloat(cs.rowGap) || 0;
    const pad = (parseFloat(cs.paddingTop) || 0) + (parseFloat(cs.paddingBottom) || 0);
    const all = [...bar.children];
    if (!all.length) return;
    let content = pad;
    all.forEach((el) => {
      if (el.classList.contains("spring")) return;
      if (el.id === "bar-lead" && el.children.length === 0) return;
      content += el.getBoundingClientRect().height;
    });
    content += gap * Math.max(0, all.length - 1);
    const need = clamp(Math.ceil(content) + 2, RAIL_MIN, RAIL_MAX);
    S.railBase = need;
    // 收起态：轨道高度 = 条目撑出来的高度（不缩水）；
    // 展开态：面板多高轨道就跟着长多高（夹在 base ~ RAIL_MAX），横向展开的抽屉有足够高度显示内容
    const target = S.expanded ? clamp(Math.ceil(36 + S.rawH), need, RAIL_MAX) : need;
    const changed = target !== S.railH;
    S.railH = target;
    bar.style.height = `${target}px`;
    if (changed && S.expanded) {
      layoutPanel(true);
      syncDrawerHeight(undefined, true);
    }
  }

  function applyWidth(w, why) {
    if (vertical() || w === S.w) return;
    const from = S.w;
    S.w = w;
    I.log(`宽度 ${from} → ${w}px（${why}）`);
    HEIGHTS.clear();
    if (S.expanded) {
      layoutPanel(true);
      syncDrawerHeight(undefined, true);
    } else {
      syncSize();
    }
  }

  /* ── 切换停靠边（顶 / 左 / 右）────────────────────────── */
  function applyEdge(next, why, dock) {
    const e = normalizeEdge(next);
    const changed = island.dataset.edge !== e;
    island.dataset.edge = e;
    island.dataset.docked = e === "top" ? "1" : "0";
    HEIGHTS.clear();
    if (changed) {
      drawer.style.height = "";
      drawer.style.width = "";
    }
    if (vertical()) {
      measureRail();
      if (S.expanded) {
        drawer.style.width = `${DRAWER_W}px`;
        fitRailToPanel();
      }
    } else {
      bar.style.height = "";
      if (changed) measureBar();
    }
    if (S.expanded) {
      renderPanel();
      layoutPanel(true);
      if (!vertical()) {
        S.drawerH = measureDrawerH();
        drawer.style.height = `${S.drawerH}px`;
      }
    }
    syncSize(dock && dock.edge, dock && dock.anchor);
    if (changed) I.log(`edge → ${e}${why ? "（" + why + "）" : ""}`);
  }

  /* ── 拖拽：跟着光标走，松手必吸附三条边之一（永不悬空）── */
  let drag = null;

  function endDrag() {
    const d = drag;
    drag = null;
    if (!d) return;
    if (d.raf) {
      cancelAnimationFrame(d.raf);
      d.raf = 0;
    }
    if (d.el && d.el.hasPointerCapture && d.el.hasPointerCapture(d.id)) {
      try {
        d.el.releasePointerCapture(d.id);
      } catch (_) {}
    }
    delete island.dataset.dragging;
    if (!d.moved) {
      S.lastClickTarget = d.tg || null;
      return;
    }
    S.suppressClick = true;
    setTimeout(() => {
      S.suppressClick = false;
    }, 0);
    const cur = d.lastCursor || { x: d.sx, y: d.sy };
    I.log(`drag end at ${Math.round(cur.x)},${Math.round(cur.y)} → ${d.edge}`);
    I.invoke("snap_atoll", {
      cursorX: cur.x,
      cursorY: cur.y,
      curEdge: d.edge,
    })
      .then(async (r) => {
        const landed = r && r.edge ? r.edge : d.edge;
        applyEdge(landed, "snap");
        await I.cfg.load();
      })
      .catch((e) => {
        I.log(`snap_atoll 失败：${e}`);
        syncSize();
      });
  }

  bar.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    S.lastClickTarget = null;
    if (e.target.closest("[data-no-drag]")) return;
    const tg = e.target.closest(".agb, .agn, [data-item]");
    drag = {
      id: e.pointerId,
      sx: e.screenX,
      sy: e.screenY,
      grabDx: 0,
      grabDy: 0,
      edge: edge(),
      ready: false,
      moved: false,
      lastCursor: { x: e.screenX, y: e.screenY },
      pending: null,
      raf: 0,
      el: bar,
      tg,
    };
    try {
      bar.setPointerCapture(e.pointerId);
    } catch (_) {}
    I.invoke("atoll_rect")
      .then((r) => {
        if (!drag || !r) return;
        let ox = 0;
        let oy = 0;
        if (Array.isArray(r)) {
          ox = Number(r[0]) || 0;
          oy = Number(r[1]) || 0;
          if (r.length > 4 && Number(r[4]) <= 0.5 && drag.edge === "top") drag.edge = "left";
        } else {
          ox = Number(r.x) || 0;
          oy = Number(r.y) || 0;
          drag.edge = normalizeEdge(r.edge || drag.edge);
        }
        drag.grabDx = drag.sx - ox;
        drag.grabDy = drag.sy - oy;
        drag.ready = true;
      })
      .catch((err) => I.log(`atoll_rect 失败 ${err}`));
  });

  bar.addEventListener("pointermove", (e) => {
    if (!drag || e.pointerId !== drag.id || !drag.ready) return;
    const dx = e.screenX - drag.sx;
    const dy = e.screenY - drag.sy;
    if (!drag.moved && Math.abs(dx) + Math.abs(dy) < 5) return;
    if (!drag.moved) {
      drag.moved = true;
      island.dataset.dragging = "1";
      clearTimeout(S.hoverTimer);
      S.hoverTimer = 0;
      clearTimeout(S.leaveTimer);
      if (S.expanded) setExpanded(false, "drag");
      I.log(`drag start（grab ${Math.round(drag.grabDx)},${Math.round(drag.grabDy)}）`);
    }
    drag.lastCursor = { x: e.screenX, y: e.screenY };
    drag.pending = { x: e.screenX, y: e.screenY };
    if (drag.raf) return;
    drag.raf = requestAnimationFrame(() => {
      const d = drag;
      if (!d || !d.pending) return;
      d.raf = 0;
      const p = d.pending;
      d.pending = null;
      I.invoke("drag_atoll", {
        cursorX: p.x,
        cursorY: p.y,
        curEdge: d.edge,
      })
        .then((r) => {
          if (!r || !r.edge) return;
          d.anchor = r.anchor;
          if (r.edge !== d.edge) {
            // 跨边：立即切 data-edge（横条 ↔ 竖条）并按新边重新贴边，不让窗口悬空
            d.edge = r.edge;
            applyEdge(d.edge, "drag", { edge: d.edge, anchor: r.anchor });
          }
        })
        .catch(() => {});
    });
  });

  bar.addEventListener("pointerup", endDrag);
  bar.addEventListener("pointercancel", endDrag);
  bar.addEventListener("lostpointercapture", endDrag);

  /* ── 面板 / 抽屉 ──────────────────────────────────────── */
  /** 上次打开额度页顺手刷新的时间戳（节流用） */
  let quotaKickAt = 0;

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

  function renderPanel(reuse) {
    if (S.mods.length && S.idx >= S.mods.length) S.idx = 0;
    const spec = current();
    if (!spec) {
      pbody.innerHTML = "";
      delete pbody.dataset.rendered;
      pbody.style.height = "";
      paintDots();
      paintActive();
      return;
    }
    const snap = I.store.get(spec.id) || {};
    // 同一模块的常规刷新：复用已有 DOM（保留正在旋转的环礁 SVG 与动画相位）
    if (
      reuse &&
      spec.id === "agents" &&
      typeof spec.patch === "function" &&
      pbody.dataset.rendered === "agents" &&
      pbody.querySelector(".agent-list")
    ) {
      try {
        spec.patch(pbody, { data: snap.data, snap });
      } catch (e) {
        I.log(`patch(agents) 异常：${e && e.message ? e.message : e}`);
      }
      paintDots();
      paintActive();
      if (S.hoverAgent && spec.id === "agents") setAgentHighlight(S.hoverAgent);
      return;
    }
    pbody.innerHTML = I.frame.card(spec);
    pbody.dataset.rendered = spec.id;
    // 打开额度页时立刻拉一次最新快照，不让用户等 30s 轮询；5s 内只踢一次，避免快照回流死循环
    if (spec.id === "quota" && Date.now() - quotaKickAt > 5000) {
      quotaKickAt = Date.now();
      I.store.refresh("quota");
    }
    paintDots();
    paintActive();
    if (S.hoverAgent && spec.id === "agents") setAgentHighlight(S.hoverAgent);
    if (typeof spec.onMount === "function") {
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
    if (vertical()) {
      const h = S.railH;
      S.drawerH = h;
      if (forceSize || oldH !== h) syncSize();
      return;
    }
    const h = measureDrawerH();
    if (!h) return;
    S.drawerH = h;
    drawer.style.height = `${h}px`;
    if (forceSize || oldH !== h) syncSize();
  }

  /** 展开态：竖排轨道高度跟着统一最大面板内容长高（夹在 收起基线 ~ RAIL_MAX），再按新高度定面板 */
  function fitRailToPanel() {
    const base = S.railBase || RAIL_MIN;
    S.railH = clamp(Math.ceil(36 + (S.contentH || 0)), base, RAIL_MAX);
    bar.style.height = `${S.railH}px`;
    layoutPanel(true);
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
      renderPanel();
      layoutPanel(false);
      if (vertical()) {
        fitRailToPanel();
        drawer.style.width = `${DRAWER_W}px`;
      } else {
        S.drawerH = measureDrawerH();
        drawer.style.height = `${S.drawerH}px`;
      }
      syncSize();
      return;
    }

    S.expanded = false;
    island.dataset.mode = "quiet";
    drawer.setAttribute("aria-hidden", "true");
    if (vertical()) {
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
    setAgentHighlight(null);
    paintActive();
    S.closeTimer = setTimeout(() => {
      S.closeTimer = 0;
      if (S.expanded) return;
      S.windowOpen = false;
      syncSize();
    }, DRAWER_MS + 24);
  }

  /** 当前页内容变了（切页 / 快照刷新 / 配置变化）后重新量高：顶边改抽屉高度，竖排改轨道高度 */
  function relayout() {
    if (!S.expanded) {
      syncSize();
      return;
    }
    if (vertical()) {
      const oldRh = S.railH;
      layoutPanel(true);
      fitRailToPanel();
      if (oldRh !== S.railH) syncSize();
      return;
    }
    const oldH = S.drawerH;
    layoutPanel(true);
    syncDrawerHeight(oldH, false);
  }

  let pageTimer = 0;

  function queueHeight(delay) {
    clearTimeout(pageTimer);
    pageTimer = setTimeout(() => {
      pageTimer = 0;
      if (!S.expanded) return;
      relayout();
    }, delay == null ? 80 : delay);
  }

  function goto(idx) {
    const n = S.mods.length;
    if (!n) return;
    S.idx = ((idx % n) + n) % n;
    S.hoverAgent = null;
    if (S.expanded) {
      renderPanel();
      crossfade();
      queueHeight(80);
    } else {
      paintDots();
    }
  }

  function switchTo(i, agent) {
    if (i < 0 || i >= S.mods.length) return;
    if (i === S.idx) {
      if (agent !== undefined) setAgentHighlight(agent);
      return;
    }
    S.idx = i;
    S.hoverAgent = agent || null;
    if (S.expanded) {
      renderPanel();
      crossfade();
      queueHeight(80);
      I.log(`hover-switch → ${S.mods[i].id}`);
    } else {
      paintDots();
      paintActive();
    }
  }

  /** 点击条目：展开并看这一页；不锁死收起，鼠标离开后仍按设定延迟自动合上 */
  function gotoModule(id) {
    const i = idxOf(id);
    if (i < 0) {
      I.log(`长条条目 ${id} 没有对应面板页（模块可能被关掉了）`);
      return;
    }
    S.idx = i;
    S.hoverAgent = null;
    S.suppressHover = false;
    S.hoverSuppressUntil = 0;
    if (!S.expanded) {
      setExpanded(true, `goto ${id}`);
      return;
    }
    renderPanel();
    crossfade();
    queueHeight(80);
  }

  /* 高度按当前页内容算（夹在 220~460；竖排时夹在轨道高度内；每「模块+宽度」缓存） */
  function panelInner() {
    const cs = getComputedStyle(panel);
    const ps = getComputedStyle(pbody);
    const pad =
      (parseFloat(cs.paddingLeft) || 0) +
      (parseFloat(cs.paddingRight) || 0) +
      (parseFloat(ps.paddingLeft) || 0) +
      (parseFloat(ps.paddingRight) || 0);
    const base = vertical() ? DRAWER_W : S.w;
    return Math.max(180, base - pad);
  }

  /* 统一面板高度（V3.1 任务 2）：所有已启用模块共用 max(自然内容高度)，
   * 上限夹在工作区高度 - BAR_H - 48；超长单页内部滚动。
   * 高度按「模块+宽度+上限」缓存，只在首帧 / 宽度变化 / 模块启停 / 首次拿到数据时重算。 */
  function panelCapH() {
    const avail = (window.screen && window.screen.availHeight) || 900;
    return Math.max(PANEL_MIN, Math.min(PANEL_MAX, Math.round(avail - BAR_H - 48)));
  }

  function panelMaxH() {
    if (vertical()) {
      const avail = (window.screen && window.screen.availHeight) || 900;
      return Math.max(170, Math.min(RAIL_MAX - 36, Math.round(avail - 48)));
    }
    return panelCapH();
  }
  function panelMinH() {
    return vertical() ? Math.min(PANEL_MIN, panelMaxH()) : PANEL_MIN;
  }

  function naturalHeight(spec, width, maxH, minH, force) {
    const key = `${spec.id}|${Math.round(width)}|${Math.round(maxH)}`;
    if (!force && HEIGHTS.has(key)) return HEIGHTS.get(key);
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
    HEIGHTS.set(key, rec);
    return rec;
  }

  function measurePanel(force) {
    const width = panelInner();
    const maxH = panelMaxH();
    const minH = panelMinH();
    let maxContent = minH;
    let curRaw = 0;
    const cur = current();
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
    const spec = current();
    const maxH = panelMaxH();
    const scroll = !!spec && (!!spec.noMeasure || S.rawH > maxH);
    pbody.classList.toggle("scroll", scroll);
    if (S.expanded) pbody.style.height = `${S.contentH}px`;
    panel.classList.toggle("scrollable", scroll && pbody.scrollHeight > pbody.clientHeight + 1);
  }

  /* ── 事件：悬停即看 + 离开自动合上 ───────────────────── */
  function hoverTarget(e) {
    const t = e.target && e.target.closest ? e.target : null;
    if (!t || !bar.contains(t)) return null;
    const agb = t.closest(".agb[data-agent]");
    if (agb) return { id: "agents", agent: agb.dataset.agent, key: `ag:${agb.dataset.agent}` };
    if (t.closest(".agbs") || t.closest(".agn")) return { id: "agents", agent: null, key: "agents" };
    const bi = t.closest(".bi[data-item]");
    if (bi) {
      const id = bi.dataset.item;
      return { id, agent: null, key: `bi:${id}` };
    }
    return null;
  }

  function scheduleHoverExpand(id, agent) {
    if (S.expanded || S.fullscreen) return;
    if (Date.now() < S.hoverSuppressUntil) return;
    clearTimeout(S.hoverTimer);
    S.hoverTimer = setTimeout(() => {
      S.hoverTimer = 0;
      if (S.expanded || drag || S.fullscreen) return;
      if (id) {
        const i = idxOf(id);
        if (i >= 0) {
          S.idx = i;
          S.hoverAgent = agent || null;
        }
      }
      setExpanded(true, id ? `hover:${id}` : "hover");
    }, expandMs());
  }

  /** 合上前的唯一判据：光标真的不在岛上了（系统光标坐标复核）+ 菜单 / 翻译进行中不打扰 */
  function scheduleCollapse(delay) {
    if (S.holdOpen) return; // 仅调试钩子可固定展开态
    clearTimeout(S.leaveTimer);
    const wait = delay == null ? closeMs() : delay;
    S.leaveTimer = setTimeout(async () => {
      S.leaveTimer = 0;
      if (S.holdOpen) return;
      if (!S.expanded || drag) return;
      if (menuEl) return; // 菜单开着：别合
      if (pbody.querySelector(".sh-tr .dim")) {
        // 截图正在翻译：等它译完再判
        scheduleCollapse(900);
        return;
      }
      let inside = false;
      try {
        inside = await I.invoke("cursor_inside");
      } catch (e) {
        I.log(`collapse check 失败：${e}`);
      }
      if (S.holdOpen) return;
      if (!S.expanded || drag) return;
      if (inside) {
        // 光标其实还在岛上（DOM 的 pointerleave 可能是重绘触发的假信号）
        scheduleCollapse(closeMs());
        return;
      }
      setExpanded(false, "leave");
    }, wait);
  }

  bar.addEventListener("pointerenter", () => {
    clearTimeout(S.leaveTimer);
    if (drag || S.suppressHover || S.fullscreen) return;
    if (!S.expanded) {
      if (S.hoverKey) return;
      scheduleHoverExpand(null);
    }
  });

  bar.addEventListener("pointerover", (e) => {
    if (drag || S.fullscreen) return;
    const tg = hoverTarget(e);
    if (!tg) {
      if (S.suppressHover) return;
      S.hoverKey = null;
      if (!S.expanded) {
        scheduleHoverExpand(null);
      } else {
        clearTimeout(S.hoverSwitchTimer);
        S.hoverSwitchTimer = 0;
        if (S.hoverAgent) setAgentHighlight(null);
      }
      return;
    }
    S.suppressHover = false;
    if (tg.key === S.hoverKey) return;
    S.hoverKey = tg.key;

    if (!S.expanded) {
      scheduleHoverExpand(tg.id, tg.agent);
      return;
    }

    clearTimeout(S.hoverSwitchTimer);
    S.hoverSwitchTimer = 0;
    const i = idxOf(tg.id);
    if (i < 0) {
      if (S.hoverAgent) setAgentHighlight(null);
      return;
    }
    if (i === S.idx) {
      if (tg.id === "agents") setAgentHighlight(tg.agent);
      else if (S.hoverAgent) setAgentHighlight(null);
      return;
    }
    S.hoverSwitchTimer = setTimeout(() => {
      S.hoverSwitchTimer = 0;
      switchTo(i, tg.id === "agents" ? tg.agent : null);
    }, switchMs());
  });

  bar.addEventListener("pointerleave", () => {
    clearTimeout(S.hoverTimer);
    S.hoverTimer = 0;
    clearTimeout(S.hoverSwitchTimer);
    S.hoverSwitchTimer = 0;
    S.hoverKey = null;
    S.suppressHover = false;
    if (S.expanded) scheduleCollapse(closeMs());
  });

  shell.addEventListener("pointerenter", () => clearTimeout(S.leaveTimer));
  shell.addEventListener("pointerleave", () => {
    if (S.expanded) scheduleCollapse(closeMs());
  });

  bar.addEventListener("click", (e) => {
    if (S.suppressClick) return;
    if (e.target.closest("#collapse")) return;
    const base = S.lastClickTarget || e.target;
    S.lastClickTarget = null;

    const pill = base.closest(".agb");
    if (pill) {
      gotoModule("agents");
      return;
    }

    const msg = base.closest(".agn");
    if (msg) {
      if (msg.dataset.agent) focusApp(msg.dataset.agent);
      else gotoModule("agents");
      return;
    }

    const item = base.closest("[data-item]");
    if (item) {
      gotoModule(item.dataset.item);
      return;
    }
    // 点长条空白处：没展开时展开面板；已展开时不锁死，离开后自动合上
    if (!S.expanded && S.mods.length) {
      renderPanel();
      setExpanded(true, "click bar");
    }
  });

  collapseBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    S.suppressHover = true;
    S.hoverSuppressUntil = Date.now() + 500;
    setExpanded(false, "collapse 键");
  });

  // 底部极简页签：点一下直达对应模块（同样不钉住，离开自动收起）
  dots.addEventListener("click", (e) => {
    const b = e.target.closest("[data-page]");
    if (!b) return;
    e.stopPropagation();
    const i = Number(b.dataset.page);
    if (!Number.isFinite(i)) return;
    if (!S.expanded) {
      S.idx = i;
      setExpanded(true, "dot");
      return;
    }
    if (i === S.idx) return;
    switchTo(i, null);
  });

  // 顶栏/轨道滚轮切页（仅展开态）
  let wheelAt = 0;
  bar.addEventListener(
    "wheel",
    (e) => {
      if (!S.expanded) return;
      const d = Math.abs(e.deltaY) > Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      if (!d) return;
      e.preventDefault();
      const now = Date.now();
      if (now - wheelAt < 140) return;
      wheelAt = now;
      goto(S.idx + (d > 0 ? 1 : -1));
    },
    { passive: false }
  );

  /* ── 跳到应用窗口 / 菜单 ── */
  function focusApp(app) {
    I.invoke("focus_app", { app })
      .then((msg) => I.log(`focus：${msg}`))
      .catch((err) => I.log(`focus_app 失败 ${app}：${err}`));
  }

  let menuEl = null;

  function closeMenu() {
    if (menuEl && menuEl.parentNode) menuEl.parentNode.removeChild(menuEl);
    menuEl = null;
    document.querySelectorAll(".agent-row.menu-open").forEach((n) => n.classList.remove("menu-open"));
    document.querySelectorAll(".phead .more.menu-open").forEach((n) => n.classList.remove("menu-open"));
  }
  const closeRowMenu = closeMenu;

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
    closeMenu();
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
    menuEl = m;
    if (rowEl) rowEl.classList.add("menu-open");
    if (rowEl) placeMenu(m, rowEl, true);
  }

  function openModMenu(id, btn) {
    closeMenu();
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
    menuEl = m;
    if (btn) btn.classList.add("menu-open");
    if (btn) placeMenu(m, btn, true);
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
      focusApp(app);
      return;
    }

    closeMenu();
    I.store.refresh("agents");
  }

  async function modAct(act, id) {
    closeMenu();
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
      menuEl &&
      !e.target.closest(".row-menu") &&
      !e.target.closest("[data-row-more]") &&
      !e.target.closest("[data-mod-more]")
    ) {
      closeMenu();
    }
  });

  document.addEventListener("click", (e) => {
    const btn = e.target.closest("[data-row-act]");
    if (btn && menuEl) {
      e.stopPropagation();
      rowAct(btn.dataset.rowAct, menuEl.dataset.app);
      return;
    }
    const modBtn = e.target.closest("[data-mod-act]");
    if (modBtn && menuEl) {
      e.stopPropagation();
      modAct(modBtn.dataset.modAct, menuEl.dataset.mod);
    }
  });

  /* 面板里的按钮：框架统一生成，壳统一接（data-clip / data-go / data-cal-* / retry / more） */
  pbody.addEventListener("click", async (e) => {
    const openSearch = e.target.closest("[data-open-search]");
    if (openSearch) {
      e.stopPropagation();
      I.invoke("search_open", { q: "" }).catch((err) => I.log(`开搜索窗失败：${err}`));
      return;
    }
    const clipSearch = e.target.closest("[data-search-clip]");
    if (clipSearch) {
      e.stopPropagation();
      try {
        const text = await I.invoke("clip_text");
        await I.invoke("search_open", { q: String(text || "").trim().slice(0, 120) });
      } catch (err) {
        I.log(`搜剪贴板失败：${err}`);
        clipSearch.textContent = "剪贴板里没文字";
        setTimeout(() => (clipSearch.textContent = "搜剪贴板"), 1600);
      }
      return;
    }

    const calShift = e.target.closest("[data-cal-shift]");
    if (calShift) {
      e.stopPropagation();
      try {
        await I.invoke("calendar_shift", { delta: Number(calShift.dataset.calShift) || 0 });
        I.store.refresh("calendar");
      } catch (err) {
        I.log(`日历翻月失败：${err}`);
      }
      return;
    }
    const calReset = e.target.closest("[data-cal-reset]");
    if (calReset) {
      e.stopPropagation();
      try {
        await I.invoke("calendar_reset");
        I.store.refresh("calendar");
      } catch (err) {
        I.log(`日历回今天失败：${err}`);
      }
      return;
    }

    const tmrBtn = e.target.closest("[data-tmr]");
    if (tmrBtn) {
      e.stopPropagation();
      if (!tmrBtn.disabled) {
        if (I.timer && I.timer.act) I.timer.act(tmrBtn.dataset.tmr, tmrBtn.dataset.kind);
      }
      return;
    }

    const modMore = e.target.closest("[data-mod-more]");
    if (modMore) {
      e.stopPropagation();
      openModMenu(modMore.dataset.modMore, modMore);
      return;
    }

    const more = e.target.closest("[data-row-more]");
    if (more) {
      e.stopPropagation();
      openRowMenu(more.dataset.rowMore, more.closest(".row"));
      return;
    }

    const go = e.target.closest("[data-go]");
    if (go) {
      e.stopPropagation();
      const app = go.dataset.go;
      const need = go.dataset.need || "";
      go.disabled = true;
      if (need.startsWith("mod:")) {
        gotoModule(need.slice(4));
        go.disabled = false;
        return;
      }
      go.textContent = "叫窗口…";
      try {
        const msg = await I.invoke("ack_agent", { app, needId: go.dataset.need });
        I.log(`去处理 ${app}：${msg}`);
        go.className = "ok";
        go.textContent = "已切过去";
      } catch (err) {
        I.log(`去处理失败 ${app}：${err}`);
        go.disabled = false;
        go.textContent = "去处理";
      }
      I.store.refresh("agents");
      return;
    }

    const hd = e.target.closest(".hdot[data-health]");
    if (hd) {
      e.stopPropagation();
      gotoModule(hd.dataset.health);
      return;
    }

    const appr = e.target.closest("[data-appr-act]");
    if (appr) {
      e.stopPropagation();
      const decision = appr.dataset.apprAct || "fallback";
      const approvalId = appr.dataset.apprId || "";
      const app = appr.dataset.app || "";
      const pid = appr.dataset.pid ? Number(appr.dataset.pid) : null;
      const project = appr.dataset.project || null;
      const card = appr.closest(".agent-appr-card");
      if (card) card.querySelectorAll("button").forEach((b) => (b.disabled = true));
      try {
        const msg = await I.invoke("resolve_agent_approval", {
          approvalId,
          decision,
          reason: null,
          app,
          pid,
          project,
        });
        I.log(`岛内审批：${msg}`);
      } catch (err) {
        I.log(`岛内审批失败：${err}`);
        if (card) card.querySelectorAll("button").forEach((b) => (b.disabled = false));
      }
      return;
    }

    const openAgentPrefs = e.target.closest("[data-open-agent-prefs]");
    if (openAgentPrefs) {
      e.stopPropagation();
      I.invoke("prefs_open", { page: "agents" }).catch((err) => I.log(`打开 Agent 设置失败：${err}`));
      return;
    }

    const openQuotaPrefs = e.target.closest("[data-open-quota-prefs]");
    if (openQuotaPrefs) {
      e.stopPropagation();
      I.invoke("prefs_open", { page: "quota" }).catch((err) => I.log(`打开额度设置失败：${err}`));
      return;
    }

    const qRefresh = e.target.closest("[data-quota-refresh]");
    if (qRefresh) {
      e.stopPropagation();
      qRefresh.disabled = true;
      qRefresh.textContent = "刷新中…";
      I.invoke("quota_refresh")
        .catch((err) => I.log(`刷新额度失败：${err}`))
        .finally(() => {
          qRefresh.disabled = false;
          qRefresh.textContent = "刷新";
        });
      return;
    }

    const histBtn = e.target.closest("[data-agent-hist-toggle]");
    if (histBtn) {
      e.stopPropagation();
      if (I.toggleAgentHistory) I.toggleAgentHistory();
      I.invoke("refresh_module", { id: "agents" }).catch(() => {});
      return;
    }

    const subRow = e.target.closest(".agent-sub-row");
    if (subRow) {
      e.stopPropagation();
      const app = subRow.dataset.app || "";
      const pid = subRow.dataset.pid ? Number(subRow.dataset.pid) : null;
      const project = subRow.dataset.project || null;
      if (app) {
        I.invoke("focus_agent_session", { app, pid, project })
          .then((msg) => I.log(`精准跳窗：${msg}`))
          .catch((err) => I.log(`精准跳窗失败 ${app}：${err}`));
      }
      return;
    }

    const row = e.target.closest(".agent-row");
    if (row && !e.target.closest("[data-row-act]")) {
      e.stopPropagation();
      if (row.dataset.app) {
        const proj = row.dataset.project || null;
        if (proj) {
          I.invoke("focus_agent_session", { app: row.dataset.app, pid: null, project: proj })
            .then((msg) => I.log(`focus：${msg}`))
            .catch(() => focusApp(row.dataset.app));
        } else {
          focusApp(row.dataset.app);
        }
      }
      return;
    }

    const retry = e.target.closest("[data-act='retry']");
    if (retry) {
      e.stopPropagation();
      I.store.refresh(retry.dataset.id);
      return;
    }
  });

  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      S.suppressHover = true;
      S.hoverSuppressUntil = Date.now() + 400;
      setExpanded(false, "Esc");
    } else if (e.key === "ArrowLeft") {
      goto(S.idx - 1);
    } else if (e.key === "ArrowRight") {
      goto(S.idx + 1);
    }
  });

  // NOACTIVATE 下拿不到键盘焦点，右键先顶替主题开关（设置窗有正式入口）
  bar.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    I.theme.toggle();
    renderPanel();
  });

  /* ── 快照变化 → 重绘 ─────────────────────────────────── */
  let measureTimer = 0;
  function scheduleMeasure() {
    if (measureTimer) return;
    measureTimer = setTimeout(() => {
      measureTimer = 0;
      if (!S.expanded) return;
      relayout();
    }, 150);
  }

  I.store.subscribe((id) => {
    if (id === null) {
      S.mods = activeModules();
      if (S.mods.length && S.idx >= S.mods.length) S.idx = 0;
      S.ready = new Set(
        S.mods.filter((m) => I.store.statusOf(m.id) === "ok").map((m) => m.id)
      );
      HEIGHTS.clear();
      renderBar();
      renderPanel();
      layoutPanel(true);
      if (S.expanded) {
        if (vertical()) {
          fitRailToPanel();
        } else {
          S.drawerH = measureDrawerH();
          drawer.style.height = `${S.drawerH}px`;
        }
        syncSize();
      }
      return;
    }
    // 任意模块首次 loading → 有数据：它可能把统一最大高度撑高，重算一次（日常刷新命中缓存不动窗口）
    const snap = I.store.get(id);
    if (snap && snap.status === "ok" && !S.ready.has(id)) {
      S.ready.add(id);
      forgetHeights(id);
      if (S.expanded) scheduleMeasure();
    }
    const cur = current();
    if (cur && cur.id === id) {
      forgetHeights(id);
      renderPanel(true);
      scheduleMeasure();
    }
    if (bar.querySelector(`.bi[data-item="${id}"]`)) renderBar();
  });

  /* ── 配置联动：主题 / 语言 / 外观 / 停靠边 ─────────────── */
  async function applyConfig(why) {
    await I.cfg.load();
    I.theme.apply();
    if (I.i18n) I.i18n.refresh();
    if (I.appearance) I.appearance.apply();
    const want = normalizeEdge((I.cfg.get().window || {}).edge);
    // 缩放是页面级 zoom（异步），等一帧再量尺寸，避免拿旧视口数值
    await new Promise((r) => setTimeout(r, 60));
    if (want !== island.dataset.edge) {
      applyEdge(want, why || "cfg");
    } else {
      HEIGHTS.clear();
      if (vertical()) measureRail();
      else measureBar();
      if (S.expanded) relayout();
      syncSize();
    }
    if (why === "cfg" || why === "boot") {
      try {
        await I.store.reloadCatalog();
      } catch (e) {
        I.log(`reloadCatalog 失败：${e}`);
        S.mods = activeModules();
        renderBar();
        renderPanel();
        layoutPanel(true);
        if (S.expanded) {
          if (!vertical()) {
            S.drawerH = measureDrawerH();
            drawer.style.height = `${S.drawerH}px`;
          }
          syncSize();
        }
      }
    }
  }

  /* ── 拖文件 / 图片到长条上 → 存入剪贴板中转站（方案 §2 / §3.3）── */
  let dropHintEl = null;
  function dropHint(show, n) {
    if (!dropHintEl) {
      dropHintEl = document.createElement("div");
      dropHintEl.className = "drop-hint";
      shell.appendChild(dropHintEl);
    }
    dropHintEl.innerHTML = `<b>存入剪贴板中转站</b>${
      n ? `<span>${n} 个文件</span>` : ""
    }`;
    dropHintEl.classList.toggle("on", !!show);
    shell.classList.toggle("dropping", !!show);
  }

  function setupDrop() {
    const type = window.__TAURI__ && window.__TAURI__.webview ? window.__TAURI__.webview : null;
    const wv = type && type.getCurrentWebview ? type.getCurrentWebview() : null;
    if (!wv || typeof wv.onDragDropEvent !== "function") {
      I.log("拖放事件不可用（当前环境没有 Tauri webview）");
      return;
    }
    let lastN = 0;
    wv.onDragDropEvent(async (ev) => {
      const p = (ev && ev.payload) || ev || {};
      const kind = p.type;
      if (kind === "enter" || kind === "over") {
        lastN = Array.isArray(p.paths) ? p.paths.length : 0;
        if (kind === "enter") S.suppressHover = true;
        clearTimeout(S.hoverTimer);
        S.hoverTimer = 0;
        dropHint(true, lastN);
        return;
      }
      if (kind === "leave") {
        lastN = 0;
        dropHint(false, 0);
        return;
      }
      if (kind === "drop") {
        const paths = Array.isArray(p.paths) ? p.paths : [];
        dropHint(false, 0);
        S.suppressHover = true;
        S.hoverSuppressUntil = Date.now() + 800;
        if (!paths.length) return;
        try {
          const msg = await I.invoke("stash_add_files", { paths, source: "拖入" });
          I.log(`拖入中转站：${msg}`);
          if (I.toast) I.toast(`${msg} · 按 Alt+V 查看`);
          I.store.refresh("tray");
        } catch (err) {
          I.log(`拖入中转站失败：${err}`);
          if (I.toast) I.toast(`没存进去：${err}`);
        }
      }
    });
  }

  /* ── 启动 ─────────────────────────────────────────────── */
  async function boot() {
    await I.cfg.load();
    I.theme.apply();
    if (I.i18n) I.i18n.refresh();
    if (I.appearance) I.appearance.apply();
    const e0 = normalizeEdge((I.cfg.get().window || {}).edge);
    island.dataset.edge = e0;
    island.dataset.docked = e0 === "top" ? "1" : "0";
    I.clock.subscribe((now) => pumpLive(now));

    if (I.listen) {
      I.listen("atoll://goto", (ev) => {
        if (typeof ev.payload === "string") gotoModule(ev.payload);
      });

      I.listen("atoll://cfg-changed", () => {
        applyConfig("cfg");
      });

      I.listen("atoll://fullscreen", (ev) => {
        S.fullscreen = !!(ev.payload && ev.payload.on);
        if (S.fullscreen && S.expanded) setExpanded(false, "fullscreen");
      });
    }
    setupDrop();
    I.cfg.subscribe(() => {
      if (I.i18n) I.i18n.refresh();
      if (I.appearance) I.appearance.apply();
    });

    try {
      await I.store.boot();
    } catch (e) {
      I.log(`store boot 失败：${e}`);
    }

    S.mods = activeModules();
    I.log(`模块 ${S.mods.map((m) => m.id).join(",")}`);
    I.log(`edge=${e0} 长条左 ${JSON.stringify(I.cfg.get().bar.left)} 右 ${JSON.stringify(I.cfg.get().bar.right)}`);

    renderBar();
    renderPanel();
    layoutPanel(true);

    island.dataset.mode = "quiet";
    try {
      await I.invoke("set_atoll_size", { width: winW() * zoom(), height: winH() * zoom() });
    } catch (e) {
      I.log(`首帧 set_atoll_size 失败：${e}`);
    }
    // 以系统真实落位为准同步停靠边（换过显示器 / 分辨率时后端会纠正）
    try {
      const r = await I.invoke("atoll_rect");
      if (r && !Array.isArray(r) && r.edge && normalizeEdge(r.edge) !== island.dataset.edge) {
        applyEdge(r.edge, "boot");
      } else {
        syncSize();
      }
    } catch (e) {
      I.log(`首帧 atoll_rect 失败：${e}`);
    }
    try {
      await I.invoke("show_atoll");
    } catch (e) {
      I.log(`show_atoll 失败：${e}`);
      island.style.visibility = "visible";
    }
  }

  window.addEventListener("error", (e) => I.log(`JSERROR ${e.message} @${e.filename}:${e.lineno}`));

  /* 开发钩子：preview.html 用它直接展开到某一页（岛上不会有人调） */
  I.shell = {
    pin() {
      S.holdOpen = true;
    },
    unpin() {
      S.holdOpen = false;
    },
    expand(idx) {
      if (typeof idx === "number" && idx >= 0) S.idx = idx;
      S.suppressHover = false;
      if (!S.expanded) {
        setExpanded(true);
        // 面板按当前页高重新撑轨（首帧在 setExpanded 内部已算过一次，这里再兜一次异步入库后的高度）
        setTimeout(() => {
          if (S.expanded) relayout();
        }, 120);
        return;
      }
      renderPanel();
      queueHeight(80);
    },
    collapse() {
      setExpanded(false, "shell.collapse");
    },
    setEdge(e) {
      applyEdge(e, "preview");
    },
    state: () => ({
      expanded: S.expanded,
      holdOpen: S.holdOpen,
      idx: S.idx,
      mod: current() ? current().id : "",
      w: S.w,
      railH: S.railH,
      drawerH: S.drawerH,
      winW: winW(),
      winH: winH(),
      edge: edge(),
      docked: docked(),
    }),
  };

  // 自动化截图 / 测试专用：固定展开态，不影响正常悬停离开自动收起，也不弹任何提示文案
  window.__atollTest = {
    setHold(on) {
      S.holdOpen = !!on;
      if (!S.holdOpen && S.expanded && !shell.matches(":hover")) scheduleCollapse(closeMs());
      return S.holdOpen;
    },
    get holdOpen() {
      return S.holdOpen;
    },
  };

  boot();
})(window.Atoll);