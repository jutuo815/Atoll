/* Atoll 壳 · 共享桥（shell 拆分产物）
 *
 * app.js 原本是单闭包；拆成多文件后，跨文件共享的状态 / DOM 引用 / 常量 /
 * 基础helper 都挂在 I.__shell 上（B）。各文件 IIFE 内通过 B.S / B.refs / f.xxx 访问，
 * 不再共享闭包局部变量。window.Atoll 对外契约不变（I.shell / __atollTest 仍在 interact 文件挂出）。
 */
(function (I) {
  const B = (I.__shell = I.__shell || {});

  /* ── 常量（尺寸 / 留白 / 动画）────────────────────────────── */
  B.consts = {
    BAR_H: 40,
    CLOUD_H: 76,
    PAD_X: 12,
    PAD_BOTTOM: 16,
    PAD_TOP_FLOAT: 8,
    RAIL_W: 48,
    RAIL_PAD_TOP: 8,
    RAIL_PAD_BOTTOM: 10,
    RAIL_MIN: 240,
    RAIL_MAX: 560,
    DRAWER_W: 340,
    SIDE_SHADOW: 18,
    SIDE_TOP: 10,
    SIDE_BOTTOM: 14,
    W_MIN: 320,
    W_MAX: 760,
    PANEL_MIN: 220,
    PANEL_MAX: 480,
    SHRINK_SLACK: 16,
    SHRINK_AFTER: 1200,
    DRAWER_MS: 220,
  };
  const C = B.consts;

  /* ── DOM 引用 ────────────────────────────────────────────── */
  B.refs = {
    island: I.el("atoll"),
    shell: I.el("atoll").querySelector(".shell"),
    bar: I.el("bar"),
    drawer: I.el("drawer"),
    drawerInner: I.el("drawer-inner"),
    panel: I.el("panel"),
    pbody: I.el("pbody"),
    dots: I.el("dots"),
    collapseBtn: I.el("collapse"),
    lead: I.el("bar-lead"),
  };

  /* ── 交互 / 布局状态 ──────────────────────────────────────── */
  B.S = {
    expanded: false,
    holdOpen: false,
    windowOpen: false,
    idx: 0,
    hoverTimer: 0,
    hoverSwitchTimer: 0,
    leaveTimer: 0,
    closeTimer: 0,
    fadeTimer: 0,
    contentH: C.PANEL_MIN,
    maxContentH: C.PANEL_MIN,
    ready: new Set(),
    rawH: 0,
    drawerH: 0,
    mods: [],
    w: C.W_MIN,
    railH: 288,
    railBase: 288,
    shrinkTimer: 0,
    shown: false,
    suppressClick: false,
    hoverKey: null,
    hoverAgent: null,
    suppressHover: false,
    hoverSuppressUntil: 0,
    lastClickTarget: null,
    fullscreen: false,
    cloudVisible: false,
    sentKey: "",
  };

  B.HEIGHTS = new Map();

  /* 跨文件可变模块级状态（原闭包内的 let） */
  B.flags = {
    drag: null,
    menuEl: null,
    dropHintEl: null,
    quotaKickAt: 0,
    pageTimer: 0,
    measureTimer: 0,
    wheelAt: 0,
  };

  const island = B.refs.island;
  island.style.visibility = "hidden";

  /* ── f：跨文件函数注册表 ─────────────────────────────────── */
  /* 统一解绑句柄：壳层各模块的稳定容器监听都挂到这个 signal 上，
   * 需要整体卸载时 B.ac.abort() 即可一次性移除，避免逐个 removeEventListener 漏挂。 */
  B.ac = new AbortController();

  const f = (B.f = B.f || {});

  f.zoom = () => (I.appearance && I.appearance.zoom ? I.appearance.zoom() : 1);
  f.clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
  f.normalizeEdge = (e) => (e === "left" || e === "right" ? e : "top");
  f.edge = () => f.normalizeEdge(island.dataset.edge);
  f.vertical = () => f.edge() !== "top";
  f.docked = () => f.edge() === "top";
  f.uiCfg = () => {
    const c = (I.cfg && I.cfg.get && I.cfg.get()) || {};
    return c.ui || {};
  };
  f.closeMs = () => {
    const v = Number(f.uiCfg().hover_close_ms);
    return Number.isFinite(v) && v >= 200 ? v : 1500;
  };
  f.expandMs = () => {
    const v = Number(f.uiCfg().hover_expand_ms);
    return Number.isFinite(v) && v >= 0 ? v : 180;
  };
  f.switchMs = () => {
    const v = Number(f.uiCfg().hover_switch_ms);
    return Number.isFinite(v) && v >= 0 ? v : 70;
  };

  /* ── 配置读取小工具（兜底 DEFAULTS 思路，字段缺失不抛错） ── */
  /** 统一暂停 / 勿扰：暂停后不自动展开 / 弹窗，不播放提醒音 */
  f.paused = () => !!f.uiCfg().paused;

  /** 全屏避让档位：hide（收起并屏蔽悬停）| keep（只收起不拦悬停）| off（不管）；兼容旧 bool */
  f.fullscreenMode = () => {
    const v = f.uiCfg().fullscreen_avoid;
    if (v === true) return "hide";
    if (v === false) return "off";
    const s = String(v || "hide").toLowerCase();
    return s === "keep" || s === "off" ? s : "hide";
  };

  /** 展开时是否记住上次停留的页（默认开） */
  f.rememberLastPage = () => f.uiCfg().remember_last_page !== false;

  /** 滚轮切页速度系数：slow 防抖拉长 ≈2.5，normal=1，fast 压到 ≈0.4 */
  f.wheelFactor = () => {
    const s = String(f.uiCfg().wheel_speed || "normal").toLowerCase();
    if (s === "slow") return 2.5;
    if (s === "fast") return 0.4;
    return 1;
  };

  /** 记住当前停留页（localStorage）；开关关闭时不写 */
  f.persistPage = (id) => {
    if (!f.rememberLastPage() || !id) return;
    try {
      localStorage.setItem("atoll.lastPage", id);
    } catch (_) {}
  };

  /** 热键文案：统一 hotkeys 表优先，回退旧 legacy 字段（clip/search/stash） */
  f.hotkey = (name) => {
    const c = (I.cfg && I.cfg.get && I.cfg.get()) || {};
    const hk = c.hotkeys || {};
    if (hk[name]) return hk[name];
    const legacy = { clip: "clip", search: "search", stash: "stash" }[name];
    if (legacy && c[legacy] && c[legacy].hotkey) return c[legacy].hotkey;
    return "";
  };

  /* 模块顺序：后端 catalog 顺序为准，缺的排后面 */
  f.activeModules = () => {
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
  };
  f.current = () => B.S.mods[B.S.idx] || null;
  f.idxOf = (id) => B.S.mods.findIndex((s) => s.id === id);
  f.forgetHeights = (id) => {
    for (const k of [...B.HEIGHTS.keys()]) {
      if (k.startsWith(`${id}|`)) B.HEIGHTS.delete(k);
    }
  };

  function pads() {
    const e = f.edge();
    if (e === "left") return { l: 0, r: C.SIDE_SHADOW, t: C.SIDE_TOP, b: C.SIDE_BOTTOM };
    if (e === "right") return { l: C.SIDE_SHADOW, r: 0, t: C.SIDE_TOP, b: C.SIDE_BOTTOM };
    return { l: C.PAD_X, r: C.PAD_X, t: 0, b: C.PAD_BOTTOM };
  }
  f.pads = pads;
  f.contentW = () => (f.vertical() ? C.RAIL_W + (B.S.windowOpen ? C.DRAWER_W : 0) : B.S.w);
  f.contentH = () => (f.vertical() ? B.S.railH : C.BAR_H + (B.S.windowOpen ? B.S.drawerH : 0));
  f.cloudExtraH = () => (!f.vertical() && !B.S.windowOpen && B.S.cloudVisible ? C.CLOUD_H : 0);
  f.winW = () => {
    const p = pads();
    return f.contentW() + p.l + p.r;
  };
  f.winH = () => {
    const p = pads();
    return f.contentH() + p.t + p.b + f.cloudExtraH();
  };
})(window.Atoll);
