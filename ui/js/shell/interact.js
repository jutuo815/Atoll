/* Atoll 壳 · 交互状态机 / 快照订阅 / 配置联动 / 拖放 / 启动 / 对外 API（shell 拆分产物） */
(function (I) {
  const B = I.__shell;
  const C = B.consts;
  const S = B.S;
  const R = B.refs;
  const f = B.f;
  const { island, shell, bar, drawer, drawerInner, panel, pbody, dots, collapseBtn } = R;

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
    if (S.expanded || S.fullscreen || f.paused()) return;
    if (Date.now() < S.hoverSuppressUntil) return;
    clearTimeout(S.hoverTimer);
    S.hoverTimer = setTimeout(() => {
      S.hoverTimer = 0;
      if (S.expanded || B.flags.drag || S.fullscreen || f.paused()) return;
      if (id) {
        const i = f.idxOf(id);
        if (i >= 0) {
          S.idx = i;
          S.hoverAgent = agent || null;
        }
      }
      f.setExpanded(true, id ? `hover:${id}` : "hover");
    }, f.expandMs());
  }

  /** 合上前的唯一判据：光标真的不在岛上了（系统光标坐标复核）+ 菜单 / 翻译进行中不打扰 */
  function scheduleCollapse(delay) {
    if (S.holdOpen) return;
    clearTimeout(S.leaveTimer);
    const wait = delay == null ? f.closeMs() : delay;
    S.leaveTimer = setTimeout(async () => {
      S.leaveTimer = 0;
      if (S.holdOpen) return;
      if (!S.expanded || B.flags.drag) return;
      if (B.flags.menuEl) return;
      if (pbody.querySelector(".sh-tr .dim")) {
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
      if (!S.expanded || B.flags.drag) return;
      if (inside) {
        scheduleCollapse(f.closeMs());
        return;
      }
      f.setExpanded(false, "leave");
    }, wait);
  }

  /* ── 暂停 / 勿扰指示：长条上挂一个轻量 pill，恢复后消失 ── */
  let pausePill = null;
  function syncPaused() {
    const paused = f.paused();
    island.classList.toggle("paused", paused);
    if (!pausePill) {
      pausePill = document.createElement("span");
      pausePill.className = "pause-pill";
      pausePill.textContent = "已暂停";
      bar.appendChild(pausePill);
    }
    pausePill.hidden = !paused;
    pausePill.title = paused ? "已暂停 · 不自动展开与提醒" : "";
    if (paused && S.expanded) f.setExpanded(false, "paused");
  }

  bar.addEventListener("pointerenter", () => {
    clearTimeout(S.leaveTimer);
    if (B.flags.drag || S.suppressHover || S.fullscreen || f.paused()) return;
    if (!S.expanded) {
      if (S.hoverKey) return;
      scheduleHoverExpand(null);
    }
  });

  bar.addEventListener("pointerover", (e) => {
    if (B.flags.drag || S.fullscreen || f.paused()) return;
    const tg = hoverTarget(e);
    if (!tg) {
      if (S.suppressHover) return;
      S.hoverKey = null;
      if (!S.expanded) {
        scheduleHoverExpand(null);
      } else {
        clearTimeout(S.hoverSwitchTimer);
        S.hoverSwitchTimer = 0;
        if (S.hoverAgent) f.setAgentHighlight(null);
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
    const i = f.idxOf(tg.id);
    if (i < 0) {
      if (S.hoverAgent) f.setAgentHighlight(null);
      return;
    }
    if (i === S.idx) {
      if (tg.id === "agents") f.setAgentHighlight(tg.agent);
      else if (S.hoverAgent) f.setAgentHighlight(null);
      return;
    }
    S.hoverSwitchTimer = setTimeout(() => {
      S.hoverSwitchTimer = 0;
      f.switchTo(i, tg.id === "agents" ? tg.agent : null);
    }, f.switchMs());
  });

  bar.addEventListener("pointerleave", () => {
    clearTimeout(S.hoverTimer);
    S.hoverTimer = 0;
    clearTimeout(S.hoverSwitchTimer);
    S.hoverSwitchTimer = 0;
    S.hoverKey = null;
    S.suppressHover = false;
    if (S.expanded) scheduleCollapse(f.closeMs());
  });

  shell.addEventListener("pointerenter", () => clearTimeout(S.leaveTimer));
  shell.addEventListener("pointerleave", () => {
    if (S.expanded) scheduleCollapse(f.closeMs());
  });

  bar.addEventListener("click", (e) => {
    if (S.suppressClick) return;
    if (e.target.closest("#collapse")) return;
    const base = S.lastClickTarget || e.target;
    S.lastClickTarget = null;

    const pill = base.closest(".agb");
    if (pill) {
      f.gotoModule("agents");
      return;
    }

    const msg = base.closest(".agn");
    if (msg) {
      if (msg.dataset.agent) f.focusApp(msg.dataset.agent);
      else f.gotoModule("agents");
      return;
    }

    const item = base.closest("[data-item]");
    if (item) {
      if (item.dataset.item === "assistant") {
        clearTimeout(S.hoverTimer);
        S.hoverTimer = 0;
        clearTimeout(S.hoverSwitchTimer);
        S.hoverSwitchTimer = 0;
        S.suppressHover = true;
        S.hoverSuppressUntil = Date.now() + 700;
        if (I.atoll && I.atoll.act) I.atoll.act(item, "hop");
        if (S.expanded) f.setExpanded(false, "click assistant");
        if (I.invoke) I.invoke("assistant_open", { seed: "" }).catch(() => {});
        return;
      }
      // 其余条目点击 = 展开抽屉并定位到该模块面板
      f.gotoModule(item.dataset.item);
      return;
    }
    if (!S.expanded && S.mods.length) {
      f.renderPanel();
      f.setExpanded(true, "click bar");
    }
  });

  collapseBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    S.suppressHover = true;
    S.hoverSuppressUntil = Date.now() + 500;
    f.setExpanded(false, "collapse 键");
  });

  dots.addEventListener("click", (e) => {
    const b = e.target.closest("[data-page]");
    if (!b) return;
    e.stopPropagation();
    const i = Number(b.dataset.page);
    if (!Number.isFinite(i)) return;
    if (!S.expanded) {
      S.idx = i;
      f.persistPage(S.mods[i] && S.mods[i].id);
      f.setExpanded(true, "dot");
      return;
    }
    if (i === S.idx) return;
    f.switchTo(i, null);
  });

  let wheelAt = B.flags.wheelAt;
  bar.addEventListener(
    "wheel",
    (e) => {
      if (!S.expanded) return;
      const d = Math.abs(e.deltaY) > Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      if (!d) return;
      e.preventDefault();
      const now = Date.now();
      const gap = 140 * f.wheelFactor();
      if (now - wheelAt < gap) return;
      wheelAt = now;
      f.goto(S.idx + (d > 0 ? 1 : -1));
    },
    { passive: false }
  );

  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      S.suppressHover = true;
      S.hoverSuppressUntil = Date.now() + 400;
      f.setExpanded(false, "Esc");
    } else if (e.key === "ArrowLeft") {
      f.goto(S.idx - 1);
    } else if (e.key === "ArrowRight") {
      f.goto(S.idx + 1);
    }
  }, { signal: B.ac.signal });

  // 岛右键菜单：暂停 / 恢复 Island + 切换主题（菜单项在 menus.js 注册）
  bar.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    f.openIslandMenu(e);
  });

  /* ── 快照变化 → 重绘 ─────────────────────────────────── */
  I.store.subscribe((id) => {
    if (id === null) {
      S.mods = f.activeModules();
      if (S.mods.length && S.idx >= S.mods.length) S.idx = 0;
      S.ready = new Set(
        S.mods.filter((m) => I.store.statusOf(m.id) === "ok").map((m) => m.id)
      );
      B.HEIGHTS.clear();
      f.renderBar();
      f.renderPanel();
      f.layoutPanel(true);
      if (S.expanded) {
        if (f.vertical()) {
          f.fitRailToPanel();
        } else {
          S.drawerH = f.measureDrawerH();
          drawer.style.height = `${S.drawerH}px`;
        }
        f.syncSize();
      }
      return;
    }
    const snap = I.store.get(id);
    if (snap && snap.status === "ok" && !S.ready.has(id)) {
      S.ready.add(id);
      f.forgetHeights(id);
      if (S.expanded) f.scheduleMeasure();
    }
    const cur = f.current();
    if (cur && cur.id === id) {
      f.forgetHeights(id);
      f.renderPanel(true);
      f.scheduleMeasure();
    }
    const bi = bar.querySelector(`.bi[data-item="${id}"]`);
    if (bi) {
      const spec = I.registry.get(id);
      // 持久条目（assistant 带 syncBar）：只同步属性，不重建节点；agents 还要量宽 / 重排，仍走 renderBar
      if (spec && typeof spec.syncBar === "function" && id !== "agents") {
        const snap = I.store.get(id);
        try {
          spec.syncBar(bi, { data: snap.data, snap, esc: I.esc, hhmm: I.hhmm });
        } catch (e) {
          I.log(`syncBar ${id} 异常 ${e && e.message}`);
        }
      } else {
        f.renderBar();
      }
    }
  });

  /* ── 配置联动：主题 / 语言 / 外观 / 停靠边 ─────────────── */
  async function applyConfig(why) {
    await I.cfg.load();
    I.theme.apply();
    if (I.i18n) I.i18n.refresh();
    if (I.appearance) I.appearance.apply();
    const want = f.normalizeEdge((I.cfg.get().window || {}).edge);
    await new Promise((r) => setTimeout(r, 60));
    if (want !== island.dataset.edge) {
      f.applyEdge(want, why || "cfg");
    } else {
      B.HEIGHTS.clear();
      if (f.vertical()) f.measureRail();
      else f.measureBar();
      if (S.expanded) f.relayout();
      f.syncSize();
    }
    if (why === "cfg" || why === "boot") {
      try {
        await I.store.reloadCatalog();
      } catch (e) {
        I.log(`reloadCatalog 失败：${e}`);
        S.mods = f.activeModules();
        f.renderBar();
        f.renderPanel();
        f.layoutPanel(true);
        if (S.expanded) {
          if (!f.vertical()) {
            S.drawerH = f.measureDrawerH();
            drawer.style.height = `${S.drawerH}px`;
          }
          f.syncSize();
        }
      }
    }
  }

  /* ── 拖文件 / 图片到长条上 → 存入剪贴板中转站 ── */
  let dropHintEl = B.flags.dropHintEl;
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
          const stashHot = f.hotkey("stash");
          if (I.toast) I.toast(stashHot ? `${msg} · 按 ${stashHot} 查看` : msg);
          I.store.refresh("clipboard");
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
    const e0 = f.normalizeEdge((I.cfg.get().window || {}).edge);
    island.dataset.edge = e0;
    island.dataset.docked = e0 === "top" ? "1" : "0";
    I.clock.subscribe((now) => f.pumpLive(now));

    if (I.listen) {
      // 注：原 atoll://goto 孤儿监听已移除——后端与前端都没有发射器，内部跳转走 f.gotoModule 直接调用。

      I.listen("atoll://cfg-changed", () => applyConfig("cfg"));

      I.listen("atoll://fullscreen", (ev) => {
        const on = !!(ev.payload && ev.payload.on);
        const avoided = !!(ev.payload && ev.payload.avoided);
        if (on && avoided) {
          // hide 档：收起并屏蔽悬停（既有逻辑）
          S.fullscreen = true;
          if (S.expanded) f.setExpanded(false, "fullscreen");
        } else {
          // keep 档：只收起已展开面板，不设置屏蔽悬停的 fullscreen 标志；off 档后端不发事件
          S.fullscreen = false;
          if (on && S.expanded) f.setExpanded(false, "fullscreen-keep");
        }
      });
    }
    setupDrop();
    I.cfg.subscribe(() => {
      syncPaused();
      if (I.i18n) I.i18n.refresh();
      if (I.appearance) I.appearance.apply();
    });

    try {
      await I.store.boot();
    } catch (e) {
      I.log(`store boot 失败：${e}`);
    }

    S.mods = f.activeModules();
    if (f.rememberLastPage()) {
      try {
        const last = localStorage.getItem("atoll.lastPage");
        if (last) {
          const li = f.idxOf(last);
          if (li >= 0) S.idx = li;
        }
      } catch (_) {}
    }
    syncPaused();
    I.log(`模块 ${S.mods.map((m) => m.id).join(",")}`);
    I.log(`edge=${e0} 长条左 ${JSON.stringify(I.cfg.get().bar.left)} 右 ${JSON.stringify(I.cfg.get().bar.right)}`);

    f.renderBar();
    f.renderPanel();
    f.layoutPanel(true);

    island.dataset.mode = "quiet";
    try {
      await I.invoke("set_atoll_size", { width: f.winW() * f.zoom(), height: f.winH() * f.zoom() });
    } catch (e) {
      I.log(`首帧 set_atoll_size 失败：${e}`);
    }
    try {
      const r = await I.invoke("atoll_rect");
      if (r && !Array.isArray(r) && r.edge && f.normalizeEdge(r.edge) !== island.dataset.edge) {
        f.applyEdge(r.edge, "boot");
      } else {
        f.syncSize();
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

  window.addEventListener("error", (e) => I.log(`JSERROR ${e.message} @${e.filename}:${e.lineno}`), { signal: B.ac.signal });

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
        f.setExpanded(true);
        setTimeout(() => {
          if (S.expanded) f.relayout();
        }, 120);
        return;
      }
      f.renderPanel();
      f.queueHeight(80);
    },
    collapse() {
      f.setExpanded(false, "shell.collapse");
    },
    setEdge(e) {
      f.applyEdge(e, "preview");
    },
    state: () => ({
      expanded: S.expanded,
      holdOpen: S.holdOpen,
      idx: S.idx,
      mod: f.current() ? f.current().id : "",
      w: S.w,
      railH: S.railH,
      drawerH: S.drawerH,
      winW: f.winW(),
      winH: f.winH(),
      edge: f.edge(),
      docked: f.docked(),
    }),
  };

  // 自动化截图 / 测试专用：固定展开态，不影响正常悬停离开自动收起
  window.__atollTest = {
    setHold(on) {
      S.holdOpen = !!on;
      if (!S.holdOpen && S.expanded && !shell.matches(":hover")) scheduleCollapse(f.closeMs());
      return S.holdOpen;
    },
    get holdOpen() {
      return S.holdOpen;
    },
  };

  f.scheduleCollapse = scheduleCollapse;
  f.applyConfig = applyConfig;
  f.boot = boot;
  f.syncPaused = syncPaused;

  boot();
})(window.Atoll);
