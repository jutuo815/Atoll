/* Atoll · 壳
 *
 * 这一层只做四件事，别的都交给模块：
 *   1. 长条：Agent（固定最左）+ 配置里的左/右条目 + 收起；可沿屏幕拖动（可跨屏）
 *   2. 面板：一次一页、左右 44px 热区翻页、高度按当前页自适应（220~460）
 *   3. 悬停/钉住状态机
 *   4. 把快照事件转成重绘
 *
 * 长条放什么不写死在 HTML 里：config.bar.left / config.bar.right 是条目 id 列表，
 * 条目由模块自己的 barItem() 画（见 js/core/registry.js）。
 */
(function (I) {
  const BAR_H = 40;
  const GAP = 8;
  const W_MIN = 320; // 最窄：面板左右各 44 的翻页热区还得剩得下内容
  const W_MAX = 760; // 最宽：长条上 Agent 词条多的时候别把岛拉成横贯全屏
  const PANEL_PAD_V = 40;
  const PANEL_MIN = 220; // 短卡片不要留大片黑洞（P2-1）
  const PANEL_MAX = 460; // 长内容上限，超出由页面自己滚
  const SHRINK_SLACK = 16; // 内容比岛窄这么多才算「该收窄」
  const SHRINK_AFTER = 1200; // 而且要窄这么久才收——防一长一短来回闪

  const island = I.el("atoll");
  const bar = I.el("bar");
  const panel = I.el("panel");
  const pbody = I.el("pbody");
  const dots = I.el("dots");

  const S = {
    expanded: false,
    pinned: false,
    idx: 0,
    hoverTimer: 0,
    leaveTimer: 0,
    contentH: PANEL_MIN,
    rawH: 0, // 当前页未夹取的自然高度（> PANEL_MAX 时该页自己滚）
    mods: [],
    w: W_MIN, // 全岛唯一宽度：长条和面板共用一个数（用户口径见 §9.1）
    shrinkTimer: 0,
    shown: false,
    suppressClick: false,
  };

  // 每个「模块 + 宽度」量过一次就记住：只有当前页内容/宽度变了才重量（P1-1 / P2-1）
  const HEIGHTS = new Map();

  // 等第一帧量完再露（见 renderBar 末尾）
  island.style.visibility = "hidden";

  /* ── 模块顺序：后端 catalog 的顺序为准，缺的排后面 ────── */
  function activeModules() {
    const order = I.store.order();
    // prefs 不在面板里出现了：设置搬去了独立窗口（托盘右键 → 设置…）。
    // 它的模块定义还留着，因为那个窗口就是拿 js/modules/settings.js 渲染的。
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

  /* ── 尺寸 ─────────────────────────────────────────────── */
  /** 长条和面板同一个宽度：展开只是把高度加上去，宽度一个像素都不动 → 不会闪。 */
  function syncSize() {
    const w = S.w;
    const h = BAR_H + (S.expanded ? GAP + S.contentH + PANEL_PAD_V : 0);
    I.log(`size ${w}x${h}`);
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

  const AGENT_FALLBACK = `<span class="bi" data-item="agents" title="Agent 状态"><span class="badge agent">·</span><span class="txt">静默中</span></span>`;

  function renderBar() {
    const cfg = I.cfg.get();
    // Agent 状态永远最左：它不进配置，也不受左右列表影响
    I.el("bar-lead").innerHTML = itemHtml("agents") || AGENT_FALLBACK;
    I.el("bar-left").innerHTML = (cfg.bar.left || []).map(itemHtml).join("");
    I.el("bar-right").innerHTML = (cfg.bar.right || []).map(itemHtml).join("");
    pumpLive();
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

  /** 宽度跟着内容走，但只在「真的变宽了」时立刻动。
   *
   * 为什么不直接按 scrollWidth 一把设：窗口比内容宽的时候 scrollWidth 就等于窗口
   * 宽度（没有溢出），那会一路顶到上限。所以按「活着的子元素宽度 + 间距 + 内边距」
   * 自己算（弹簧宽 0，自然被过滤）。收起键用 visibility 隐藏而不是 display:none，
   * 两种状态占同样宽度，展开/收起时宽度不会跳。
   *
   * 防闪三件套：
   *   1. 变宽立刻生效（内容不能被截断）；
   *   2. 变窄要等 SHRINK_AFTER，而且窄过 SHRINK_SLACK 才算（时钟走字、温度 -6→-10 这种几像素抖动全被吃掉）；
   *   3. 展不展开都量同一个数（面板宽度 = 长条宽度，不再有 269↔480 的跳变）。
   */
  function measureBar() {
    const cs = getComputedStyle(bar);
    const gap = parseFloat(cs.columnGap) || 0;
    const pad = (parseFloat(cs.paddingLeft) || 0) + (parseFloat(cs.paddingRight) || 0);
    // 间距按**全部**子元素算（spring、空 seg 也各占一个 gap），只把它们的宽度算 0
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
        // 等这一会儿再重量一次：别拿一次瞬时抖动当结论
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
    if (S.expanded) layoutPanel(true);
    syncSize();
  }

  /* ── 拖拽：沿屏幕左右和上拖，松手后仍可再拖 ─────────────
     只发位移，原点问 Rust 要（atoll_rect）；边界夹取也在 Rust（place 一处管）。
     pointermove 用 rAF 合帧，避免高刷鼠标每秒发上百次 IPC。
     松手才落盘：拖拽途中每帧写文件既慢又没必要。 */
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
    if (!d.moved) return;
    I.log(`drag end at ${d.last ? d.last.join(",") : "?"}`);
    // 防误触：拖完松手浏览器还会补一个 click，压掉它，下一轮事件循环复位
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
    const w = S.w;
    const cx = Math.round(pos[0] + w / 2);
    const cy = Math.round(pos[1]);
    await I.cfg.save({ window: { cx, cy } });
    I.log(`位置记成 cx=${cx} cy=${cy}（宽 ${w}）`);
  }

  bar.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    if (e.target.closest("[data-no-drag]")) return;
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
    };
    try {
      bar.setPointerCapture(e.pointerId);
    } catch (_) {}
    I.invoke("atoll_rect")
      .then((r) => {
        if (drag && r) {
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

  /* ── 面板 ─────────────────────────────────────────────── */
  function paintDots() {
    dots.innerHTML = S.mods.map((_, i) => `<i class="${i === S.idx ? "on" : ""}"></i>`).join("");
  }

  /** 只负责把当前页 HTML 塞进 pbody（不碰高度，高度由 layoutPanel/queueHeight 管） */
  function renderPanel() {
    if (S.mods.length && S.idx >= S.mods.length) S.idx = 0;
    const spec = current();
    if (!spec) {
      pbody.innerHTML = "";
      pbody.style.height = "";
      paintDots();
      return;
    }
    pbody.innerHTML = I.frame.card(spec);
    paintDots();
    // 卡片插进 DOM 之后再叫模块的钩子：缩略图、事件绑定这类事只能在 DOM 到位后做。
    // 钩子可能被反复调用（render 会为了重绘重来），所以模块自己要做幂等。
    if (typeof spec.onMount === "function") {
      try {
        spec.onMount(pbody, { data: (I.store.get(spec.id) || {}).data, snap: I.store.get(spec.id) });
      } catch (e) {
        I.log(`onMount(${spec.id}) 抛错：${e && e.message ? e.message : e}`);
      }
    }
  }

  function setExpanded(next, why) {
    if (S.expanded === next) return;
    I.log(`setExpanded(${next})${why ? " ← " + why : ""}`);
    S.expanded = next;
    island.dataset.mode = next ? "busy" : "quiet";
    panel.hidden = !next;
    if (next) {
      renderPanel();
      layoutPanel(false);
      syncSize();
      return;
    }
    clearTimeout(pageTimer);
    pageTimer = 0;
    // 收起：宽度不变（收起键是 visibility 隐藏），只需确认一次高度
    syncSize();
  }

  let pageTimer = 0;

  /** 翻页时先换内容，80ms 防抖后再把高度平滑调到新页的尺寸 */
  function queueHeight(delay) {
    clearTimeout(pageTimer);
    pageTimer = setTimeout(() => {
      pageTimer = 0;
      if (!S.expanded) return;
      const before = S.contentH;
      layoutPanel(true);
      if (S.contentH !== before) syncSize();
    }, delay == null ? 80 : delay);
  }

  function goto(idx) {
    const n = S.mods.length;
    if (!n) return;
    S.idx = ((idx % n) + n) % n;
    if (S.expanded) {
      renderPanel();
      queueHeight(80);
    } else {
      paintDots();
    }
  }

  function gotoModule(id) {
    const i = S.mods.findIndex((s) => s.id === id);
    if (i < 0) {
      I.log(`长条条目 ${id} 没有对应面板页（模块可能被关掉了）`);
      return;
    }
    S.idx = i;
    S.pinned = true;
    island.dataset.pinned = "1";
    if (!S.expanded) {
      setExpanded(true);
      return;
    }
    renderPanel();
    queueHeight(80);
  }

  /* 高度按当前页内容算：
     · 卡片宽度跟着岛宽走，量的时候减两层内边距（面板的 + pbody 的 8px 出血位）；
     · 结果夹在 220~460，短卡片不留大黑洞，长内容（如设置）在页内自己滚；
     · 每个「模块 + 宽度」结果缓存，只有当前页快照变化 / 宽度变化 / 模块开关才重量。 */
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

  /* ── 事件 ─────────────────────────────────────────────── */
  /* 收起只有一条判据：光标真的不在岛上了。
     面板重绘会替换 pbody 的子节点，浏览器可能因此补一对 pointerleave，
     所以这里不直接信事件，而是问系统要光标位置（cursor_inside）。 */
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
    clearTimeout(S.hoverTimer);
    S.hoverTimer = setTimeout(() => setExpanded(true), 260);
  });

  bar.addEventListener("pointerleave", () => {
    clearTimeout(S.hoverTimer);
    if (!S.pinned) scheduleCollapse(420);
  });

  panel.addEventListener("pointerenter", () => clearTimeout(S.leaveTimer));
  panel.addEventListener("pointerleave", () => {
    if (!S.pinned) scheduleCollapse(420);
  });

  bar.addEventListener("click", (e) => {
    if (S.suppressClick) return;
    if (e.target.closest("#collapse")) return;

    // Agent 区：点条状徽章 = 展开 Agent 列表；点状态消息 = 跳到消息里那个应用的窗口
    const pill = e.target.closest(".agb");
    if (pill) {
      if (e.altKey) {
        pin(true);
        return;
      }
      gotoModule("agents");
      return;
    }

    const msg = e.target.closest(".agn");
    if (msg) {
      if (e.altKey) {
        pin(true);
        return;
      }
      // 「豆包」那一格是我自己：没有可提前台的窗口，点它就翻到 Agent 页
      if (msg.dataset.agent && msg.dataset.agent !== "豆包") focusApp(msg.dataset.agent);
      else gotoModule("agents");
      return;
    }

    const item = e.target.closest("[data-item]");
    if (item) {
      const id = item.dataset.item;
      // Alt+点条目 = 钉住（§3.2 第二列：Alt 是「我不想它自己收」的意思）
      if (e.altKey) {
        pin(true);
        return;
      }
      // 其余条目（时钟天气不该有条目点击语义的除外）→ 直接打开那个模块页
      gotoModule(id);
      return;
    }

    // 点空白 → 钉住/取消钉住
    pinToggle();
  });

  function pin(on) {
    S.pinned = on;
    island.dataset.pinned = on ? "1" : "0";
    if (on) setExpanded(true);
    I.log(`pinned=${on}`);
  }

  function pinToggle() {
    // 收起态点一下 = 展开并钉住；展开态再点 = 取消钉住
    pin(!S.expanded || !S.pinned);
  }

  I.el("collapse").addEventListener("click", (e) => {
    e.stopPropagation();
    S.pinned = false;
    island.dataset.pinned = "0";
    setExpanded(false, "collapse 键");
  });

  I.el("prev").addEventListener("click", (e) => {
    e.stopPropagation();
    goto(S.idx - 1);
  });

  I.el("next").addEventListener("click", (e) => {
    e.stopPropagation();
    goto(S.idx + 1);
  });

  /* ── 跳到应用窗口 / 菜单（Agent 行 & 模块卡片右上角 ⋯）（§3.2） ──
     headline 和面板里的 Agent 行都是「跳到对应软件窗口」，
     真正提前台的是 Rust（engine/activate.rs），前端只管喊。 */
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

  /** 卡片右上角 ⋯：刷新 / 隐藏此模块 / 打开设置 */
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

    // order 先补齐当前可见行，再按 order 重排（「豆包」自己不参与排序）
    const order = (cur.order || []).slice();
    rows.forEach((r) => {
      if (!order.includes(r.app)) order.push(r.app);
    });

    if (act === "up" || act === "down") {
      // 跟「相邻的可见行」交换，而不是跟相邻的 order 项：
      // 中间那条被隐藏时，跟它换等于没动，用户会以为按钮坏了。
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

  /* 面板里的按钮：框架统一生成，壳统一接
     · data-act="retry" 重试
     · data-mod-more  卡片右上角「⋯」→ 刷新 / 隐藏 / 设置
     · data-row-more  Agent 行右侧「⋯」→ 上移/下移/隐藏
     · data-cal-shift / data-cal-reset 日历翻月 / 回今天
     · Agent 行本身     跳到那个应用的窗口
     · data-clip       剪贴板中转站里复制回剪贴板
     （设置页已搬到独立窗口，这里不再处理 data-set） */
  pbody.addEventListener("click", async (e) => {
    // 搜索页的两个入口：开小窗 / 把剪贴板喂给小窗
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

    // 万年历翻月 / 回到今天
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

    // 「去处理」：标记 + 把那个应用的窗口提到前台（Rust 里一条命令干完）
    const go = e.target.closest("[data-go]");
    if (go) {
      e.stopPropagation();
      const app = go.dataset.go;
      const need = go.dataset.need || "";
      go.disabled = true;
      // 「我自己」那条（need_id = mod:<模块id>）：没有窗口可提，翻到出问题那一页，
      // 且不去 ack —— 模块恢复了它自己会消失，装作"已处理"才是说谎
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
      // 我自己那一行没有窗口可提：点了就当"刷新一下 Agent 状态"
      if (row.dataset.app === "豆包") I.store.refresh("agents");
      else focusApp(row.dataset.app);
      return;
    }

    // 中转站：点一条 = 把它的文本放回剪贴板
    const clip = e.target.closest("[data-clip]");
    if (clip) {
      e.stopPropagation();
      const old = clip.dataset.tip || "";
      clip.dataset.tip = "复制中…";
      try {
        const msg = await I.invoke("clip_copy", { seq: Number(clip.dataset.clip) });
        I.log(`中转站 ${msg}`);
        clip.dataset.tip = msg;
      } catch (err) {
        I.log(`中转站复制失败：${err}`);
        clip.dataset.tip = old;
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
  /* 只有**当前页**的模块快照变化才重绘并重量它的高度；别的模块变化最多碰一下长条。
     重量节流 150ms：一批快照一起到只量一次，且只量当前这一页，不再灌全部 8 个模块。 */
  let measureTimer = 0;
  function scheduleMeasure() {
    if (measureTimer) return;
    measureTimer = setTimeout(() => {
      measureTimer = 0;
      if (!S.expanded) return;
      const before = S.contentH;
      layoutPanel(true);
      if (S.contentH !== before) syncSize();
    }, 150);
  }

  I.store.subscribe((id) => {
    if (id === null) {
      S.mods = activeModules();
      if (S.mods.length && S.idx >= S.mods.length) S.idx = 0;
      HEIGHTS.clear();
      renderPanel();
      layoutPanel(true);
      renderBar();
      if (S.expanded) syncSize();
      return;
    }
    const cur = current();
    if (cur && cur.id === id) {
      // 这个模块的内容变了：缓存高度作废，展开态下防抖重量；收起态等下次展开时量
      forgetHeights(id);
      renderPanel();
      scheduleMeasure();
    }
    // 长条上有的条目才重画，没有的就跳过（省事也不会闪）
    if (bar.querySelector(`.bi[data-item="${id}"]`)) renderBar();
  });

  /* ── 启动 ─────────────────────────────────────────────── */
  async function boot() {
    await I.cfg.load();
    I.theme.apply();
    I.clock.subscribe((now) => pumpLive(now));

    // 托盘菜单「设置…」→ 现在开独立设置窗（后端 open_prefs）
    if (I.listen) {
      I.listen("atoll://goto", (e) => {
        if (typeof e.payload === "string") gotoModule(e.payload);
      });

      // 任意窗口改了配置 → 后端广播过来 → 岛重读配置、重排长条、重量高度
      I.listen("atoll://cfg-changed", async () => {
        await I.cfg.load();
        I.theme.apply(); // 主题也是配置的一部分（设置窗里换主题，岛要立刻跟着换）
        HEIGHTS.clear();
        try {
          await I.store.reloadCatalog(); // 模块开关也跟着目录变（会触发 null 订阅重绘）
        } catch (e) {
          I.log(`reloadCatalog 失败：${e}`);
          S.mods = activeModules();
          renderBar();
          renderPanel();
          layoutPanel(true);
          if (S.expanded) syncSize();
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

    // 起窗：先按安静态宽度落位再显示，避免闪一下。
    // 参数错了不能让 boot 在这里断掉（否则后面的 show_atoll 永远走不到）。
    island.dataset.mode = "quiet";
    try {
      await I.invoke("set_atoll_size", { width: S.w, height: BAR_H });
    } catch (e) {
      I.log(`首帧 set_atoll_size 失败：${e}`);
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
  };

  boot();
})(window.Atoll);