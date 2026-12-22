/* 万年历（模块 id: calendar）—— 数据来自后端 calendar.rs
 *
 * 网格只负责「这个月哪几天放假、哪天要补班」；下一个假期 / 下个补班的倒计时
 * 放在网格下面，用后端算好的 days，前端不自己算日期差（避免时区/闰年口径分裂）。
 *
 * V2：极简月网格 —— 28px/600 大标题 + 精炼今天信息、「今天」实心圆点、
 * 周末列头更柔、休/班用克制的微标（朱红 / 冷灰），去掉一切硬卡片外框。
 */
(function (I) {
  const WD = ["一", "二", "三", "四", "五", "六", "日"];

  I.registry.defineModule({
    id: "calendar",
    title: "万年历",
    icon: I.icons.clock,
    tint: "clock",
    order: 10,

    render: ({ data }) => {
      const cells = data.cells || [];
      const cellsHtml = cells
        .map((c) => {
          const cls = [
            "cal-cell",
            c.out ? "out" : "",
            c.today ? "today" : "",
            c.mark === "休" ? "rest" : "",
            c.mark === "班" ? "work" : "",
          ]
            .filter(Boolean)
            .join(" ");
          const mk = c.mark ? `<i class="cmark">${c.mark}</i>` : "";
          return `<div class="${cls}"${c.tag ? ` title="${I.esc(c.tag)}"` : ""}>${c.n}${mk}</div>`;
        })
        .join("");

      const meta = [data.month_rest ? `本月休 ${data.month_rest} 天` : "本月无假期"];
      if (data.month_work) meta.push(`补班 ${data.month_work} 天`);

      const lines = [];
      const h = data.holiday;
      if (h) {
        const when = h.running
          ? `今天在假里 · 到 ${h.until}`
          : `${h.date} 起 ${h.len} 天 · ${h.days} 天后`;
        lines.push(`<div class="cal-line"><b>${I.esc(h.name)}</b><span>${I.esc(when)}</span></div>`);
      }
      const w = data.next_work;
      if (w) {
        const when = w.days === 0 ? "就是今天" : `${w.date} ${w.weekday} · ${w.days} 天后`;
        lines.push(`<div class="cal-line work"><b>补班</b><span>${I.esc(when)}</span></div>`);
      }

      const off = Number(data.offset) || 0;
      const now = new Date();
      return `
        <div class="cal-head">
          <div class="cal-head-l">
            <div class="cal-title">${data.year} 年 ${data.month} 月</div>
            <div class="cal-sub">今天 ${now.getMonth() + 1} 月 ${now.getDate()} 日 周${I.esc(data.weekday_text)}${
        off !== 0 ? ` · 查看 ${off > 0 ? "+" : ""}${off} 月` : ""
      } · ${I.esc(meta.join(" · "))}</div>
          </div>
          <div class="cal-nav">
            <button class="cal-arrow" data-cal-shift="-1" title="上个月">‹</button>
            <button class="cal-today" data-cal-reset title="回到本月">今天</button>
            <button class="cal-arrow" data-cal-shift="1" title="下个月">›</button>
          </div>
        </div>
        <div class="cal-grid">
          ${WD.map((day, i) => `<div class="cal-wd${i >= 5 ? " we" : ""}">${day}</div>`).join("")}
          ${cellsHtml}
        </div>
        ${lines.length ? `<div class="cal-foot">${lines.join("")}</div>` : ""}`;
    },

    footer: (data) => I.esc(data.note || ""),

    /** 长条上的时间：每分钟变一次（走 tickBar，不重画整条） */
    barItem: () => `<span class="clock">${I.pad(new Date().getHours())}:${I.pad(new Date().getMinutes())}</span>`,

    tickBar: (el, now) => {
      const n = el.querySelector(".clock");
      if (n) n.textContent = `${I.pad(now.getHours())}:${I.pad(now.getMinutes())}`;
    },
  });
})(window.Atoll);