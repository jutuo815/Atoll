/* 万年历（模块 id: calendar）—— 数据来自后端 calendar.rs
 *
 * 网格只负责「这个月哪几天放假、哪天要补班」；下一个假期 / 下个补班的倒计时
 * 放在网格下面，用后端算好的 days，前端不自己算日期差（避免时区/闰年口径分裂）。
 * 农历与二十四节气由后端离线算法给出（零外部接口）。
 *
 * 附带倒计时 / 番茄钟：状态存 localStorage，收起态顶栏显示极简倒计时进度条。
 */
(function (I) {
  const WD = ["一", "二", "三", "四", "五", "六", "日"];
  const TKEY = "atoll.timer.v2";
  const POMO_WORK = 25 * 60;
  const POMO_BREAK = 5 * 60;

  const fresh = () => ({
    kind: "", // "" | countdown | pomodoro
    phase: "work",
    totalSec: 0,
    leftSec: 0,
    endAt: 0,
    running: false,
    cycles: 0,
    done: false,
  });
  let T = loadT();

  function loadT() {
    try {
      const raw = localStorage.getItem(TKEY);
      if (!raw) return fresh();
      const o = JSON.parse(raw);
      const t = Object.assign(fresh(), o || {});
      if (!Number.isFinite(t.totalSec)) t.totalSec = 0;
      if (!Number.isFinite(t.leftSec)) t.leftSec = 0;
      if (!Number.isFinite(t.endAt)) t.endAt = 0;
      return t;
    } catch (_) {
      return fresh();
    }
  }
  function saveT() {
    try {
      localStorage.setItem(TKEY, JSON.stringify(T));
    } catch (_) {}
  }
  function fmt(sec) {
    sec = Math.max(0, Math.ceil(sec));
    const h = Math.floor(sec / 3600);
    const m = Math.floor((sec % 3600) / 60);
    const s = sec % 60;
    const mm = I.pad ? I.pad(m) : String(m).padStart(2, "0");
    const ss = String(s).padStart(2, "0");
    return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
  }
  function beep() {
    try {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return;
      const ac = new AC();
      const o = ac.createOscillator();
      const g = ac.createGain();
      o.type = "sine";
      o.frequency.value = 880;
      g.gain.value = 0.08;
      o.connect(g);
      g.connect(ac.destination);
      o.start();
      o.stop(ac.currentTime + 0.25);
      setTimeout(() => ac.close && ac.close(), 600);
    } catch (_) {}
  }
  function remain(now) {
    if (!T.kind) return 0;
    if (T.running) return Math.max(0, (T.endAt - now) / 1000);
    return Math.max(0, T.leftSec);
  }
  /** 到点结算：countdown 停；番茄钟 专注→休息自动开始，休息→专注待开始 */
  function settle(now) {
    if (!T.kind || !T.running) return;
    if (T.endAt > now) return;
    const dt = now - T.endAt;
    if (T.kind === "countdown") {
      T.running = false;
      T.leftSec = 0;
      T.done = true;
      beep();
    } else if (T.phase === "work") {
      T.cycles = (T.cycles || 0) + 1;
      T.phase = "break";
      T.totalSec = POMO_BREAK;
      T.endAt = now + POMO_BREAK * 1000 - Math.min(dt, 1000);
      T.leftSec = POMO_BREAK;
      T.running = true;
      T.done = false;
      beep();
    } else {
      T.phase = "work";
      T.totalSec = POMO_WORK;
      T.leftSec = POMO_WORK;
      T.endAt = 0;
      T.running = false;
      beep();
    }
    saveT();
  }
  function label() {
    if (!T.kind) return "";
    if (T.kind === "countdown") return T.done ? "倒计时完成" : "倒计时";
    return T.phase === "break" ? "番茄 · 休息" : `番茄 · 专注${T.cycles ? ` ×${T.cycles}` : ""}`;
  }
  function paint(now) {
    settle(now);
    const on = !!T.kind;
    const rem = remain(now);
    const pct = on && T.totalSec > 0 ? Math.max(0, Math.min(100, (1 - rem / T.totalSec) * 100)) : 0;
    const txt = on ? fmt(rem) : "--:--";
    document.querySelectorAll(".tmr-big").forEach((el) => (el.textContent = txt));
    document.querySelectorAll(".tmr-lab").forEach((el) => (el.textContent = on ? label() : "未开始"));
    document.querySelectorAll(".tmr-prog > i").forEach((el) => (el.style.width = pct.toFixed(1) + "%"));
    document.querySelectorAll("[data-tmr-prog]").forEach((el) => (el.style.width = pct.toFixed(1) + "%"));
    document.querySelectorAll("[data-tmr-txt]").forEach((el) => (el.textContent = on ? txt : ""));
    document.querySelectorAll("[data-tmr-pill]").forEach((el) => (el.hidden = !on));
    document.querySelectorAll('[data-tmr="pause"]').forEach((b) => {
      b.textContent = T.running ? "暂停" : "继续";
      b.disabled = !on || T.done || rem <= 0;
    });
    document.querySelectorAll('[data-tmr="reset"]').forEach((b) => {
      b.disabled = !on;
    });
  }
  function act(name, kind) {
    const now = Date.now();
    settle(now);
    if (name === "start") {
      const input = document.querySelector(".tmr-in");
      const mins = Math.max(1, Math.min(180, Number(input && input.value) || 10));
      if (kind === "pomodoro") {
        T = Object.assign(fresh(), { kind: "pomodoro", phase: "work", totalSec: POMO_WORK, leftSec: POMO_WORK, running: true, endAt: now + POMO_WORK * 1000 });
      } else {
        T = Object.assign(fresh(), { kind: "countdown", totalSec: mins * 60, leftSec: mins * 60, running: true, endAt: now + mins * 60 * 1000 });
      }
    } else if (name === "pause") {
      if (!T.kind || T.done) return;
      if (T.running) {
        T.leftSec = Math.max(0, (T.endAt - now) / 1000);
        T.running = false;
        T.endAt = 0;
      } else if (T.leftSec > 0) {
        T.running = true;
        T.endAt = now + T.leftSec * 1000;
      }
    } else if (name === "reset") {
      T = fresh();
    } else if (name === "add") {
      const mins = Number(kind) || 5;
      if (T.kind === "countdown" && T.running) {
        T.endAt += mins * 60 * 1000;
        T.totalSec += mins * 60;
      }
    }
    saveT();
    paint(now);
  }

  I.timer = { act, paint, fmt };

  I.registry.defineModule({
    id: "calendar",
    title: "万年历",
    icon: I.icons.clock,
    tint: "clock",
    order: 10,

    render: ({ data }) => {
      const now = new Date();
      settle(now.getTime());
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
      // 农历 / 节气（后端离线算法）
      const lu = data.lunar || null;
      const st = data.solar_terms || null;
      let almanac = "";
      if (lu) {
        const termNow = st && st.today ? ` · 今日${I.esc(st.today)}` : "";
        const nextT = st && st.next ? ` · 距${I.esc(st.next)}${st.next_days === 0 ? "就是今天" : ` ${st.next_days} 天`}` : "";
        almanac = `<div class="cal-lunar"><b>${I.esc(lu.text || "")}</b><span>${I.esc(lu.zodiac || "")}年${termNow}${nextT}</span></div>`;
      }

      // 倒计时 / 番茄钟
      const on = !!T.kind;
      const rem = remain(now.getTime());
      const pct = on && T.totalSec > 0 ? Math.max(0, Math.min(100, (1 - rem / T.totalSec) * 100)) : 0;
      const timer = `
        <div class="cal-timer">
          <div class="tmr-row">
            <span class="tmr-big">${on ? fmt(rem) : "--:--"}</span>
            <span class="tmr-lab">${on ? I.esc(label()) : "未开始"}</span>
            <div class="tmr-prog"><i style="width:${pct.toFixed(1)}%"></i></div>
          </div>
          <div class="tmr-ctl">
            <input class="tmr-in" type="number" min="1" max="180" value="10" title="倒计时分钟数">
            <span class="tmr-u">分</span>
            <button class="tmr-btn" data-tmr="start" data-kind="countdown">倒计时</button>
            <button class="tmr-btn" data-tmr="start" data-kind="pomodoro">番茄 25</button>
            <span class="tmr-sp"></span>
            <button class="tmr-btn ghost" data-tmr="pause" ${!on || T.done ? "disabled" : ""}>${T.running ? "暂停" : "继续"}</button>
            <button class="tmr-btn ghost" data-tmr="reset" ${!on ? "disabled" : ""}>重置</button>
          </div>
        </div>`;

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
        ${almanac}
        <div class="cal-grid">
          ${WD.map((day, i) => `<div class="cal-wd${i >= 5 ? " we" : ""}">${day}</div>`).join("")}
          ${cellsHtml}
        </div>
        ${timer}
        ${lines.length ? `<div class="cal-foot">${lines.join("")}</div>` : ""}`;
    },

    /** 长条上的电子表时间（带秒数）+ 倒计时进度（走 tickBar 每秒刷新，不重画整条） */
    barItem: () => {
      const now = new Date();
      settle(now.getTime());
      const on = !!T.kind;
      const hm = `${I.pad(now.getHours())}:${I.pad(now.getMinutes())}`;
      const sec = `:${I.pad(now.getSeconds())}`;
      return `<span class="clock"><span class="clk-hm">${hm}</span><span class="clk-sec">${sec}</span></span>${
        on
          ? `<span class="tmr-pill" data-tmr-pill title="${I.esc(label())}"><span data-tmr-txt>${fmt(remain(now.getTime()))}</span><i class="tmr-mini"><b data-tmr-prog style="width:0%"></b></i></span>`
          : `<span class="tmr-pill" data-tmr-pill hidden><span data-tmr-txt></span><i class="tmr-mini"><b data-tmr-prog style="width:0%"></b></i></span>`
      }`;
    },

    tickBar: (el, now) => {
      settle(now.getTime());
      const hmEl = el.querySelector(".clock .clk-hm");
      const secEl = el.querySelector(".clock .clk-sec");
      const on = !!T.kind;
      if (hmEl) {
        const hm = `${I.pad(now.getHours())}:${I.pad(now.getMinutes())}`;
        if (hmEl.textContent !== hm) hmEl.textContent = hm;
      }
      if (secEl) {
        const sec = `:${I.pad(now.getSeconds())}`;
        if (secEl.textContent !== sec) secEl.textContent = sec;
      }
      const pill = el.querySelector("[data-tmr-pill]");
      if (pill) pill.hidden = !on;
      const txt = el.querySelector("[data-tmr-txt]");
      if (txt) txt.textContent = on ? fmt(remain(now.getTime())) : "";
      const fill = el.querySelector("[data-tmr-prog]");
      if (fill && on && T.totalSec > 0) {
        fill.style.width = (Math.max(0, Math.min(100, (1 - remain(now.getTime()) / T.totalSec) * 100))).toFixed(1) + "%";
      }
      // 面板若开着也一起刷新
      paint(now.getTime());
    },
  });
})(window.Atoll);