/* 天气（模块 id: weather）
 *
 * 图形是**彩色**的一套（I.wx，唯一豁免 2% 规则的模块）：云灰蓝、雨滴蓝、雪青蓝、
 * 雷琥珀、雾浅灰蓝；雨的滴数就是雨量档（1 小 / 2 中 / 3 大 / 4 暴）。
 *
 * V2 面板（对标 Apple Weather Widget）：
 *   · Hero：大号温度 32px/600 + 精绘气象图标 + 地点/体感/风速/今日区间两行精炼排布；
 *   · 预警：去粗框，极淡语义色底 + 左侧 3px 色条；
 *   · 未来 6 小时 / 未来 7 天：统一微抬升底块（--shell-elevated），无第二层边框；
 *   · 7 天行内附横向迷你温差进度条，一眼看出冷暖跨度。
 */
(function (I) {
  const iconOf = (code) => I.wx[code] || I.wx.cloud;

  /* 温标：后端快照始终是摄氏；℉ 在渲染时换算，不重复转换 */
  const wcfg = () => ((I.cfg && I.cfg.get && I.cfg.get().weather) || {});
  const isF = () => wcfg().unit === "f";
  const toF = (c) => Math.round((Number(c) * 9) / 5 + 32);
  const temp = (c) => (c == null ? "--" : String(isF() ? toF(c) : Math.round(Number(c))));
  const alertOn = () => wcfg().alert_notify !== false;

  /* 14px 线性图标（currentColor 继承卡片语义色），不使用 emoji */
  const ICON_WARN =
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4 3.5 18h17z"/><path d="M12 10v4"/><path d="M12 16.5h.01"/></svg>';
  const ICON_DROP =
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.5s6 6.6 6 11a6 6 0 0 1-12 0c0-4.4 6-11 6-11z"/></svg>';
  const ICON_SNOW =
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v18M4.2 7.5l15.6 9M19.8 7.5l-15.6 9"/></svg>';

  /** 预警条：级别决定语义色与极淡底色（蓝/黄/橙/红） */
  const chip = (w) =>
    `<span class="wx-warn lv-${I.esc(w.level)}"><i class="wx-warn-ic">${ICON_WARN}</i><b>${I.esc(w.name)}</b><span>${I.esc(w.why || "")}</span></span>`;

  /** 未来几小时下雨的摘要，一句话说清"几小时后、多大、下多久" */
  function rainLine(r) {
    if (!r) return "";
    const when = r.start_h === 0 ? "现在就在下" : `${r.start_h} 小时后开始下`;
    const tail = r.len_h > 1 ? `，约 ${r.len_h} 小时` : "";
    const peak = r.peak_mm >= 2.5 ? `，峰值 ${r.peak_mm.toFixed(1)} mm/h` : "";
    return `<div class="wx-rain"><i class="rd ${"l" + r.level}"></i><span class="wx-rain-t"><b>${I.esc(when)}</b><span>${I.esc(r.level_text)}${I.esc(tail)}${I.esc(peak)}</span></span></div>`;
  }

  I.registry.defineModule({
    id: "weather",
    title: "天气",
    icon: I.icons.sun,
    tint: "wx",
    order: 40,

    render: ({ data }) => {
      const d = data || {};
      const hours = d.hours || [];
      const warns = alertOn() ? d.warn || [] : [];
      const days = d.days || [];

      const tempVal = d.temp_c != null ? temp(d.temp_c) : "--";
      const aqi = d.aqi && d.aqi.aqi != null ? `空气 ${d.aqi.aqi}${d.aqi.category ? " " + d.aqi.category : ""}` : "";
      const line1 = [
        d.place || "",
        d.feels_c != null ? `体感 ${temp(d.feels_c)}°` : "",
        d.wind != null ? `风 ${d.wind} m/s` : "",
        aqi,
      ]
        .filter(Boolean)
        .join(" · ");
      const line2 = d.tmax != null && d.tmin != null ? `今日 ${temp(d.tmin)}° ~ ${temp(d.tmax)}°` : "";

      const hourCells = hours
        .map(
          (h) => `<div class="wx-h">
            <span class="wx-ht">${I.esc(h.t)}时</span>
            <span class="wx-hi">${iconOf(h.icon)}</span>
            <span class="wx-hv">${temp(h.temp)}°</span>
            <span class="wx-hp">${h.prob ? h.prob + "%" : ""}</span>
          </div>`
        )
        .join("");

      // 7 天温差条：以这几天的最低温 / 最高温为全局区间算每格的相对位置
      const lows = days.map((x) => Number(x.tmin)).filter((n) => Number.isFinite(n));
      const highs = days.map((x) => Number(x.tmax)).filter((n) => Number.isFinite(n));
      const lo = lows.length ? Math.min(...lows) : 0;
      const hi = highs.length ? Math.max(...highs) : 1;
      const span = Math.max(1, hi - lo);

      // 雨雪概率只在 ≥30% 时写，别让每行都挂个 0%
      const dayCells = days
        .map((x) => {
          const tmin = Number(x.tmin);
          const tmax = Number(x.tmax);
          const left = Number.isFinite(tmin) ? Math.max(0, Math.min(100, ((tmin - lo) / span) * 100)) : 0;
          const rawW = Number.isFinite(tmin) && Number.isFinite(tmax) ? ((tmax - tmin) / span) * 100 : 30;
          const width = Math.max(8, Math.min(100 - left, rawW));
          const dMin = temp(x.tmin);
          const dMax = temp(x.tmax);
          return `<div class="wx-d${x.today ? " today" : ""}" title="${I.esc(
            `${x.date} ${x.wd} · ${dMin}° ~ ${dMax}°${x.prob ? ` · 降水概率 ${x.prob}%` : ""}${
              x.mm ? ` · 约 ${x.mm} mm` : ""
            }`
          )}">
            <span class="wx-dw">${x.today ? "今天" : I.esc(x.wd || (x.date || "").slice(5))}</span>
            <span class="wx-di">${iconOf(x.icon)}</span>
            <span class="wx-dp">${x.prob >= 30 ? x.prob + "%" : ""}</span>
            <span class="wx-dmin">${dMin}°</span>
            <span class="wx-range"><i style="left:${left.toFixed(1)}%;width:${width.toFixed(1)}%"></i></span>
            <span class="wx-dmax">${dMax}°</span>
          </div>`;
        })
        .join("");

      // 分钟级降水提醒（和风 minutely/5m）：如「20 分钟后开始下雪」
      const nc = d.nowcast;
      const ncIcon = nc && nc.kind === "snow" ? ICON_SNOW : ICON_DROP;
      const nowLine =
        nc && nc.text
          ? `<div class="wx-nowcast k-${I.esc(nc.kind || "rain")}"><i class="wx-warn-ic">${ncIcon}</i><b>${I.esc(nc.text)}</b>${
              nc.summary ? `<span>${I.esc(nc.summary)}</span>` : ""
            }</div>`
          : "";

      return `
        <div class="wx-hero">
          <span class="wx-ico">${iconOf(d.code)}</span>
          <div class="wx-hero-main">
            <div class="wx-hero-top">
              <span class="wx-temp">${I.esc(tempVal)}<span class="wx-deg">°</span></span>
              <span class="wx-desc">${I.esc(d.desc || "")}</span>
            </div>
            ${line1 ? `<div class="wx-hero-sub">${I.esc(line1)}</div>` : ""}
            ${line2 ? `<div class="wx-hero-sub">${I.esc(line2)}</div>` : ""}
          </div>
        </div>
        ${warns.length ? `<div class="wx-warns">${warns.map(chip).join("")}</div>` : ""}
        ${nowLine}
        ${hourCells ? `<div class="wx-hours">${hourCells}</div>` : ""}
        ${rainLine(d.rain)}
        ${dayCells ? `<div class="wx-days-h">未来 7 天</div><div class="wx-days">${dayCells}</div>` : ""}`;
    },

    /** 长条上：彩色天气图标 + 温度；6 小时内有雨雪就在温度后面挂一个小标；
     *  橙/红官方预警时主动展示简短提示（最高级别优先） */
    barItem: ({ data }) => {
      if (!data || data.temp_c == null) {
        return `<span class="wx">${iconOf("cloud")}<b>--</b></span>`;
      }
      const r = data.rain;
      const wet = r && r.start_h !== undefined && r.start_h <= 6;
      const nc = data.nowcast;
      const ncSoon = nc && nc.text && nc.start_min >= 0 && nc.start_min <= 60;
      const tag = ncSoon
        ? `${nc.text.replace(/^正在[下雨雪]+，?/, "").replace(/^约 /, "").slice(0, 6)}`
        : r
        ? r.start_h === 0
          ? r.snow
            ? "雪"
            : "雨"
          : `${r.start_h}h`
        : "";
      const warns = alertOn() ? data.warn || [] : [];
      const rank = { red: 4, orange: 3, yellow: 2, blue: 1 };
      const top = warns.slice().sort((a, b) => (rank[b.level] || 0) - (rank[a.level] || 0))[0];
      const strong = alertOn() && top && (top.level === "orange" || top.level === "red");
      const short =
        strong && top
          ? `${String(top.name || "气象预警").replace(/预警$/, "")}${top.level === "red" ? "红警" : "橙警"}`
          : "";
      return `<span class="wx" title="${I.esc(
        (data.desc || "") +
          (nc && nc.text ? ` · ${nc.text}` : "") +
          (r ? ` · ${r.start_h === 0 ? "正在下" : `${r.start_h} 小时后`}${r.level_text}` : "") +
          (top ? ` · ${top.name} ${top.level}` : "")
      )}">${iconOf(data.code)}<b>${temp(data.temp_c)}°</b>${
        strong ? `<i class="wx-alert lv-${I.esc(top.level)}">${I.esc(short)}</i>` : ""
      }${
        ncSoon && !strong
          ? `<i class="wx-drop l${nc.kind === "snow" ? "snow" : ""}">${I.esc(tag)}</i>`
          : wet && !strong
          ? `<i class="wx-drop l${r.level}${r.snow ? " snow" : ""}">${I.esc(tag)}</i>`
          : ""
      }</span>`;
    },
  });
})(window.Atoll);