/* 图标与徽章（Design System V3.4）
 *
 * 规则：
 *   · Agent 徽章外圈就是 Atoll 品牌 mark 本体（一圈留缺口的环 + 一颗豆）：
 *     几何严格沿用 `atoll_logo.svg`（viewBox 140 140 744 744），环 r=320、线宽 76、豆在右上 45°、r=56；
 *   · **双层分离架构**：
 *       底层（静止）：中心应用 Logo / 字母，`.agb-core` 正圆裁切（直径 72%，落在环内缘以内，绝不溢出）；
 *       顶层（旋转）：外圈环礁（环 + 豆）由 Canvas 离屏预渲染成 256×256 高清透明 PNG DataURL，
 *         按「主题环色 + 状态豆色」组合缓存；`<img class="agb-ring">` 叠在底层之上，CSS 动画旋转该 <img>，
 *         256px 缩放到 24/26px，独立合成层 + GPU 高质量下采样，零毛边零闪烁；
 *   · **豆 = 状态灯，环 = 状态仪表**：豆色在预渲染图里固化
 *     （run 翡翠绿 / wait 琥珀 / err 朱红 / idle 薄荷 / off 冷灰）；
 *       在跑 → 环礁顺时针匀速旋转，豆常亮；其余状态环静止；
 *   · 模块图标统一回归中性单色。
 *   · **天气图标（V3 高清资产）**：ui/assets/weather/*.png（透明底 256px，Lanczos 下采样到 17px），
 *     不再用手绘 SVG；雨量档位：rain1 小 / rain2 中 / rain3·rain4 大·暴（共用暴雨图）。
 */
