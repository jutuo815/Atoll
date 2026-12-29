/* Atoll 壳 · 长条 / 轨道：条目渲染、尺寸测量、贴边切换（shell 拆分产物） */
(function (I) {
  const B = I.__shell;
  const C = B.consts;
  const S = B.S;
  const R = B.refs;
  const f = B.f;
  const { island, bar, drawer, drawerInner, panel, pbody, dots, collapseBtn, lead } = R;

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

  /** 把 itemHtml 的输出解析成单个 .bi 节点（不动其它已有节点） */
  function makeBi(id) {
    const html = itemHtml(id);
    if (!html) return null;
    const tpl = document.createElement("template");
    tpl.innerHTML = html.trim();
    return tpl.content.firstElementChild;
  }

  /** 渲染一段条目：有 syncBar 的条目保留持久节点（动画相位不被打断），其余按原行为重建；最后按配置顺序排好 */
  function syncSeg(segEl, ids) {
    if (!segEl) return;
    const keep = [];
    (ids || [])
      .filter((id) => I.store.isEnabled(id))
      .forEach((id) => {
        const spec = I.registry.get(id);
        if (!spec || !spec.barItem) return;
        let bi = segEl.querySelector(`:scope > .bi[data-item="${id}"]`);
        if (bi && typeof spec.syncBar === "function") {
          bi.title = spec.title;
          const snap = I.store.get(id);
          try {
            spec.syncBar(bi, { data: snap.data, snap, esc: I.esc, hhmm: I.hhmm });
          } catch (e) {
            I.log(`syncBar ${id} 异常 ${e && e.message}`);
          }
        } else if (bi) {
          const fresh = makeBi(id);
          if (!fresh) {
            bi.remove();
            return;
          }
          bi.replaceWith(fresh);
          bi = fresh;
        } else {
          bi = makeBi(id);
          if (!bi) return;
        }
        keep.push(bi);
      });
    [...segEl.children].forEach((el) => {
      if (!keep.includes(el)) el.remove();
    });
    keep.forEach((el, i) => {
      if (segEl.children[i] !== el) segEl.insertBefore(el, segEl.children[i] || null);
    });
  }

  function renderBar() {
    const cfg = I.cfg.get();
    renderAgentLead();
    syncSeg(I.el("bar-left"), cfg.bar.left);
    syncSeg(I.el("bar-right"), cfg.bar.right);
    collapseBtn.title = "收起";
    f.pumpLive();
    f.paintActive();
    if (f.vertical()) f.measureRail();
    else f.measureBar();
    f.syncSize();
    if (!S.shown) {
      S.shown = true;
      document.fonts.ready.then(() => {
        if (f.vertical()) f.measureRail();
        else f.measureBar();
        f.syncSize();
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
    const cur = S.expanded && f.current() ? f.current().id : "";
    bar.querySelectorAll(".bi[data-item]").forEach((el) => {
      el.classList.toggle("active", !!cur && el.dataset.item === cur);
    });
  }

  /** 顶边：宽度跟着内容走（变宽立刻动；变窄等 SHRINK_AFTER 且窄过 SHRINK_SLACK） */
  function measureBar() {
    if (f.vertical()) return;
    const cs = getComputedStyle(bar);
    const gap = parseFloat(cs.columnGap) || 0;
    const pad = (parseFloat(cs.paddingLeft) || 0) + (parseFloat(cs.paddingRight) || 0);
    const all = [...bar.children];
    if (!all.length) return;

    const content =
      all.reduce((a, el) => a + (el.classList.contains("spring") ? 0 : el.getBoundingClientRect().width), 0) +
      gap * Math.max(0, all.length - 1) +
      pad;
    const need = Math.min(C.W_MAX, Math.max(C.W_MIN, Math.ceil(content) + 2));

    if (need > S.w) {
      clearTimeout(S.shrinkTimer);
      S.shrinkTimer = 0;
      f.applyWidth(need, `内容 ${Math.round(content)}px`);
      return;
    }
    if (need < S.w - C.SHRINK_SLACK && !S.shrinkTimer) {
      S.shrinkTimer = setTimeout(() => {
        S.shrinkTimer = 0;
        if (f.vertical()) return;
        const cs2 = getComputedStyle(bar);
        const gap2 = parseFloat(cs2.columnGap) || 0;
        const pad2 = (parseFloat(cs2.paddingLeft) || 0) + (parseFloat(cs2.paddingRight) || 0);
        const all2 = [...bar.children];
        if (!all2.length) return;
        const again =
          all2.reduce((a, el) => a + (el.classList.contains("spring") ? 0 : el.getBoundingClientRect().width), 0) +
          gap2 * Math.max(0, all2.length - 1) +
          pad2;
        const want = Math.min(C.W_MAX, Math.max(C.W_MIN, Math.ceil(again) + 2));
        if (want < S.w - C.SHRINK_SLACK) f.applyWidth(want, `内容只剩 ${Math.round(again)}px`);
      }, C.SHRINK_AFTER);
    }
  }

  /** 竖排：轨道高度跟着条目数走（48px 宽，柱子自适应 240~560） */
  function measureRail() {
    if (!f.vertical()) return;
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
    const need = f.clamp(Math.ceil(content) + 2, C.RAIL_MIN, C.RAIL_MAX);
    S.railBase = need;
    const target = S.expanded ? f.clamp(Math.ceil(36 + S.rawH), need, C.RAIL_MAX) : need;
    const changed = target !== S.railH;
    S.railH = target;
    bar.style.height = `${target}px`;
    if (changed && S.expanded) {
      f.layoutPanel(true);
      f.syncDrawerHeight(undefined, true);
    }
  }

  function applyWidth(w, why) {
    if (f.vertical() || w === S.w) return;
    const from = S.w;
    S.w = w;
    I.log(`宽度 ${from} → ${w}px（${why}）`);
    B.HEIGHTS.clear();
    if (S.expanded) {
      f.layoutPanel(true);
      f.syncDrawerHeight(undefined, true);
    } else {
      f.syncSize();
    }
  }

  function syncSize(dockEdge, dockAnchor) {
    const w = f.winW() * f.zoom();
    const h = f.winH() * f.zoom();
    const key = `${Math.round(w * 10)}x${Math.round(h * 10)}${dockEdge ? `|${dockEdge}` : ""}`;
    // 只有后端确认成功才记 sentKey；失败保留原值，下次触发同尺寸时能重试
    if (key === S.sentKey || key === S.sendingKey) return;
    S.sendingKey = key;
    I.log(`size ${Math.round(w)}x${Math.round(h)}（${f.edge()} 壳 ${f.contentW()}x${f.contentH()}）`);
    const args = { width: w, height: h };
    if (dockEdge) {
      args.edge = dockEdge;
      args.anchor = typeof dockAnchor === "number" ? dockAnchor : 0.5;
    }
    I.invoke("set_atoll_size", args)
      .then(() => {
        if (S.sendingKey === key) S.sentKey = key;
      })
      .catch((e) => I.log(`SIZEERR ${String(e)}`))
      .finally(() => {
        if (S.sendingKey === key) S.sendingKey = "";
      });
  }

  /* ── 切换停靠边（顶 / 左 / 右）────────────────────────── */
  function applyEdge(next, why, dock) {
    const e = f.normalizeEdge(next);
    const changed = island.dataset.edge !== e;
    island.dataset.edge = e;
    island.dataset.docked = e === "top" ? "1" : "0";
    B.HEIGHTS.clear();
    if (changed) {
      drawer.style.height = "";
      drawer.style.width = "";
    }
    if (f.vertical()) {
      f.measureRail();
      if (S.expanded) {
        drawer.style.width = `${C.DRAWER_W}px`;
        f.fitRailToPanel();
      }
    } else {
      bar.style.height = "";
      if (changed) f.measureBar();
    }
    if (S.expanded) {
      f.renderPanel();
      f.layoutPanel(true);
      if (!f.vertical()) {
        S.drawerH = f.measureDrawerH();
        drawer.style.height = `${S.drawerH}px`;
      }
    }
    f.syncSize(dock && dock.edge, dock && dock.anchor);
    if (changed) I.log(`edge → ${e}${why ? "（" + why + "）" : ""}`);
  }

  /* 注册到 f */
  f.itemHtml = itemHtml;
  f.syncSeg = syncSeg;
  f.renderAgentLead = renderAgentLead;
  f.renderBar = renderBar;
  f.pumpLive = pumpLive;
  f.paintActive = paintActive;
  f.measureBar = measureBar;
  f.measureRail = measureRail;
  f.applyWidth = applyWidth;
  f.syncSize = syncSize;
  f.applyEdge = applyEdge;
})(window.Atoll);
