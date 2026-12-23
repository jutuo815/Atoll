/* 额度（模块 id: quota · v3 只显示在岛 Agent + 统一四维模型：额度窗口 / 积分余额 / 词元细分 / 元数据）
 *
 * 数据契约见 quota/mod.rs：
 *   rows[]: 统一四维卡片（windows / groups / credits / tokens / sub_balances / plan / source / freshness）
 *   unmetered[]: 不计额的在岛 Agent 名单（收进底部单行）
 *   summary: { active_count, today_tokens, today_cost_usd }
 */
(function (I) {
  const WARN_PCT = 25;
  const BAD_PCT = 10;
  const expanded = new Set();

  function levelOf(pct, given) {
    if (given === "warn" || given === "bad") return given;
    if (pct <= BAD_PCT) return "bad";
    if (pct <= WARN_PCT) return "warn";
    return "";
  }

  function fmtTokens(n) {
    n = Number(n) || 0;
    if (n >= 100_000_000) return (n / 100_000_000).toFixed(1) + "亿";
    if (n >= 10_000_000) return Math.round(n / 10_000) + "万";
    if (n >= 10_000) return (n / 10_000).toFixed(1) + "万";
    return String(Math.round(n));
  }

  function fmtMoney(v, unit) {
    const n = Number(v) || 0;
    if (unit === "USD") return "$" + n.toFixed(2);
    if (unit === "CNY") return "¥" + n.toFixed(2);
    return Number.isInteger(n) ? String(n) : n.toFixed(1);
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

  function creditSummaryText(c) {
    if (!c) return "";
    const u = c.unit || "";
    const suffix = u === "USD" || u === "CNY" ? "" : u ? " " + u : "";
    const parts = [];
    if (c.limit != null && c.remaining != null) {
      parts.push(`${c.label || "积分"} 剩 ${fmtMoney(c.remaining, u)} / ${fmtMoney(c.limit, u)}${suffix}`);
    } else if (c.remaining != null) {
      parts.push(`${c.label || "积分"} 剩 ${fmtMoney(c.remaining, u)}${suffix}`);
    } else if (c.used > 0) {
      parts.push(`${c.label || "已用"} ${fmtMoney(c.used, u)}${suffix}`);
    }
    if (c.bonus_total != null && c.bonus_total > 0) {
      const bRem = Math.max(0, c.bonus_total - (c.bonus_used || 0));
      parts.push(`赠送剩 ${fmtMoney(bRem, u)}${suffix}`);
    }
    if (c.overage_cost != null && c.overage_cost > 0) {
      parts.push(`超额 $${Number(c.overage_cost).toFixed(2)}`);
    } else if (c.overage_used != null && c.overage_used > 0) {
      parts.push(`超额 ${fmtMoney(c.overage_used, u)}${suffix}`);
    }
    return parts.join(" · ");
  }

  function hasDetailDrawer(r) {
    const tk = r.tokens;
    const hasTok = tk && (tk.today_total > 0 || tk.week_total > 0 || tk.month_total > 0 || tk.block_tokens > 0);
    const hasCred = !!r.credits;
    const hasSub = Array.isArray(r.sub_balances) && r.sub_balances.length > 0;
    return !!(hasTok || hasCred || hasSub);
  }

  function renderDetailDrawer(r) {
    const blocks = [];
    const tk = r.tokens;
    if (tk && (tk.today_total > 0 || tk.week_total > 0 || tk.month_total > 0)) {
      const inp = Number(tk.today_input) || 0;
      const out = Number(tk.today_output) || 0;
      const reas = Number(tk.today_reasoning) || 0;
      const cr = Number(tk.today_cache_read) || 0;
      const cw = Number(tk.today_cache_write) || 0;
      const sum = inp + out + reas + cr + cw;

      if (sum > 0) {
        const pIn = ((inp / sum) * 100).toFixed(1);
        const pOut = (((out + reas) / sum) * 100).toFixed(1);
        const pCr = (((cr + cw) / sum) * 100).toFixed(1);
        blocks.push(`<div class="q-det-sec">
          <div class="q-det-title">今日词元构成（${fmtTokens(sum)}）</div>
          <div class="q-tok-bar" title="输入 / 输出 / 缓存">
            <i class="tk-in" style="width:${pIn}%"></i>
            <i class="tk-out" style="width:${pOut}%"></i>
            <i class="tk-cache" style="width:${pCr}%"></i>
          </div>
          <div class="q-det-grid">
            <span>输入 <b>${fmtTokens(inp)}</b></span>
            <span>输出 <b>${fmtTokens(out + reas)}</b></span>
            <span>缓存读 <b>${fmtTokens(cr)}</b></span>
            ${tk.cache_hit_pct != null ? `<span>命中率 <b>${tk.cache_hit_pct}%</b></span>` : ""}
            ${tk.burn_rate_tpm > 0 ? `<span>燃尽 <b>${fmtTokens(tk.burn_rate_tpm)}/分</b></span>` : ""}
            ${tk.block_tokens > 0 ? `<span>5h块 <b>${fmtTokens(tk.block_tokens)}</b></span>` : ""}
          </div>
        </div>`);
      }
    }

    if (r.credits) {
      const c = r.credits;
      const u = c.unit || "";
      const suf = u === "USD" || u === "CNY" ? "" : u ? " " + u : "";
      const rows = [];
      if (c.limit != null) {
        rows.push(`<span>已用 <b>${fmtMoney(c.used, u)}${suf}</b></span>`);
        rows.push(`<span>上限 <b>${fmtMoney(c.limit, u)}${suf}</b></span>`);
      } else if (c.remaining != null) {
        rows.push(`<span>剩余 <b>${fmtMoney(c.remaining, u)}${suf}</b></span>`);
      }
      if (c.bonus_total != null && c.bonus_total > 0) {
        rows.push(`<span>赠送 <b>${fmtMoney(c.bonus_total - (c.bonus_used || 0), u)}/${fmtMoney(c.bonus_total, u)}${suf}</b></span>`);
      }
      if (c.overage_used != null && c.overage_used > 0) {
        rows.push(`<span>超额 <b>${fmtMoney(c.overage_used, u)}${c.overage_limit ? "/" + fmtMoney(c.overage_limit, u) : ""}${suf}</b></span>`);
      }
      if (c.overage_cost != null && c.overage_cost > 0) {
        rows.push(`<span>超额费 <b>$${Number(c.overage_cost).toFixed(2)}</b></span>`);
      }
      if (rows.length) {
        blocks.push(`<div class="q-det-sec">
          <div class="q-det-title">${I.esc(c.label || "积分与额度明细")}</div>
          <div class="q-det-grid">${rows.join("")}</div>
        </div>`);
      }
    }

    if (Array.isArray(r.sub_balances) && r.sub_balances.length) {
      const subs = r.sub_balances
        .map(
          (s) => `<div class="q-sub-bal">
            <span class="q-sub-k">${I.esc(s.label || s.provider || "")}</span>
            <span class="q-sub-v">${I.esc(s.value || "")}</span>
          </div>`
        )
        .join("");
      blocks.push(`<div class="q-det-sec">
        <div class="q-det-title">已接 API 余额</div>
        <div class="q-sub-list">${subs}</div>
      </div>`);
    }

    if (!blocks.length) return "";
    return `<div class="q-drawer">${blocks.join("")}</div>`;
  }

  function cardHead(r, paceTag, expandable, isOpen) {
    const plan = r.plan ? `<span class="q-plan">${I.esc(r.plan)}</span>` : "";
    const run = r.running ? `<span class="q-run" title="正在运行">运行中</span>` : "";
    const staleTitle = r.error_hint ? `接口失败，显示缓存快照：${r.error_hint}` : "接口限流或离线，显示缓存快照";
    const stale = r.freshness === "stale" ? `<span class="q-stale" title="${I.esc(staleTitle)}">缓存</span>` : "";
    const errBadge = r.error_kind && r.freshness !== "stale"
      ? `<span class="q-err" title="${I.esc(r.error || "")}">取数失败</span>`
      : "";
    const src = r.source ? `<span class="q-src">${I.esc(r.source)}</span>` : "";
    const conn = r.can_connect
      ? `<button class="q-conn-btn" data-open-quota-prefs="1" title="在设置中连接官方账号或 API Key">连官方</button>`
      : "";
    const chev = expandable
      ? `<button class="q-chev-btn" data-q-toggle="${I.esc(r.app || r.name || "")}" title="${isOpen ? "收起明细" : "展开词元与积分明细"}">${isOpen ? "▴" : "▾"}</button>`
      : "";
    return `<div class="q-stats-head">
      <span class="q-name">${I.esc(r.name || "")}</span>
      ${plan}${run}${paceTag || ""}${stale}${errBadge}${conn}${src}${chev}
    </div>`;
  }

  function errorLine(r) {
    if (!r || !r.error_hint) return "";
    const raw = r.error ? ` · ${r.error}` : "";
    return `<div class="q-err-line" title="${I.esc((r.error || "") + raw)}">⚠ ${I.esc(r.error_hint)}</div>`;
  }

  function percentRow(r) {
    const key = r.app || r.name || "";
    const expandable = hasDetailDrawer(r);
    const isOpen = expandable && expanded.has(key);
    const groups = Array.isArray(r.groups) && r.groups.length ? r.groups : null;
    const wins = Array.isArray(r.windows) && r.windows.length ? r.windows : null;
    const credText = creditSummaryText(r.credits);
    const briefParts = [];
    if (credText) briefParts.push(credText);
    if (r.local_summary) briefParts.push(r.local_summary);
    const subLine = briefParts.length
      ? `<div class="q-local-line" title="${I.esc(briefParts.join(" · "))}">${I.esc(briefParts.join(" · "))}</div>`
      : "";
    const drawer = isOpen ? renderDetailDrawer(r) : "";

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
      return `<div class="q-row q-dual${isOpen ? " is-open" : ""}">
        ${cardHead(r, "", expandable, isOpen)}
        <div class="q-grp-list">${blocks}</div>
        ${subLine}${errorLine(r)}${drawer}
      </div>`;
    }

    if (wins) {
      const fastWin = wins.find((w) => w.pace === "fast");
      const paceTag = fastWin
        ? `<span class="q-pace-tag" title="当前消耗快于时间进度">${I.esc(fastWin.eta || "消耗偏快")}</span>`
        : "";
      const bars = wins.map(renderWinBar).join("");
      return `<div class="q-row q-dual${isOpen ? " is-open" : ""}">
        ${cardHead(r, paceTag, expandable, isOpen)}
        <div class="q-win-list">${bars}</div>
        ${subLine}${errorLine(r)}${drawer}
      </div>`;
    }

    const pct = Math.max(0, Math.min(100, Number(r.pct) || 0));
    const lvl = levelOf(pct, r.level);
    const reset = r.reset ? `<span class="q-reset" title="${I.esc(r.reset)}">${I.esc(r.reset)}</span>` : "";
    const noteLine =
      r.note || briefParts.length
        ? `<div class="q-local-line">${I.esc([r.note, ...briefParts].filter(Boolean).join(" · "))}</div>`
        : "";
    return `<div class="q-row q-dual${isOpen ? " is-open" : ""}">
      ${cardHead(r, "", expandable, isOpen)}
      <div class="q-win-row">
        <span class="q-win-lbl">余</span>
        <span class="qbar ${lvl}"><i style="width:${pct}%"></i></span>
        <span class="pct ${lvl}">${pct}%</span>
        ${reset}
      </div>
      ${noteLine}${errorLine(r)}${drawer}
    </div>`;
  }

  function statsRow(r) {
    const key = r.app || r.name || "";
    const expandable = hasDetailDrawer(r);
    const isOpen = expandable && expanded.has(key);
    const items = Array.isArray(r.items) ? r.items : [];
    const cards = items
      .map(
        (it) => `<div class="q-stat">
      <span class="q-stat-k">${I.esc(it.label || "")}</span>
      <span class="q-stat-v">${I.esc(it.value || "")}</span>
    </div>`
      )
      .join("");
    const drawer = isOpen ? renderDetailDrawer(r) : "";
    return `<div class="q-row q-stats${isOpen ? " is-open" : ""}">
      ${cardHead(r, "", expandable, isOpen)}
      ${cards ? `<div class="q-stats-grid">${cards}</div>` : ""}
      ${errorLine(r)}${drawer}
    </div>`;
  }

  function noneRow(r) {
    return `<div class="q-row q-none">
      <span class="q-name">${I.esc(r.name || "")}</span>
      <span class="q-note" title="${I.esc(r.note || "")}">${I.esc(r.note || "")}</span>
      ${r.error_hint ? `<span class="q-err" title="${I.esc(r.error || "")}">取数失败</span>` : ""}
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
      const sum = (data && data.summary) || {};

      if (!rows.length && !unmetered.length) {
        const empty = (data && data.note) || "暂无在岛 Agent · 启动后自动显示其额度、积分与词元";
        return `<div class="state"><div class="state-txt">
          <b>${I.esc(empty)}</b>
        </div></div>`;
      }

      const headParts = [`在岛 ${active.length} 个`];
      const runningCount = Number(sum.running_count);
      if (runningCount > 0 && runningCount < active.length) {
        headParts.push(`运行中 ${runningCount}`);
      }
      if (sum.today_tokens > 0) {
        headParts.push(`今日 ${fmtTokens(sum.today_tokens)} 词元`);
      }
      if (sum.today_cost_usd >= 0.01) {
        headParts.push(`约 $${Number(sum.today_cost_usd).toFixed(2)}`);
      }
      const head = `<div class="q-top-bar">
        <span class="q-top-cnt">${I.esc(headParts.join(" · "))}</span>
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

    onMount: (root) => {
      if (!root || root.dataset.qBound) return;
      root.dataset.qBound = "1";
      root.addEventListener("click", (e) => {
        const btn = e.target.closest("[data-q-toggle]");
        if (!btn) return;
        e.stopPropagation();
        const k = btn.getAttribute("data-q-toggle");
        if (!k) return;
        if (expanded.has(k)) expanded.delete(k);
        else expanded.add(k);
        // 触发当前面板重绘与高度复测
        if (I.store && typeof I.store.poke === "function") {
          I.store.poke("quota");
        }
      });
    },

    /** 长条钱包：只统计在岛 percent 行的最紧窗口，悬停汇总全部在岛 Agent */
    barItem: ({ data }) => {
      const rows = (data && data.rows) || [];
      const percentRows = rows.filter((r) => r.kind === "percent");
      const tipParts = rows.slice(0, 5).map((r) => {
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