(function (I) {
  /* ── 环礁超采样预渲染 ──────────────────────────────────────────
   * 256×256 离屏 Canvas，100% 沿用官方坐标（viewBox 140..884）：
   *   ctx.scale(256/744, 256/744); ctx.translate(-140,-140)；
   *   环 path `M 812.70 402.55 A 320 320 0 1 1 621.45 211.30`（r=320, stroke-width=76,
   *   linecap=round, 不填充, stroke=环色）；豆 circle(738.27, 285.73, r=56, fill=豆色)。
   * 颜色实时取自 themes.css 变量；getComputedStyle 取不到（脚本先于样式加载等）时回退 ink 主题兜底常量，
   * 绝不让 img src 变成坏图。缓存 key =「环色|豆色」，主题切换后颜色变化自动生成新图，无需监听主题事件。 */
  const RING_FALLBACK = "rgba(240, 244, 250, 0.78)"; // ink --mk-ring
  const BEAN_VAR = {
    run: "--st-run",
    wait: "--st-wait",
    err: "--st-err",
    idle: "--st-idle",
    off: "--st-off",
  };
  const BEAN_FALLBACK = {
    run: "#30c48d",
    wait: "#e8a838",
    err: "#e5534b",
    idle: "#4fd1c5",
    off: "#525866",
  };
  const RING_PATH = "M 812.70 402.55 A 320 320 0 1 1 621.45 211.30";

  const cssVar = (name, fallback) => {
    try {
      const v = getComputedStyle(document.documentElement).getPropertyValue(name);
      const t = v && v.trim();
      return t || fallback;
    } catch (e) {
      return fallback;
    }
  };

  const ringCache = new Map();

  function drawRing(ringColor, beanColor) {
    const S = 256;
    const canvas = document.createElement("canvas");
    canvas.width = S;
    canvas.height = S;
    const ctx = canvas.getContext("2d");
    ctx.scale(S / 744, S / 744);
    ctx.translate(-140, -140);
    // 环（不填充，round 线帽）
    const ringPath = new Path2D(RING_PATH);
    ctx.lineWidth = 76;
    ctx.lineCap = "round";
    ctx.strokeStyle = ringColor;
    ctx.stroke(ringPath);
    // 豆（状态色）
    ctx.beginPath();
    ctx.arc(738.27, 285.73, 56, 0, Math.PI * 2);
    ctx.fillStyle = beanColor;
    ctx.fill();
    return canvas.toDataURL("image/png");
  }

  /** 返回某状态下的环礁高清 PNG DataURL（按「环色|豆色」缓存）。
   *  state: run / wait / err / ""（在线待命）/ off；off 强制冷灰豆色。 */
  function agentRingSrc(state, off) {
    const beanKey = off ? "off" : BEAN_VAR[state] ? state : "idle";
    const ring = cssVar("--mk-ring", RING_FALLBACK);
    const bean = cssVar(BEAN_VAR[beanKey], BEAN_FALLBACK[beanKey]);
    const key = ring + "|" + bean;
    let url = ringCache.get(key);
    if (!url) {
      url = drawRing(ring, bean);
      if (ringCache.size >= 64) ringCache.clear(); // 防膨胀
      ringCache.set(key, url);
    }
    return url;
  }

  /** 状态白名单：仅 run/wait/err/idle 合法，其余未知值一律回落 idle，防脏状态串进 class */
  const STATE_WHITELIST = new Set(["run", "wait", "err", "idle"]);
  const normState = (row) => {
    const raw = row && row.state;
    return STATE_WHITELIST.has(raw) ? raw : "idle";
  };

  /** 归一化首字：优先 row.letter，缺省取 app 首字符大写；再兜底 "?" */
  const letterOf = (row) =>
    (row && (row.letter || (row.app || "?").slice(0, 1).toUpperCase())) || "?";

  /** 仅接受 #RRGGBB；旧数据 / 非法值 / 缺失一律返回 ""，回退旧配色，绝不让底色出现脏色 */
  const brandOf = (row) => {
    const c = row && row.brand_color;
    return typeof c === "string" && /^#[0-9a-fA-F]{6}$/.test(c) ? c : "";
  };

  /** 按品牌色亮度选白 / 深字：深底白字、浅底深字，避免对比度不足 */
  const brandTextOn = (hex) => {
    const n = parseInt(hex.slice(1), 16);
    const r = (n >> 16) & 255;
    const g = (n >> 8) & 255;
    const b = n & 255;
    const lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
    return lum > 0.6 ? "#1f2937" : "#ffffff";
  };

  /** .agb-core 内部内容（纯图标或首字）：独立导出供增量刷新原地替换，不经过外圈 ring */
  const coreInner = (row) => {
    const icon = row && row.icon;
    const letter = I.esc(letterOf(row));
    const brand = brandOf(row);
    // 无图标时用品牌色做首字徽章底色（替代死灰）；有图标时品牌色不参与渲染
    return icon
      ? `<img class="agb-ico" src="${I.attrUrl(icon)}" alt="" draggable="false">`
      : `<span class="agb-ch${brand ? " has-brand" : ""}"${
          brand ? ` style="background:${brand};color:${brandTextOn(brand)}"` : ""
        }>${letter}</span>`;
  };

  /** 单个徽章内层（不含外层 span）：row = { app, letter, icon, brand_color, state, needs_action, online, running, icon_rev } */
  const agentSvg = (row) => {
    let tone = normState(row);
    if (row && row.needs_action) tone = "wait";
    const off =
      row && (row.online === false || (row.online === undefined && row.running === false));
    const src = agentRingSrc(tone, off);
    return `<span class="agb-core">${coreInner(row)}</span><img class="agb-ring" src="${src}" alt="" draggable="false">`;
  };

  /** 徽章外层需要记录的热更新标记：iconRev（图标缓存版本）+ letter（当前首字）。
      增量刷新据此判断 .agb-core 是否需要原地替换；这里绝不写 .agb-ring 相关属性。 */
  const badgeAttrs = (row) => {
    const rev = row && row.icon_rev != null ? String(row.icon_rev) : "";
    return `data-icon-rev="${I.esc(rev)}" data-letter="${I.esc(letterOf(row))}"`;
  };

  const agentBadgeClass = (row) => {
    const state = normState(row);
    const off =
      row && (row.online === false || (row.online === undefined && row.running === false)) ? " off" : "";
    return `badge agent${state ? " " + state : ""}${off}${row && row.icon ? " has-icon" : ""}`;
  };

  const agentBadge = (row) => {
    return `<span class="${agentBadgeClass(row)}" ${badgeAttrs(row)}>${agentSvg(row)}</span>`;
  };

  const ICON = {
    clock: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/><path d="M12 7.5V12l3 2"/></svg>`,
    sun: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg>`,
    cloud: `<svg viewBox="0 0 24 24"><path d="M7 18h10a3.5 3.5 0 0 0 .2-7 5.5 5.5 0 0 0-10.5 1.3A3.1 3.1 0 0 0 7 18z"/></svg>`,
    rain: `<svg viewBox="0 0 24 24"><path d="M7 15h10a3.5 3.5 0 0 0 .2-7 5.5 5.5 0 0 0-10.5 1.3A3.1 3.1 0 0 0 7 15z"/><path d="M9 18.5 8 21M13 18.5 12 21M17 18.5 16 21"/></svg>`,
    snow: `<svg viewBox="0 0 24 24"><path d="M7 15h10a3.5 3.5 0 0 0 .2-7 5.5 5.5 0 0 0-10.5 1.3A3.1 3.1 0 0 0 7 15z"/><path d="M9 19h.01M13 19h.01M17 19h.01M11 21.5h.01M15 21.5h.01"/></svg>`,
    battery: `<svg viewBox="0 0 24 24"><rect x="2" y="7" width="16" height="10" rx="2.5"/><path d="M21.5 10.5v3"/><rect x="4.6" y="9.6" width="6" height="4.8" rx="1" fill="currentColor" stroke="none"/></svg>`,
    wallet: `<svg viewBox="0 0 24 24"><path d="M4.8 8.2V7.1a1.9 1.9 0 0 1 1.9-1.9h9.8"/><rect x="3.1" y="8.2" width="17.8" height="10.4" rx="2.6"/><path d="M16.4 13.4h2.6"/></svg>`,
    search: `<svg viewBox="0 0 24 24"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>`,
    feed: `<svg viewBox="0 0 24 24"><path d="M13 2 3 14h9l-1 8 10-12h-9l1-8z"/></svg>`,
    tray: `<svg viewBox="0 0 24 24"><path d="M4 14v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4"/><path d="M12 3v10"/><path d="m8 9 4 4 4-4"/></svg>`,
    clip: `<svg viewBox="0 0 24 24"><path d="M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M20 16v2a2 2 0 0 1-2 2h-2M8 20H6a2 2 0 0 1-2-2v-2"/><path d="M9 9h6v6H9z"/></svg>`,
    user: `<svg viewBox="0 0 24 24"><circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/></svg>`,
    warn: `<svg viewBox="0 0 24 24"><path d="M12 3 2.5 20h19L12 3z"/><path d="M12 10v4M12 17.2h.01"/></svg>`,
    retry: `<svg viewBox="0 0 24 24"><path d="M20 12a8 8 0 1 1-2.4-5.7"/><path d="M20 4v4h-4"/></svg>`,
    gear: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3.2"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/></svg>`,
    dot: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3" fill="currentColor" stroke="none"/></svg>`,
    /* ── 设置中心导航：24×24 线性图标（stroke-width 1.75 由 CSS 统一施加）── */
    sliders: `<svg viewBox="0 0 24 24"><path d="M21 4h-7M10 4H3M21 12h-9M8 12H3M21 20h-5M12 20H3"/><path d="M14 2v4M8 10v4M16 18v4"/></svg>`,
    palette: `<svg viewBox="0 0 24 24"><path d="M12 3a9 9 0 0 0 0 18c1.2 0 1.6-.9 1.6-1.7 0-1.1-.9-1.4-.9-2.4 0-1 .8-1.7 1.8-1.7H17a4.5 4.5 0 0 0 4.5-4.5A8.5 8.5 0 0 0 12 3z"/><circle cx="7.5" cy="10" r="1"/><circle cx="10.5" cy="7" r="1"/><circle cx="15" cy="7" r="1"/><circle cx="17" cy="10.5" r="1"/></svg>`,
    layout: `<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></svg>`,
    grid: `<svg viewBox="0 0 24 24"><rect x="4" y="4" width="7" height="7" rx="1.5"/><rect x="13" y="4" width="7" height="7" rx="1.5"/><rect x="4" y="13" width="7" height="7" rx="1.5"/><rect x="13" y="13" width="7" height="7" rx="1.5"/></svg>`,
    weather: `<svg viewBox="0 0 24 24"><circle cx="8" cy="8" r="3"/><path d="M12.5 17h4a3.5 3.5 0 0 0 .2-7 5.5 5.5 0 0 0-10.5 1.3A3.1 3.1 0 0 0 7 17h5.5z"/></svg>`,
    cpu: `<svg viewBox="0 0 24 24"><rect x="6" y="6" width="12" height="12" rx="2"/><rect x="10" y="10" width="4" height="4"/><path d="M9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3"/></svg>`,
    keyboard: `<svg viewBox="0 0 24 24"><rect x="3" y="6" width="18" height="12" rx="2"/><path d="M7 10h.01M11 10h.01M15 10h.01M17 10h.01M7 14h10"/></svg>`,
    sparkle: `<svg viewBox="0 0 24 24"><path d="M12 3l2.2 6.8L21 12l-6.8 2.2L12 21l-2.2-6.8L3 12l6.8-2.2z"/></svg>`,
    info: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8h.01"/></svg>`,
  };

  const badge = (tint, icon, extra = "") =>
    `<span class="badge${extra ? ` ${extra}` : ""}">${icon}</span>`;

  /* ── 天气专用：高清 PNG 资产（ui/assets/weather/，透明底 256px）──────────────
   * 图标码与 weather.rs 一一对应：sun / partly / cloud / overcast / rain1..4 / snow / thunder / fog / ice */
  const W = (name) => `<img class="wx-img" src="assets/weather/${name}.png" alt="" draggable="false">`;
  const WX = {
    sun: W("sunny"),
    partly: W("partly"),
    cloud: W("cloudy"),
    overcast: W("overcast"),
    rain1: W("rain-light"),
    rain2: W("rain-moderate"),
    rain3: W("rain-storm"),
    rain4: W("rain-storm"),
    snow: W("snow"),
    thunder: W("thunder"),
    fog: W("fog"),
    ice: W("ice"),
  };

  I.icons = ICON;
  I.wx = WX;
  I.badge = badge;
  I.agentBadge = agentBadge;
  I.agentBadgeClass = agentBadgeClass;
  I.agentBadgeAttrs = badgeAttrs;
  I.agentLetter = letterOf;
  I.agentBrandTextOn = brandTextOn;
  I.agentCoreInner = coreInner;
  I.agentSvg = agentSvg;
  I.agentRingSrc = agentRingSrc;
})(window.Atoll);
