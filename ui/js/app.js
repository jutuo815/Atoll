/* Atoll · 壳（V2 灵动岛一体化）
 *
 * 这一层只做四件事，别的都交给模块：
 *   1. 长条：Agent（固定最左）+ 配置里的左/右条目 + 收起；可沿屏幕拖动（可跨屏）
 *   2. 一体化向下展开的抽屉：与长条共用 .shell 材质，高度动画 + 阴影安全留白 +
 *      贴顶（data-docked=1）/ 悬浮（data-docked=0）智能圆角
 *   3. 交互状态机：Hover-to-Switch（指哪看哪，180ms 首展 / 70ms 切页防抖 /
 *      钉住后 140ms 预览切换）+ 悬停/钉住/离开收起
 *   4. 把快照事件转成重绘
 *
 * 长条放什么不写死在 HTML 里：config.bar.left / config.bar.right 是条目 id 列表，
 * 条目由模块自己的 barItem() 画（见 js/core/registry.js）。
 */
(function (I) {
  const BAR_H = 40;
  const PAD_X = 12; // 左右阴影安全留白
  const PAD_BOTTOM = 16; // 底部阴影安全留白
  const PAD_TOP_FLOAT = 8; // 悬浮态顶部阴影留白（贴顶态为 0）
  const W_MIN = 320; // 最窄：去掉左右翻页热区后，正文更舒展
  const W_MAX = 760; // 最宽：长条上 Agent 词条多的时候别把岛拉成横贯全屏
  const PANEL_MIN = 220; // 短卡片不要留大片黑洞
  const PANEL_MAX = 460; // 长内容上限，超出由页面自己滚
  const SHRINK_SLACK = 16; // 内容比岛窄这么多才算「该收窄」
  const SHRINK_AFTER = 1200; // 而且要窄这么久才收——防一长一短来回闪
  const HOVER_EXPAND_MS = 180; // 收起态悬停满 180ms 才展开（防路过误触发）
  const HOVER_SWITCH_MS = 70; // 展开态切页防抖（快速扫过不连闪）
  const HOVER_SWITCH_PINNED_MS = 140; // 钉住态仍允许临时预览，稍慢一点
  const DRAWER_MS = 220; // 抽屉展开/收起动效时长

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
    windowOpen: false, // 窗口当前是否按展开高度撑着（收起动画期间保持，播完才缩）
    pinned: false,
    idx: 0,
    hoverTimer: 0, // 首次展开延迟
    hoverSwitchTimer: 0, // 展开态切页意图延迟
    leaveTimer: 0,
    closeTimer: 0, // 收起后延迟缩窗
    fadeTimer: 0,
    contentH: PANEL_MIN,
    rawH: 0, // 当前页未夹取的自然高度（> PANEL_MAX 时该页自己滚）
    drawerH: 0, // 目标抽屉高度（divider + panel）
    mods: [],
    w: W_MIN, // 全岛唯一宽度：长条和面板共用一个数
    shrinkTimer: 0,
    shown: false,
    suppressClick: false,
    hoverKey: null,
    hoverAgent: null, // 长条上正悬停的 Agent 应用名（联动高亮面板行）
    suppressHover: false, // 刚点了收起键：光标还停在长条上时不要立刻又 hover 展开
    lastClickTarget: null, // pointer capture 会把 click 的 target 重定向到 bar，记下按下时的真实条目
  };

  // 每个「模块 + 宽度」量过一次就记住：只有当前页内容/宽度变了才重量
  const HEIGHTS = new Map();

  // 等第一帧量完再露
  island.style.visibility = "hidden";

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
  function docked() {
    return island.dataset.docked !== "0";
  }
  function padTop() {
    return docked() ? 0 : PAD_TOP_FLOAT;
  }
  function winW() {
    return S.w + PAD_X * 2;
  }
  function winH() {
    return BAR_H + (S.windowOpen ? S.drawerH : 0) + padTop() + PAD_BOTTOM;
  }

  function syncSize() {
    const w = winW();
    const h = winH();
    I.log(`size ${w}x${h}（壳 ${S.w}x${BAR_H + (S.windowOpen ? S.drawerH : 0)}）`);
    I.invoke("set_atoll_size", { width: w, height: h }).catch((e) => I.log(`SIZEERR ${String(e)}`));
  }

  /* ── 长条 ─────────────────────────────────────────────── */
  /** 一个长条条目 = 一个模块的 barItem() 输出；没定义 barItem 的模块不上长条 */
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

  const AGENT_FALLBACK = `<span class="bi" data-item="agents" title="Agent 状态"><span class="agbs"><span class="agb"><span class="agb-core"><span class="ch">·</span></span>${I.mark}</span></span><span class="txt">静默中</span></span>`;

  function renderBar() {
    const cfg = I.cfg.get();
    // Agent 状态永远最左：它不进配置，也不受左右列表影响
    I.el("bar-lead").innerHTML = itemHtml("agents") || AGENT_FALLBACK;
    I.el("bar-left").innerHTML = (cfg.bar.left || []).map(itemHtml).join("");
    I.el("bar-right").innerHTML = (cfg.bar.right || []).map(itemHtml).join("");
    pumpLive();
    paintActive();
    measureBar();
    syncSize();
    // 第一帧先别露脸：这时快照可能还没到，露出来会先闪一下 320 的窄条
    if (!S.shown) {
      S.shown = true;
      document.fonts.ready.then(() => {
        measureBar();
        island.style.visibility = "visible";
      });
    }
  }

  /** 秒钟级更新：只有声明了 tickBar 的条目（时钟/天气倒计时之类）会被碰 */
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

  /** 展开态下：长条上当前展示的模块条目挂 .bi.active（胶囊底 + 底部短指示条） */
  function paintActive() {
    const cur = S.expanded && current() ? current().id : "";
    bar.querySelectorAll(".bi[data-item]").forEach((el) => {
      el.classList.toggle("active", !!cur && el.dataset.item === cur);
    });
  }

  /** 宽度跟着内容走：变宽立刻动；变窄要等 SHRINK_AFTER 且窄过 SHRINK_SLACK 才算 */
  function measureBar() {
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

  function applyWidth(w, why) {
    if (w === S.w) return;
    const from = S.w;
    S.w = w;
    I.log(`宽度 ${from} → ${w}px（${why}）`);
    HEIGHTS.clear(); // 宽度变了，卡片里的换行可能变了，高度得重量
    if (S.expanded) {
      layoutPanel(true);
      syncDrawerHeight(undefined, true);
    } else {
      syncSize();
    }
  }

  /* ── 拖拽：沿屏幕左右和上拖，松手后仍可再拖 ───────────── */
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
    I.log(`drag end at ${d.last ? d.last.join(",") : "?"}`);
    // 防误触：拖完松手浏览器还会补一个 click，压掉它
    S.suppressClick = true;
    setTimeout(() => {
      S.suppressClick = false;
    }, 0);
    if (d.pending) {
      const { dx, dy } = d.pending;
      d.pending = null;
      I.invoke("move_atoll_to", { x: d.ox + dx, y: d.oy + dy })
        .then((p) => persistWindow(p || d.last))
        .catch(() => persistWindow(d.last));
    } else {
      persistWindow(d.last);
    }
  }

  async function persistWindow(pos) {
    if (!pos) return;
    let px = Number(pos[0]) || 0;
    let py = Number(pos[1]) || 0;
    let dockedNow = false;
    try {
      const r = await I.invoke("atoll_rect");
      if (Array.isArray(r) && r.length) {
        px = Number(r[0]) || px;
        py = Number(r[1]) || py;
        dockedNow = r.length > 4 && Number(r[4]) > 0.5;
      }
    } catch (_) {}

    const wasDocked = docked();
    if (dockedNow) {
      island.dataset.docked = "1";
    } else {
      if (wasDocked) {
        // 刚从贴顶拖离：悬浮态会多出 8px 顶部阴影留白，窗口上移 8px 让外壳停在松手处
        try {
          const p2 = await I.invoke("move_atoll_to", { x: px, y: py - PAD_TOP_FLOAT });
          if (Array.isArray(p2) && p2.length) {
            px = Number(p2[0]) || px;
            py = Number(p2[1]) || py;
          }
        } catch (_) {}
      }
      island.dataset.docked = "0";
    }

    const cx = Math.round(px + winW() / 2);
    const cy = Math.round(py);
    await I.cfg.save({ window: { cx, cy } });
    I.log(`位置记成 cx=${cx} cy=${cy} docked=${dockedNow ? 1 : 0}（窗口宽 ${winW()}）`);
    syncSize();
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
      ox: 0,
      oy: 0,
      ready: false,
      moved: false,
      last: null,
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
        if (drag && Array.isArray(r)) {
          drag.ox = r[0];
          drag.oy = r[1];
          drag.ready = true;
        }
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
      // 拖拽中别让悬停展开把窗口拉回来
      clearTimeout(S.hoverTimer);
      S.hoverTimer = 0;
      I.log(`drag start（原点 ${drag.ox},${drag.oy}）`);
    }
    drag.pending = { dx, dy };
    if (drag.raf) return;
    drag.raf = requestAnimationFrame(() => {
      const d = drag;
      if (!d || !d.pending) return;
      d.raf = 0;
      const { dx: x, dy: y } = d.pending;
      d.pending = null;
      I.invoke("move_atoll_to", { x: d.ox + x, y: d.oy + y })
        .then((p) => {
          if (p) d.last = p;
        })
        .catch(() => {});
    });
  });

  bar.addEventListener("pointerup", endDrag);
  bar.addEventListener("pointercancel", endDrag);
  bar.addEventListener("lostpointercapture", endDrag);

  /* ── 面板 / 抽屉 ──────────────────────────────────────── */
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

  /** 只负责把当前页 HTML 塞进 pbody（不碰高度，高度由 layoutPanel/queueHeight 管） */
  function renderPanel() {
    if (S.mods.length && S.idx >= S.mods.length) S.idx = 0;
    const spec = current();
    if (!spec) {
      pbody.innerHTML = "";
      pbody.style.height = "";
      paintDots();
      paintActive();
      return;
    }
    pbody.innerHTML = I.frame.card(spec);
    paintDots();
    paintActive();
    // 悬停联动：重新渲染后把 Agent 行高亮补回来
    if (S.hoverAgent && spec.id === "agents") setAgentHighlight(S.hoverAgent);
    if (typeof spec.onMount === "function") {
      try {
        spec.onMount(pbody, { data: (I.store.get(spec.id) || {}).data, snap: I.store.get(spec.id) });
      } catch (e) {
        I.log(`onMount(${spec.id}) 抛错：${e && e.message ? e.message : e}`);
      }
    }
  }

  /** 长条悬停某颗 Agent 环礁时，面板里对应行微高亮 */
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

  /** 切页时轻量 cross-fade（130ms opacity 0.4 → 1） */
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

  /** 抽屉目标高度 = 分割线 + 面板上下内边距 + 当前页内容高。
   *  不读 offsetHeight：pbody 的 height 过渡期间 offsetHeight 拿到的是动画中间值，
   *  会让窗口尺寸先落到上一页的高度再半天才纠正。 */
  function measureDrawerH() {
    const cs = getComputedStyle(panel);
    const pad = (parseFloat(cs.paddingTop) || 0) + (parseFloat(cs.paddingBottom) || 0);
    const divEl = drawerInner.firstElementChild;
    const divH = divEl ? divEl.offsetHeight || 1 : 1;
    return Math.round(divH + pad + S.contentH);
  }

  /** 把抽屉当前应有的高度同步给抽屉（CSS 负责过渡）与窗口 */
  function syncDrawerHeight(oldH, forceSize) {
    if (!S.expanded) return;
    const h = measureDrawerH();
    if (!h) return;
    S.drawerH = h;
    drawer.style.height = `${h}px`;
    if (forceSize || oldH !== h) syncSize();
  }

  function setExpanded(next, why) {
    if (S.expanded === next) return;
    I.log(`setExpanded(${next})${why ? " ← " + why : ""}`);
    clearTimeout(S.closeTimer);
    S.closeTimer = 0;

    if (next) {
      S.expanded = true;
      S.windowOpen = true;
      island.dataset.mode = "busy";
      drawer.setAttribute("aria-hidden", "false");
      renderPanel();
      layoutPanel(false);
      S.drawerH = measureDrawerH();
      drawer.style.height = `${S.drawerH}px`;
      syncSize();
      return;
    }

    // 收起：抽屉高度/透明度过渡回去，窗口等动画播完再缩，避免生硬裁切
    S.expanded = false;
    island.dataset.mode = "quiet";
    drawer.setAttribute("aria-hidden", "true");
    drawer.style.height = "0px";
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

  let pageTimer = 0;

  /** 翻页时先换内容，80ms 防抖后再把高度平滑调到新页的尺寸 */
  function queueHeight(delay) {
    clearTimeout(pageTimer);
    pageTimer = setTimeout(() => {
      pageTimer = 0;
      if (!S.expanded) return;
      const oldH = S.drawerH;
      layoutPanel(true);
      syncDrawerHeight(oldH, false);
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

  /** 长条悬停切到某页（不改变钉住状态） */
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

  function gotoModule(id) {
    const i = idxOf(id);
    if (i < 0) {
      I.log(`长条条目 ${id} 没有对应面板页（模块可能被关掉了）`);
      return;
    }
    S.idx = i;
    S.pinned = true;
    island.dataset.pinned = "1";
    S.hoverAgent = null;
    if (!S.expanded) {
      setExpanded(true, `goto ${id}`);
      return;
    }
    renderPanel();
    crossfade();
    queueHeight(80);
  }

  /* 高度按当前页内容算（夹在 220~460；每「模块+宽度」缓存） */
  function panelInner() {
    const cs = getComputedStyle(panel);
    const ps = getComputedStyle(pbody);
    const pad =
      (parseFloat(cs.paddingLeft) || 0) +
      (parseFloat(cs.paddingRight) || 0) +
      (parseFloat(ps.paddingLeft) || 0) +
      (parseFloat(ps.paddingRight) || 0);
    return Math.max(200, S.w - pad);
  }

  function measurePanel(force) {
    const spec = current();
    if (!spec) {
      S.contentH = PANEL_MIN;
      S.rawH = 0;
      return;
    }
    const width = panelInner();
    const key = `${spec.id}|${Math.round(width)}`;
    if (!force && HEIGHTS.has(key)) {
      const hit = HEIGHTS.get(key);
      S.contentH = hit.h;
      S.rawH = hit.raw;
      return;
    }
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
    S.rawH = raw;
    S.contentH = Math.max(PANEL_MIN, Math.min(PANEL_MAX, raw));
    HEIGHTS.set(key, { h: S.contentH, raw });
    I.log(`面板高度 ${S.contentH}px（${spec.id}${raw > PANEL_MAX ? " · 页内滚动" : ""}）`);
  }

  function layoutPanel(force) {
    measurePanel(force);
    const spec = current();
    const scroll = !!spec && (!!spec.noMeasure || S.rawH > PANEL_MAX);
    pbody.classList.toggle("scroll", scroll);
    if (S.expanded) pbody.style.height = `${S.contentH}px`;
    panel.classList.toggle("scrollable", scroll && pbody.scrollHeight > pbody.clientHeight + 1);
  }

  /* ── 事件：Hover-to-Switch + 收起判定 ─────────────────── */
  /** 从事件目标解析出「长条上的哪个条目」；空白/弹簧返回 null */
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
    if (S.expanded) return;
    clearTimeout(S.hoverTimer);
    S.hoverTimer = setTimeout(() => {
      S.hoverTimer = 0;
      if (S.expanded || drag) return;
      if (id) {
        const i = idxOf(id);
        if (i >= 0) {
          S.idx = i;
          S.hoverAgent = agent || null;
        }
      }
      setExpanded(true, id ? `hover:${id}` : "hover");
    }, HOVER_EXPAND_MS);
  }

  /* 收起只有一条判据：光标真的不在岛上了（用系统光标坐标复核，不信 DOM 的 pointerleave） */
  function scheduleCollapse(delay) {
    clearTimeout(S.leaveTimer);
    S.leaveTimer = setTimeout(async () => {
      if (S.pinned || !S.expanded || drag) return;
      let inside = false;
      try {
        inside = await I.invoke("cursor_inside");
      } catch (e) {
        I.log(`collapse check 失败：${e}`);
      }
      if (inside) return;
      setExpanded(false, "leave");
    }, delay);
  }

  bar.addEventListener("pointerenter", () => {
    clearTimeout(S.leaveTimer);
    if (drag || S.suppressHover) return;
    if (!S.expanded) {
      // pointerover 已经落在具体条目上时以它为准；这里只兜底「悬停在弹簧/空白处展开上次模块」
      if (S.hoverKey) return;
      scheduleHoverExpand(null);
    }
  });

  bar.addEventListener("pointerover", (e) => {
    if (drag) return;
    const tg = hoverTarget(e);
    if (!tg) {
      if (S.suppressHover) return; // 刚点完收起键，光标还在长条上：别又弹开
      // 空白 / 弹簧区：保持当前模块；未展开则展开上次模块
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
      // 条目对应的模块没开 / 不在面板里：保持当前页
      if (S.hoverAgent) setAgentHighlight(null);
      return;
    }
    if (i === S.idx) {
      // 已经展示这一页：Agent 徽章立即联动高亮
      if (tg.id === "agents") setAgentHighlight(tg.agent);
      else if (S.hoverAgent) setAgentHighlight(null);
      return;
    }
    // 展开态切页防抖：快速扫过中途条目不连闪，停稳后才切
    const delay = S.pinned ? HOVER_SWITCH_PINNED_MS : HOVER_SWITCH_MS;
    S.hoverSwitchTimer = setTimeout(() => {
      S.hoverSwitchTimer = 0;
      switchTo(i, tg.id === "agents" ? tg.agent : null);
    }, delay);
  });

  bar.addEventListener("pointerleave", () => {
    clearTimeout(S.hoverTimer);
    S.hoverTimer = 0;
    clearTimeout(S.hoverSwitchTimer);
    S.hoverSwitchTimer = 0;
    S.hoverKey = null;
    S.suppressHover = false;
    if (!S.pinned) scheduleCollapse(420);
  });

  // 整个外壳（长条 + 抽屉）是一块连续区域：进出外壳才触发悬停收起判定
  shell.addEventListener("pointerenter", () => clearTimeout(S.leaveTimer));
  shell.addEventListener("pointerleave", () => {
    if (!S.pinned) scheduleCollapse(420);
  });

  bar.addEventListener("click", (e) => {
    if (S.suppressClick) return;
    if (e.target.closest("#collapse")) return;
    // 拖拽的 pointer capture 会把 click 重定向到 bar：用按下时记下的真实条目
    const base = S.lastClickTarget || e.target;
    S.lastClickTarget = null;

    // Agent 区：点环礁徽章 = 展开 Agent 列表；点状态消息 = 跳到消息里那个应用的窗口
    const pill = base.closest(".agb");
    if (pill) {
      if (e.altKey) {
        pin(true);
        return;
      }
      gotoModule("agents");
      return;
    }

    const msg = base.closest(".agn");
    if (msg) {
      if (e.altKey) {
        pin(true);
        return;
      }
      if (msg.dataset.agent && msg.dataset.agent !== "豆包") focusApp(msg.dataset.agent);
      else gotoModule("agents");
      return;
    }

    const item = base.closest("[data-item]");
    if (item) {
      const id = item.dataset.item;
      if (e.altKey) {
        pin(true);
        return;
      }
      gotoModule(id);
      return;
    }

    // 点空白 → 钉住/取消钉住
    pinToggle();
  });

  function pin(on) {
    S.pinned = on;
    island.dataset.pinned = on ? "1" : "0";
    if (on) setExpanded(true, "pin");
    I.log(`pinned=${on}`);
  }

  function pinToggle() {
    pin(!S.expanded || !S.pinned);
  }

  collapseBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    S.pinned = false;
    island.dataset.pinned = "0";
    S.suppressHover = true; // 光标还停在收起键上：不要因为 hover 立刻又展开
    setExpanded(false, "collapse 键");
  });

  // 底部极简页签：点一下直达并钉住
  dots.addEventListener("click", (e) => {
    const b = e.target.closest("[data-page]");
    if (!b) return;
    e.stopPropagation();
    const i = Number(b.dataset.page);
    if (!Number.isFinite(i)) return;
    S.pinned = true;
    island.dataset.pinned = "1";
    if (!S.expanded) {
      S.idx = i;
      setExpanded(true, "dot");
      return;
    }
    if (i === S.idx) return;
    switchTo(i, null);
  });

  // 顶栏滚轮横向切页（仅展开态）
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
    const rows = (((I.store.get("agents") || {}).data || {}).rows || []).filter((r) => !r.self);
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
    const rows = (((I.store.get("agents") || {}).data || {}).rows || []).filter((r) => !r.self);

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

    // 「去处理」：标记 + 把那个应用的窗口提到前台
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

    const row = e.target.closest(".agent-row");
    if (row && !e.target.closest("[data-row-act]")) {
      e.stopPropagation();
      if (row.dataset.app === "豆包") I.store.refresh("agents");
      else focusApp(row.dataset.app);
      return;
    }

    const clip = e.target.closest("[data-clip]");
    if (clip) {
      e.stopPropagation();
      const cp = clip.querySelector(".cp");
      try {
        const msg = await I.invoke("clip_copy", { seq: Number(clip.dataset.clip) });
        I.log(`中转站 ${msg}`);
        clip.dataset.tip = msg;
        clip.classList.add("copied");
        if (cp && cp.textContent === "复制") {
          cp.textContent = "已复制";
          setTimeout(() => {
            cp.textContent = "复制";
            clip.classList.remove("copied");
          }, 900);
        } else {
          setTimeout(() => clip.classList.remove("copied"), 900);
        }
      } catch (err) {
        I.log(`中转站复制失败：${err}`);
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
      S.pinned = false;
      island.dataset.pinned = "0";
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
      const oldH = S.drawerH;
      layoutPanel(true);
      syncDrawerHeight(oldH, false);
    }, 150);
  }

  I.store.subscribe((id) => {
    if (id === null) {
      S.mods = activeModules();
      if (S.mods.length && S.idx >= S.mods.length) S.idx = 0;
      HEIGHTS.clear();
      renderBar();
      renderPanel();
      layoutPanel(true);
      if (S.expanded) {
        S.drawerH = measureDrawerH();
        drawer.style.height = `${S.drawerH}px`;
        syncSize();
      }
      return;
    }
    const cur = current();
    if (cur && cur.id === id) {
      forgetHeights(id);
      renderPanel();
      scheduleMeasure();
    }
    if (bar.querySelector(`.bi[data-item="${id}"]`)) renderBar();
  });

  /* ── 启动 ─────────────────────────────────────────────── */
  async function boot() {
    await I.cfg.load();
    I.theme.apply();
    I.clock.subscribe((now) => pumpLive(now));

    if (I.listen) {
      I.listen("atoll://goto", (e) => {
        if (typeof e.payload === "string") gotoModule(e.payload);
      });

      I.listen("atoll://cfg-changed", async () => {
        await I.cfg.load();
        I.theme.apply();
        HEIGHTS.clear();
        try {
          await I.store.reloadCatalog();
        } catch (e) {
          I.log(`reloadCatalog 失败：${e}`);
          S.mods = activeModules();
          renderBar();
          renderPanel();
          layoutPanel(true);
          if (S.expanded) {
            S.drawerH = measureDrawerH();
            drawer.style.height = `${S.drawerH}px`;
            syncSize();
          }
        }
      });
    }

    try {
      await I.store.boot();
    } catch (e) {
      I.log(`store boot 失败：${e}`);
    }

    S.mods = activeModules();
    I.log(`模块 ${S.mods.map((m) => m.id).join(",")}`);
    I.log(`长条左 ${JSON.stringify(I.cfg.get().bar.left)} 右 ${JSON.stringify(I.cfg.get().bar.right)}`);

    renderBar();
    renderPanel();
    layoutPanel(true);

    // 起窗：先按安静态宽度落位再显示，避免闪一下
    island.dataset.mode = "quiet";
    try {
      await I.invoke("set_atoll_size", { width: winW(), height: winH() });
    } catch (e) {
      I.log(`首帧 set_atoll_size 失败：${e}`);
    }
    // 同步「贴顶 / 悬浮」：悬浮态要补 8px 顶部阴影留白，高度会变
    try {
      const r = await I.invoke("atoll_rect");
      if (Array.isArray(r) && r.length > 4) {
        island.dataset.docked = Number(r[4]) > 0.5 ? "1" : "0";
        if (!docked()) {
          try {
            await I.invoke("set_atoll_size", { width: winW(), height: winH() });
          } catch (e) {
            I.log(`悬浮首帧 set_atoll_size 失败：${e}`);
          }
        }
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
    expand(idx) {
      if (typeof idx === "number" && idx >= 0) S.idx = idx;
      S.pinned = true;
      island.dataset.pinned = "1";
      if (!S.expanded) {
        setExpanded(true);
        return;
      }
      renderPanel();
      queueHeight(80);
    },
    collapse() {
      S.pinned = false;
      island.dataset.pinned = "0";
      setExpanded(false, "shell.collapse");
    },
    state: () => ({
      expanded: S.expanded,
      pinned: S.pinned,
      idx: S.idx,
      mod: current() ? current().id : "",
      w: S.w,
      drawerH: S.drawerH,
      docked: docked(),
    }),
  };

  boot();
})(window.Atoll);