/* 图标与徽章：全岛统一 20×20 圆形徽章
 *
 * 徽章规则（方案 §9.2 / §17）：
 *   · Agent 徽章外圈就是 Atoll 品牌 mark 本体（一圈留缺口的环 + 一颗豆），几何直接照抄资产里的
 *     `atoll_assets/svg/atoll_logo.svg`（viewBox 裁到图形外接框 140..884，环 r=320、线宽 104、
 *     豆在右上 45°、r=66——比原图 54 大一点点，因为它在 20px 下要当状态灯用）；
 *   · **豆 = 状态**：在跑 → 绿且顺时针绕着环转；等你 → 琥珀闪；出错 → 红闪；闲着 → 薄荷常亮；
 *     没开 → 变淡慢闪。环本身不转（缺口位置固定），转的是豆。
 *   · 例外只有一个：截图是虚线取景框。
 */
(function (I) {
  /** Atoll 环标：环 + 豆。豆放在 <g class="mk-orbit"> 里，CSS 一转就是「豆在环上绕圈」 */
  const MARK = `<svg class="mk" viewBox="140 140 744 744" aria-hidden="true"><path class="mk-ring" d="M 812.70 402.55 A 320 320 0 1 1 621.45 211.30" fill="none" stroke-width="104" stroke-linecap="round"/><g class="mk-orbit"><circle class="mk-bean" cx="738.27" cy="285.73" r="66"/></g></svg>`;

  const ICON = {
    clock: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/><line class="hh" x1="12" y1="12" x2="12" y2="8"/><line class="mm" x1="12" y1="12" x2="12" y2="6.4"/></svg>`,
    sun: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg>`,
    cloud: `<svg viewBox="0 0 24 24"><path d="M7 18h10a3.5 3.5 0 0 0 .2-7 5.5 5.5 0 0 0-10.5 1.3A3.1 3.1 0 0 0 7 18z"/></svg>`,
    rain: `<svg viewBox="0 0 24 24"><path d="M7 15h10a3.5 3.5 0 0 0 .2-7 5.5 5.5 0 0 0-10.5 1.3A3.1 3.1 0 0 0 7 15z"/><path d="M9 18.5 8 21M13 18.5 12 21M17 18.5 16 21"/></svg>`,
    snow: `<svg viewBox="0 0 24 24"><path d="M7 15h10a3.5 3.5 0 0 0 .2-7 5.5 5.5 0 0 0-10.5 1.3A3.1 3.1 0 0 0 7 15z"/><path d="M9 19h.01M13 19h.01M17 19h.01M11 21.5h.01M15 21.5h.01"/></svg>`,
    battery: `<svg viewBox="0 0 24 24"><rect x="2" y="7" width="16" height="10" rx="2.5"/><path d="M21.5 10.5v3"/><rect x="4.6" y="9.6" width="6" height="4.8" rx="1" fill="currentColor" stroke="none"/></svg>`,
    wallet: `<svg viewBox="0 0 24 24"><path d="M4.8 8.2V7.1a1.9 1.9 0 0 1 1.9-1.9h9.8"/><rect x="3.1" y="8.2" width="17.8" height="10.4" rx="2.6"/><path d="M16.4 13.4h2.6"/></svg>`,
    search: `<svg viewBox="0 0 24 24"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>`,
    feed: `<svg viewBox="0 0 24 24"><path d="M13 2 3 14h9l-1 8 10-12h-9l1-8z"/></svg>`,
    tray: `<svg viewBox="0 0 24 24"><path d="M4 14v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4"/><path d="M12 3v10"/><path d="m8 9 4 4 4-4"/></svg>`,
    clip: `<svg viewBox="0 0 24 24"><circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M20 4 8.12 15.88M14.47 14.48 20 20M8.12 8.12 12 12"/></svg>`,
    user: `<svg viewBox="0 0 24 24"><circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/></svg>`,
    /** 「我自己」：豆包的头像；外面的环和豆由徽章自己套（见 MARK / app.css 的 .mk 系列） */
    me: `<img class="av" src="assets/doubao-avatar.png" alt="">`,
    warn: `<svg viewBox="0 0 24 24"><path d="M12 3 2.5 20h19L12 3z"/><path d="M12 10v4M12 17.2h.01"/></svg>`,
    retry: `<svg viewBox="0 0 24 24"><path d="M20 12a8 8 0 1 1-2.4-5.7"/><path d="M20 4v4h-4"/></svg>`,
    gear: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3.2"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/></svg>`,
    dot: `<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3" fill="currentColor" stroke="none"/></svg>`,
  };

  /** 徽章：灰底方块 + 上色图标。tint 是 token 名（clock/wx/quota/…） */
  const badge = (tint, icon, extra = "") =>
    `<span class="badge${tint ? ` c-${tint}` : ""}${extra ? ` ${extra}` : ""}">${icon}</span>`;

  /** Agent 徽章：Atoll 环标在外，应用自己的图标在内；**环上的豆 = 状态灯** */
  const agentBadge = (row) => {
    const state = (row && row.state) || "";
    const off = row && row.running === false ? " off" : "";
    if (row && row.self) {
      // 「我自己」：头像在环里，没有状态外圈——状态只由那颗豆表达（避免两套语言）
      return `<span class="badge agent self has-icon ${state}${off}">${MARK}${ICON.me}</span>`;
    }
    const inner = row.icon
      ? `<img src="${row.icon}" alt="">`
      : I.esc(row.letter || (row.app || "?").slice(0, 1).toUpperCase());
    const cls = `agent ${state}${off}${row.icon ? " has-icon" : ""}`;
    return `<span class="badge ${cls}">${MARK}${inner}</span>`;
  };

  /* ── 天气专用：**彩色**图标（不用 currentColor，跟着天气自己上色）───────────
   * 云是灰蓝渐变感、雨滴是蓝色、雪是青蓝、雷是琥珀、雾是浅灰蓝。
   * 雨的滴数 = 雨量档：1 小 / 2 中 / 3 大 / 4 暴（见 weather.rs 的 rain_level）。
   * 这些图形只用于天气（长条 + 面板），徽章仍走单色线条，两套不混。 */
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
