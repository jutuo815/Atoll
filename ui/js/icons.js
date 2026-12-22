/* 图标与徽章（Design System V3）
 *
 * 规则：
 *   · Agent 徽章外圈就是 Atoll 品牌 mark 本体（一圈留缺口的环 + 一颗豆）：
 *     几何严格沿用 `atoll_logo.svg`（viewBox 140 140 744 744），环 r=320、线宽 76、豆在右上 45°、r=56；
 *   · **零缝隙贴合**：内部图标包在 `.agb-core` 里（74% 直径、正圆裁剪）；
 *   · **豆 = 状态灯，环 = 状态仪表**：
 *       在跑   → 整个环礁（环 + 豆）顺时针匀速旋转，豆常亮；内部图标静止；
 *       等你   → 环静止，豆琥珀脉冲；
 *       出错   → 环静止，豆朱红快闪；
 *       闲着   → 环静止，豆薄荷轻柔呼吸；
 *       没开启 → 整体压低，豆冷灰极缓微闪。
 *   · 模块图标统一回归中性单色。
 *   · **天气图标（V3 高清资产）**：ui/assets/weather/*.png（透明底 256px，Lanczos 下采样到 17px），
 *     不再用手绘 SVG；雨量档位：rain1 小 / rain2 中 / rain3·rain4 大·暴（共用暴雨图）。
 */
(function (I) {
  /** 徽章为单个 SVG，严格沿用官方 atoll_logo.svg 原始坐标（viewBox 140..884）：
   *   内部应用 Logo 裁到 r=272，环内缘 320-76/2=282，留 10 单位过渡，绝不溢出；
   *   外圈环礁包在 <g class="mk-spin"> 里围绕 (512,512) 旋转；
   *   SVG 内文字绝不使用 fill="currentColor"，统一走 .agb-ch 的 CSS 填充。 */
  let badgeUid = 0;
  const MARK_SPIN = `<g class="mk-spin"><path class="mk-ring" d="M 812.70 402.55 A 320 320 0 1 1 621.45 211.30" fill="none" stroke-width="76" stroke-linecap="round"/><circle class="mk-bean" cx="738.27" cy="285.73" r="56"/></g>`;

  /** 单个徽章 SVG（不含外层 span）：row = { app, letter, icon } */
  const agentSvg = (row) => {
    const cid = `agb-c${++badgeUid}`;
    const icon = row && row.icon;
    const letter = I.esc(
      (row && (row.letter || (row.app || "?").slice(0, 1).toUpperCase())) || "?"
    );
    const inner = icon
      ? `<image href="${icon}" x="240" y="240" width="544" height="544" preserveAspectRatio="xMidYMid slice" clip-path="url(#${cid})"/>`
      : `<text class="agb-ch" x="512" y="518" font-size="280" text-anchor="middle" dominant-baseline="central">${letter}</text>`;
    return `<svg class="agb-svg" viewBox="140 140 744 744" shape-rendering="geometricPrecision" aria-hidden="true"><defs><clipPath id="${cid}"><circle cx="512" cy="512" r="272"/></clipPath></defs>${inner}${MARK_SPIN}</svg>`;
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
  };

  const badge = (tint, icon, extra = "") =>
    `<span class="badge${extra ? ` ${extra}` : ""}">${icon}</span>`;

  const agentBadge = (row) => {
    const state = (row && row.state) || "";
    const off =
      row && (row.online === false || (row.online === undefined && row.running === false)) ? " off" : "";
    const cls = `badge agent${state ? " " + state : ""}${off}${row && row.icon ? " has-icon" : ""}`;
    return `<span class="${cls}">${agentSvg(row)}</span>`;
  };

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
  I.agentSvg = agentSvg;
})(window.Atoll);