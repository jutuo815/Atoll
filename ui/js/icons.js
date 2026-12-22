/* 图标与徽章（Design System V2）
 *
 * 规则（方案 §3）：
 *   · Agent 徽章外圈就是 Atoll 品牌 mark 本体（一圈留缺口的环 + 一颗豆）：
 *     几何沿用 `atoll_logo.svg`（viewBox 140..884），环 r=320、线宽 92、豆在右上 45°、r=72；
 *   · **零缝隙贴合**：徽章不再有灰底盘，内部图标包在 `.agb-core` 里（74% 直径、
 *     正圆裁剪），与环内弧 0px 贴合；
 *   · **豆 = 状态灯，环 = 状态仪表**：
 *       在跑   → 整个环礁（环 + 豆）顺时针匀速旋转，豆常亮；内部图标静止；
 *       等你   → 环静止，豆琥珀脉冲；
 *       出错   → 环静止，豆朱红快闪；
 *       闲着   → 环静止，豆薄荷轻柔呼吸；
 *       没开启 → 整体压低，豆冷灰极缓微闪。
 *   · 模块图标统一回归中性单色（tint 参数保留签名但不再上七彩糖果色）。
 */
(function (I) {
  /** Atoll 环标：环 + 豆。工作时旋转整个 svg（不再需要 .mk-orbit 包装） */
  const MARK = `<svg class="mk" viewBox="140 140 744 744" aria-hidden="true"><path class="mk-ring" d="M 812.70 402.55 A 320 320 0 1 1 621.45 211.30" fill="none" stroke-width="92" stroke-linecap="round"/><circle class="mk-bean" cx="738.27" cy="285.73" r="72"/></svg>`;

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
    /** 「我自己」：豆包的头像；外面的环和豆由徽章自己套（见 MARK / app.css 的 .mk 系列） */
    me: `<img class="av" src="assets/doubao-avatar.png" alt="">`,
    warn: `<svg viewBox="0 0 24 24"><path d="M12 3 2.5 20h19L12 3z"/><path d="M12 10v4M12 17.2h.01"/></svg>`,
    retry: `<svg viewBox="0 0 24 24"><path d="M20 12a8 8 0 1 1-2.4-5.7"/><path d="M20 4v4h-4"/></svg>`,
    gear: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3.2"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/></svg>`,
    dot: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3" fill="currentColor" stroke="none"/></svg>`,
  };

  /** 通用徽章：中性单色图标（tint 仅保留签名兼容旧调用，不再映射糖果色） */
  const badge = (tint, icon, extra = "") =>
    `<span class="badge${extra ? ` ${extra}` : ""}">${icon}</span>`;

  /** Agent 徽章：Atoll 环标在外，应用自己的图标零缝隙嵌在内圈（.agb-core） */
  const agentBadge = (row) => {
    const state = (row && row.state) || "";
    const off = row && row.running === false ? " off" : "";
    if (row && row.self) {
      return `<span class="badge agent self has-icon ${state}${off}"><span class="agb-core">${ICON.me}</span>${MARK}</span>`;
    }
    const inner = row && row.icon
      ? `<img src="${row.icon}" alt="">`
      : `<span class="ch">${I.esc((row && (row.letter || (row.app || "?").slice(0, 1).toUpperCase())) || "?")}</span>`;
    const cls = `badge agent ${state}${off}${row && row.icon ? " has-icon" : ""}`;
    return `<span class="${cls}"><span class="agb-core">${inner}</span>${MARK}</span>`;
  };

  /* ── 天气专用：**彩色**图标（2% 语义色豁免：天气本身需要人眼瞬间捕捉）────────
   * 云是灰蓝渐变感、雨滴是蓝色、雪是青蓝、雷是琥珀、雾是浅灰蓝。
   * 雨的滴数 = 雨量档：1 小 / 2 中 / 3 大 / 4 暴（见 weather.rs 的 rain_level）。 */
  const CLOUD_BODY = `<path d="M7.4 16.4h9.2a3.3 3.3 0 0 0 .2-6.6 5.2 5.2 0 0 0-9.9 1.3 2.9 2.9 0 0 0 .5 5.3z" fill="#AFC4DE" stroke="#7E97B8" stroke-width=".9"/>`;
  const CLOUD_SHADE = `<path d="M8.6 16.4h7.9a3.3 3.3 0 0 0 1.9-.6 3.3 3.3 0 0 1-1.8.6H8.6z" fill="#8FA7C4" stroke="none"/>`;

  const drop = (x, y, s = 1) =>
    `<path d="M${x} ${y}c${0.95 * s} ${1.25 * s} ${1.45 * s} ${2 * s} ${1.45 * s} ${2.6 * s}a${1.45 * s} ${1.45 * s} 0 0 1-${2.9 * s} 0c0-.6 ${0.5 * s}-${1.35 * s} ${1.45 * s}-${2.6 * s}z" fill="#2F8CF0" stroke="none"/>`;

  /** 云的雨：n = 1..4 滴，滴数越多排得越满 */
  const rainy = (n) => {
    const xs = n === 1 ? [11] : n === 2 ? [8.6, 13.6] : n === 3 ? [7.6, 11.4, 15.2] : [6.6, 9.9, 13.2, 16.5];
    const drops = xs.map((x) => drop(x - 1.4, 17.4)).join("");
    return `<svg viewBox="0 0 24 24">${CLOUD_BODY}${CLOUD_SHADE}${drops}</svg>`;
  };

  const WX = {
    sun: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="4.6" fill="#FFC247" stroke="#F5A623" stroke-width=".8"/>
      <g stroke="#FFB020" stroke-width="1.9" stroke-linecap="round"><path d="M12 2.2v2.3M12 19.5v2.3M2.2 12h2.3M19.5 12h2.3M4.8 4.8l1.7 1.7M17.5 17.5l1.7 1.7M4.8 19.2l1.7-1.7M17.5 6.5l1.7-1.7"/></g></svg>`,
    sunCloud: `<svg viewBox="0 0 24 24"><circle cx="8.6" cy="8.6" r="3.5" fill="#FFC247" stroke="#F5A623" stroke-width=".7"/>
      <g stroke="#FFB020" stroke-width="1.5" stroke-linecap="round"><path d="M8.6 2.4v1.7M2.4 8.6H4M4.2 4.2l1.2 1.2M13 4.2l-1.2 1.2"/></g>
      <path d="M12.4 18.6h7.1a2.7 2.7 0 0 0 .2-5.4 4.3 4.3 0 0 0-8.1 1 2.4 2.4 0 0 0 .8 4.4z" fill="#AFC4DE" stroke="#7E97B8" stroke-width=".9"/></svg>`,
    cloud: `<svg viewBox="0 0 24 24">${CLOUD_BODY}${CLOUD_SHADE}</svg>`,
    rain1: rainy(1),
    rain2: rainy(2),
    rain3: rainy(3),
    rain4: rainy(4),
    snow: `<svg viewBox="0 0 24 24">${CLOUD_BODY}${CLOUD_SHADE}
      <g stroke="#2FA8E0" stroke-width="1.5" stroke-linecap="round">
        <path d="M8.4 17.6v3.2M7.1 18.3l2.6 1.8M9.7 18.3l-2.6 1.8"/>
        <path d="M15.6 17.6v3.2M14.3 18.3l2.6 1.8M16.9 18.3l-2.6 1.8"/>
      </g></svg>`,
    thunder: `<svg viewBox="0 0 24 24"><path d="M7.4 15.4h9.2a3.3 3.3 0 0 0 .2-6.6 5.2 5.2 0 0 0-9.9 1.3 2.9 2.9 0 0 0 .5 5.3z" fill="#A8B6CC" stroke="#7E93B0" stroke-width=".8"/>
      <path d="M12.8 15.4 10.4 19h2.2l-.9 3.4 3.9-4.9h-2.3l1-2.1z" fill="#FFC83D" stroke="none"/></svg>`,
    fog: `<svg viewBox="0 0 24 24">${CLOUD_BODY}
      <g stroke="#9FB0C6" stroke-width="1.5" stroke-linecap="round"><path d="M5.4 19h13M7 21.2h10"/></g></svg>`,
    /** 冰冻（道路结冰）：蓝警的底色块 + 霜花 */
    ice: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9.4" fill="#2F7EF0" stroke="none"/>
      <g stroke="#EAF3FF" stroke-width="1.5" stroke-linecap="round"><path d="M12 5.2v13.6M6.1 8.6l11.8 6.8M17.9 8.6 6.1 15.4"/></g></svg>`,
  };

  I.icons = ICON;
  I.wx = WX;
  I.badge = badge;
  I.agentBadge = agentBadge;
  I.mark = MARK;
})(window.Atoll);