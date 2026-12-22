/* 天气（模块 id: weather）
 *
 * 图形是**彩色**的一套（I.wx）：云灰蓝、雨滴蓝、雪青蓝、雷琥珀、雾浅灰蓝；
 * 雨的滴数就是雨量档（1 小 / 2 中 / 3 大 / 4 暴）。
 * 面板上给出：现在、体感/风/今日高低温、预警片（推算）、未来 6 小时、下雨摘要。
 * 取不到数据时框架保留上一份 data，所以图标不会因为一次失败变灰。
 */
(function (I) {
  const iconOf = (code) => I.wx[code] || I.wx.cloud;

  /** 预警片：级别决定颜色（蓝/黄/橙/红） */
  const chip = (w) =>
    `<span class="wx-warn lv-${I.esc(w.level)}"><b>${I.esc(w.name)}</b><span>${I.esc(w.why || "")}</span></span>`;

  /** 未来几小时下雨的摘要，一句话说清"几小时后、多大、下多久" */
  function rainLine(r) {
    if (!r) return "";
    const when = r.start_h === 0 ? "现在就在下" : `${r.start_h} 小时后开始下`;
    const tail = r.len_h > 1 ? `，约 ${r.len_h} 小时` : "";
    const peak = r.peak_mm >= 2.5 ? `，峰值 ${r.peak_mm.toFixed(1)} mm/h` : "";
    // 中文不隔空格：`b` 和后面那句必须在同一个包起来的节点里，
    // 否则 `.wx-rain{gap:7px}` 会在"现在就在下"和"小雪"之间塞出 7px 的空档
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
      const warns = d.warn || [];

      const temp = d.temp_c != null ? `${d.temp_c}°` : "--";
      const range =
        d.tmax != null && d.tmin != null ? `今日 ${d.tmin}° ~ ${d.tmax}°` : "";
      const meta = [
        d.feels_c != null ? `体感 ${d.feels_c}°` : "",
        d.wind != null ? `风 ${d.wind} m/s` : "",
        range,
        d.place || "",
      ]
        .filter(Boolean)
        .join(" · ");

      const hourCells = hours
        .map(
          (h) => `<div class="wx-h">
            <span class="wx-ht">${I.esc(h.t)}时</span>
            <span class="wx-hi">${iconOf(h.icon)}</span>
            <span class="wx-hv">${h.temp}°</span>
            <span class="wx-hp">${h.prob ? h.prob + "%" : ""}</span>
          </div>`
        )
        .join("");

      // 未来 7 天：一天一格，窄条不折行；雨雪概率只在 ≥30% 时写，别让每格都挂个 0%
      const dayCells = (d.days || [])
        .map(
          (x) => `<div class="wx-d${x.today ? " today" : ""}" title="${I.esc(
            `${x.date} ${x.wd} · ${x.tmin}° ~ ${x.tmax}°${x.prob ? ` · 降水概率 ${x.prob}%` : ""}${
              x.mm ? ` · 约 ${x.mm} mm` : ""
            }`
          )}">
            <span class="wx-dw">${x.today ? "今天" : I.esc(x.wd || x.date.slice(5))}</span>
            <span class="wx-di">${iconOf(x.icon)}</span>
            <span class="wx-dt"><b>${x.tmax}°</b><i>${x.tmin}°</i></span>
            <span class="wx-dp">${x.prob >= 30 ? x.prob + "%" : ""}</span>
          </div>`
        )
        .join("");

      return `
        <div class="wx-big">
          <span class="wx-ico">${iconOf(d.code)}</span>
          <span class="wx-temp">${temp}</span>
          <span class="wx-desc">${I.esc(d.desc || "")}</span>
          <span class="wx-meta">${I.esc(meta)}</span>
        </div>
        ${warns.length ? `<div class="wx-warns">${warns.map(chip).join("")}</div>` : ""}
        ${hourCells ? `<div class="wx-hours">${hourCells}</div>` : ""}
        ${rainLine(d.rain)}
        ${dayCells ? `<div class="wx-days-h">未来 7 天</div><div class="wx-days">${dayCells}</div>` : ""}`;
    },

    footer: (data) => (data && data.source ? I.esc(data.source) : ""),

    /** 长条上：彩色天气图标 + 温度；6 小时内有雨雪就在温度后面挂一个小标 */
    barItem: ({ data }) => {
      if (!data || data.temp_c == null) {
        return `<span class="wx">${iconOf("cloud")}<b>--</b></span>`;
      }
      const r = data.rain;
      const wet = r && r.start_h !== undefined && r.start_h <= 6;
      const tag = r ? (r.start_h === 0 ? (r.snow ? "雪" : "雨") : `${r.start_h}h`) : "";
      return `<span class="wx" title="${I.esc(
        (data.desc || "") + (r ? ` · ${r.start_h === 0 ? "正在下" : `${r.start_h} 小时后`}${r.level_text}` : "")
      )}">${iconOf(data.code)}<b>${data.temp_c}°</b>${
        wet ? `<i class="wx-drop l${r.level}${r.snow ? " snow" : ""}">${tag}</i>` : ""
      }</span>`;
    },
  });
})(window.Atoll);
