/* 额度（模块 id: quota · v2 只显示在岛 Agent + 双窗口 5h/7d + 消耗节奏标尺 + 本地估算融合）
 *
 * 数据契约见 quota/mod.rs：
 *   rows[]: percent（单/双窗口进度条 + pacing 标尺 + 可选 local_summary）| stats（本地用量 + 缓存命中）| none
 *   unmetered[]: 不计额的在岛 Agent 名单（收进底部一行，不占整行高度）
 */
(function (I) {
  const WARN_PCT = 25;
  const BAD_PCT = 10;

  function levelOf(pct, given) {
    if (given === "warn" || given === "bad") return given;
    if (pct <= BAD_PCT) return "bad";
    if (pct <= WARN_PCT) return "warn";
    return "";
  }

  function renderWinBar(w) {
    const pct = Math.max(0, Math.min(100, Number(w.pct) || 0));
    const lvl = levelOf(pct, w.level);
    const marker =
      typeof w.time_pct === "number" && w.time_pct > 2 && w.time_pct < 98
        ? `<em class="q-pace-mark" style="left:${Math.max(2, Math.min(98, 100 - w.time_pct))}%" title="时间基准线"></em>`
        : "";
    const reset = w.reset
      ? `<span class="q-reset" title="重置倒计时">${I.esc(w.reset)}</span>`
      : "";
    return `<div class="q-win-row">
      <span class="q-win-lbl">${I.esc(w.label || "")}</span>
      <span class="qbar ${lvl}"><i style="width:${pct}%"></i>${marker}</span>
      <span class="pct ${lvl}">${pct}%</span>
      ${reset}
    </div>`;
  }

  /** 分组双窗口（如 Antigravity 的 Gemini / Claude & GPT）、双窗口（5h + 7d）或单窗口 percent 卡片 */
  function percentRow(r) {
    const groups = Array.isArray(r.groups) && r.groups.length ? r.groups : null;
    const wins = Array.isArray(r.windows) && r.windows.length ? r.windows : null;
    const src = r.source ? `<span class="q-src">${I.esc(r.source)}</span>` : "";
    const localLine = r.local_summary
      ? `<div class="q-local-line">${I.esc(r.local_summary)}</div>`
      : "";

    if (groups) {
      const blocks = groups
        .map((g) => {
          const bars = (g.windows || []).map(renderWinBar).join("");
          return `<div class="q-grp">
            <div class="q-grp-name">${I.esc(g.name || "")}</div>
            <div class="q-win-list">${bars}</div>
          </div>`;
        })
        .join("");
      return `<div class="q-row q-dual">
        <div class="q-stats-head">
          <span class="q-name">${I.esc(r.name || "")}</span>
          ${src}
        </div>
        <div class="q-grp-list">${blocks}</div>
        ${localLine}
      </div>`;
    }

    if (wins) {
      const fastWin = wins.find((w) => w.pace === "fast");
      const paceTag = fastWin
        ? `<span class="q-pace-tag" title="当前消耗快于时间进度">${I.esc(
            fastWin.eta || "消耗偏快"
          )}</span>`
        : "";
      const bars = wins.map(renderWinBar).join("");

      return `<div class="q-row q-dual">
        <div class="q-stats-head">
          <span class="q-name">${I.esc(r.name || "")}</span>
          ${paceTag}
          ${src}
        </div>
        <div class="q-win-list">${bars}</div>
        ${localLine}
      </div>`;
    }

    const pct = Math.max(0, Math.min(100, Number(r.pct) || 0));
    const lvl = levelOf(pct, r.level);
    const reset = r.reset
      ? `<span class="q-reset" title="${I.esc(r.reset)}">${I.esc(r.reset)}</span>`
      : "";
    return `<div class="q-row q-dual">
      <div class="q-win-row">
        <span class="q-name">${I.esc(r.name || "")}</span>
        <span class="qbar ${lvl}"><i style="width:${pct}%"></i></span>
        <span class="pct ${lvl}">${pct}%</span>
        ${reset}
      </div>
      ${r.note ? `<div class="q-local-line">${I.esc(r.note)}${r.local_summary ? " · " + I.esc(r.local_summary) : ""}</div>` : localLine}
    </div>`;
  }

  /** stats：本地用量小卡 + 可选「连官方」快捷按钮 */
  function statsRow(r) {
    const items = Array.isArray(r.items) ? r.items : [];
    const cards = items
      .map(
        (it) => `<div class="q-stat">
      <span class="q-stat-k">${I.esc(it.label || "")}</span>
      <span class="q-stat-v">${I.esc(it.value || "")}</span>
    </div>`
      )
      .join("");
    const src = r.source ? `<span class="q-src">${I.esc(r.source)}</span>` : "";
    const conn = r.can_connect
      ? `<button class="q-conn-btn" data-open-quota-prefs="1" title="在设置中连接官方账号或 API Key">连官方</button>`
      : "";
    return `<div class="q-row q-stats">
      <div class="q-stats-head"><span class="q-name">${I.esc(r.name || "")}</span>${conn}${src}</div>
      ${cards ? `<div class="q-stats-grid">${cards}</div>` : ""}
    </div>`;
  }

  function noneRow(r) {
    return `<div class="q-row q-none">
      <span class="q-name">${I.esc(r.name || "")}</span>
      <span class="q-note" title="${I.esc(r.note || "")}">${I.esc(r.note || "")}</span>
    </div>`;
  }

  I.registry.defineModule({
    id: "quota",
    title: "额度",
    icon: I.icons.wallet,
    tint: "quota",
    order: 30,

    render: ({ data }) => {
      const rows = (data && data.rows) || [];
      const unmetered = (data && Array.isArray(data.unmetered) && data.unmetered) || [];
      const active = (data && Array.isArray(data.active) && data.active) || [];

      if (!rows.length && !unmetered.length) {
        const empty =
          (data && data.note) || "暂无在岛 Agent · 启动后自动显示其额度与用量";
        return `<div class="state"><div class="state-txt">
          <b>${I.esc(empty)}</b>
        </div></div>`;
      }

      const head = `<div class="q-top-bar">
        <span class="q-top-cnt">在岛 ${active.length} 个</span>
        <button class="q-top-btn" data-quota-refresh="1" title="清除缓存并立即刷新额度">刷新</button>
      </div>`;

      const body = rows
        .map((r) => {
          if (r.kind === "stats") return statsRow(r);
          if (r.kind === "none") return noneRow(r);
          return percentRow(r);
        })
        .join("");

      const foot = unmetered.length
        ? `<div class="q-unmetered">不计额：${I.esc(unmetered.join(" · "))}</div>`
        : "";

      return `${head}${body}${foot}`;
    },

    /** 长条钱包：只统计在岛 percent 行的最紧窗口，悬停汇总全部在岛 Agent */
    barItem: ({ data }) => {
      const rows = (data && data.rows) || [];
      const percentRows = rows.filter((r) => r.kind === "percent");
      const tipParts = rows.slice(0, 4).map((r) => {
        if (r.kind === "percent") {
          return `${r.name} ${r.pct}%${r.reset ? " (" + r.reset + ")" : ""}`;
        }
        const first = r.items && r.items[0];
        return first ? `${r.name} ${first.label} ${first.value}` : r.name;
      });
      if (!percentRows.length) {
        const title = tipParts.length ? tipParts.join(" · ") : "额度（仅显示在岛 Agent）";
        return `<span class="bi-ico" title="${I.esc(title)}">${I.icons.wallet}</span>`;
      }
      const worst = percentRows.reduce(
        (a, r) => Math.min(a, Math.max(0, Math.min(100, Number(r.pct) || 0))),
        100
      );
      const lvl = worst <= BAD_PCT ? "bad" : worst <= WARN_PCT ? "warn" : "";
      const near = worst <= 30;
      const label =
        (tipParts.length ? tipParts.join(" · ") : `额度最低 ${worst}%`) +
        (near ? " · 接近阈值" : "");
      return `<span class="bi-ico ${lvl}${near ? " pulse" : ""}" title="${I.esc(label)}">${
        I.icons.wallet
      }${lvl ? '<i class="bi-dot"></i>' : ""}</span>`;
    },
  });
})(window.Atoll);
