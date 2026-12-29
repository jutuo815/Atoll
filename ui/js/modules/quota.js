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

  /* 额度显示配置（读最新 cfg；字段缺失安全跳过） */
  const qcfg = () => ((I.cfg && I.cfg.get && I.cfg.get().quota) || {});
  const usedMode = () => qcfg().display_mode === "used";
  const alertOn = () => qcfg().alert_enabled !== false;
  const alertPct = () => {
    const n = Number(qcfg().alert_percent);
    return Number.isFinite(n) ? n : 20;
  };
  const forecastOn = () => qcfg().forecast_warn === true;

  /** 低额度：配置开启后，行带 low:true 或剩余百分比 ≤ 阈值即警示（窗口同理） */
  function rowLow(r) {
    if (!alertOn() || !r) return false;
    if (r.low === true) return true;
    const pct = Number(r.pct);
    if (Number.isFinite(pct) && pct <= alertPct()) return true;
    const wins = Array.isArray(r.windows) ? r.windows : [];
    return wins.some(
      (w) => w.low === true || (Number.isFinite(Number(w.pct)) && Number(w.pct) <= alertPct())
    );
  }

  /** 预计重置前用完：行带 forecast_hit:true，或剩余占比已落后于时间进度（线性外推） */
  function forecastHit(r) {
    if (!forecastOn() || !r) return false;
    if (r.forecast_hit === true) return true;
    const wins = Array.isArray(r.windows) ? r.windows : [];
    return wins.some(
      (w) =>
        w.forecast_hit === true ||
        (Number.isFinite(Number(w.pct)) &&
          Number(w.time_pct) != null &&
          100 - Number(w.pct) >= Number(w.time_pct))
    );
  }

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

  /* 时间戳兜底：仅保留有限正数；0 / 非法 / 未来值返回 null，避免出现 NaN */
  function validMs(ms) {
    const n = Number(ms);
    if (!Number.isFinite(n) || n <= 0) return null;
    return n;
  }

  /* 相对时间：返回 { minutes, label }；无法解析（非法 / 0 / 未来）返回 null */
  function timeAgo(ms) {
    const n = validMs(ms);
    if (n === null) return null;
    const d = Date.now() - n;
    if (!Number.isFinite(d) || d < 0) return null;
    if (d < 60_000) return { minutes: 0, label: "刚刚" };
    if (d < 3_600_000) return { minutes: Math.floor(d / 60_000), label: `${Math.floor(d / 60_000)} 分钟前` };
    if (d < 86_400_000) return { minutes: Math.floor(d / 3_600_000) * 60, label: `${Math.floor(d / 3_600_000)} 小时前` };
    return { minutes: Math.floor(d / 86_400_000) * 1440, label: `${Math.floor(d / 86_400_000)} 天前` };
  }

  function renderWinBar(w) {
    const pct = Math.max(0, Math.min(100, Number(w.pct) || 0));
    const lvl = levelOf(pct, w.level);
    const usedPct = 100 - pct;
    const shown = usedMode() ? usedPct : pct;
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
      <span class="pct ${lvl}">${shown}%</span>
      ${reset}
    </div>`;
  }

  function creditSummaryText(c) {
    if (!c) return "";
    const u = c.unit || "";
    const suffix = u === "USD" || u === "CNY" ? "" : u ? " " + u : "";
    const parts = [];
    if (usedMode()) {
      if (c.limit != null) {
        parts.push(`${c.label || "积分"} 已用 ${fmtMoney(c.used, u)} / ${fmtMoney(c.limit, u)}${suffix}`);
      } else if (c.used > 0) {
        parts.push(`${c.label || "已用"} ${fmtMoney(c.used, u)}${suffix}`);
      } else if (c.remaining != null) {
        parts.push(`${c.label || "积分"} 剩 ${fmtMoney(c.remaining, u)}${suffix}`);
      }
    } else if (c.limit != null && c.remaining != null) {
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
        rows.push(`<span>已用 <b>${fmtMoney(c.used, u)}${I.esc(suf)}</b></span>`);
        rows.push(`<span>上限 <b>${fmtMoney(c.limit, u)}${I.esc(suf)}</b></span>`);
      } else if (c.remaining != null) {
        rows.push(`<span>剩余 <b>${fmtMoney(c.remaining, u)}${I.esc(suf)}</b></span>`);
      }
      if (c.bonus_total != null && c.bonus_total > 0) {
        rows.push(`<span>赠送 <b>${fmtMoney(c.bonus_total - (c.bonus_used || 0), u)}/${fmtMoney(c.bonus_total, u)}${I.esc(suf)}</b></span>`);
      }
      if (c.overage_used != null && c.overage_used > 0) {
        rows.push(`<span>超额 <b>${fmtMoney(c.overage_used, u)}${c.overage_limit ? "/" + fmtMoney(c.overage_limit, u) : ""}${I.esc(suf)}</b></span>`);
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

  /* 阅读可信度徽标：exact 不标记；estimated/inferred/stale 灰徽并降级；reading 缺失走旧契约 */
  function readingMeta(r) {
    const reading = r && r.reading;
    const conf = reading && typeof reading.confidence === "string" ? reading.confidence : "";
    const at = validMs(reading && reading.fetched_at) || validMs(r.last_success_at);
    const ago = at ? timeAgo(at) : null;
    const sampleAt = ago ? ` · 采样于 ${ago.label}` : "";

    if (conf === "estimated") {
      return { badge: `<span class="q-conf" title="估算值${sampleAt}">估算</span>`, lowConf: true };
    }
    if (conf === "inferred") {
      return { badge: `<span class="q-conf" title="推断值${sampleAt}">推断</span>`, lowConf: true };
    }
    if (conf === "stale") {
      const agoText = ago && ago.minutes > 0 ? ` · ${ago.minutes} 分钟前` : "";
      return { badge: `<span class="q-stale" title="缓存快照${sampleAt}">缓存${agoText}</span>`, lowConf: true };
    }
    // 向后兼容：旧快照 / 旧后端无 reading，沿用原「缓存」徽标口径
    if (r && r.freshness === "stale") {
      const title = r.error_hint ? `接口失败，显示缓存快照：${r.error_hint}` : "接口限流或离线，显示缓存快照";
      return { badge: `<span class="q-stale" title="${I.esc(title)}">缓存</span>`, lowConf: false };
    }
    return { badge: "", lowConf: false };
  }

  /* 数值异常徽标：后端已保留上次可信值，卡片不隐藏，仅醒目标注 reasons */
  function sanityMeta(r) {
    const s = r && r.sanity;
    if (!s || s.ok !== false) return { badge: "", abnormal: false };
    const reasons = Array.isArray(s.reasons) ? s.reasons.filter(Boolean).map(String) : [];
    const title = reasons.length ? reasons.join("；") : "数值异常";
    return { badge: `<span class="q-abn" title="${I.esc(title)}">数值异常</span>`, abnormal: true };
  }

  /* 汇总单卡元信息：低置信 / 数值异常 class + 两类徽标，供三种卡片头复用 */
  function rowMeta(r) {
    const read = readingMeta(r);
    const sane = sanityMeta(r);
    const cls = [read.lowConf ? "is-lowconf" : "", sane.abnormal ? "is-abnormal" : ""]
      .filter(Boolean)
      .join(" ");
    return { cls, confBadge: read.badge, abnBadge: sane.badge };
  }

  function cardHead(r, paceTag, expandable, isOpen, meta) {
    const plan = r.plan ? `<span class="q-plan">${I.esc(r.plan)}</span>` : "";
    const run = r.running ? `<span class="q-run" title="正在运行">运行中</span>` : "";
    const errBadge = r.error_kind && r.freshness !== "stale"
      ? `<span class="q-err" title="${I.esc(r.error || "")}">取数失败</span>`
      : "";
    const src = r.source ? `<span class="q-src">${I.esc(r.source)}</span>` : "";
    const conn = r.can_connect
      ? `<button type="button" class="q-conn-btn" data-open-quota-prefs="1" title="在设置中连接官方账号或 API Key">连官方</button>`
      : "";
    const chev = expandable
      ? `<button type="button" class="q-chev-btn" data-q-toggle="${I.esc(r.app || r.name || "")}" aria-expanded="${isOpen ? "true" : "false"}" title="${isOpen ? "收起明细" : "展开词元与积分明细"}">${isOpen ? "▴" : "▾"}</button>`
      : "";
    return `<div class="q-stats-head">
      <span class="q-name">${I.esc(r.name || "")}</span>
      ${plan}${run}${paceTag || ""}${meta.confBadge}${errBadge}${meta.abnBadge}${conn}${src}${chev}
    </div>`;
  }

  function errorLine(r) {
    if (!r || !r.error_hint) return "";
    const raw = r.error ? ` · ${r.error}` : "";
    const ago = timeAgo(validMs(r.last_success_at));
    const lastOk = ago ? ` · 上次成功 ${ago.label}` : "";
    const titleText = (r.error || "") + raw + lastOk;
    return `<div class="q-err-line" title="${I.esc(titleText)}">${I.esc(r.error_hint)}${I.esc(lastOk)}</div>`;
  }

  function percentRow(r) {
    const key = r.app || r.name || "";
    const expandable = hasDetailDrawer(r);
    const isOpen = expandable && expanded.has(key);
    const meta = rowMeta(r);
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
    const low = rowLow(r);
    const fcst = forecastHit(r);
    const lowBadge = low ? `<span class="q-conf" title="剩余额度低于配置阈值">低额度</span>` : "";
    const fcstLine = fcst ? `<div class="q-fcst">预计重置前用完</div>` : "";
    const lowCls = low ? " is-low" : "";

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
      return `<div class="q-row q-dual ${meta.cls}${lowCls}${isOpen ? " is-open" : ""}">
        ${cardHead(r, "", expandable, isOpen, meta)}
        ${lowBadge}
        <div class="q-grp-list">${blocks}</div>
        ${fcstLine}
        ${subLine}${errorLine(r)}${drawer}
      </div>`;
    }

    if (wins) {
      const fastWin = wins.find((w) => w.pace === "fast");
      const paceTag = fastWin
        ? `<span class="q-pace-tag" title="当前消耗快于时间进度">${I.esc(fastWin.eta || "消耗偏快")}</span>`
        : "";
      const bars = wins.map(renderWinBar).join("");
      return `<div class="q-row q-dual ${meta.cls}${lowCls}${isOpen ? " is-open" : ""}">
        ${cardHead(r, paceTag, expandable, isOpen, meta)}
        ${lowBadge}
        <div class="q-win-list">${bars}</div>
        ${fcstLine}
        ${subLine}${errorLine(r)}${drawer}
      </div>`;
    }

    const pct = Math.max(0, Math.min(100, Number(r.pct) || 0));
    const lvl = levelOf(pct, r.level);
    const shown = usedMode() ? 100 - pct : pct;
    const reset = r.reset ? `<span class="q-reset" title="${I.esc(r.reset)}">${I.esc(r.reset)}</span>` : "";
    const noteLine =
      r.note || briefParts.length
        ? `<div class="q-local-line">${I.esc([r.note, ...briefParts].filter(Boolean).join(" · "))}</div>`
        : "";
    return `<div class="q-row q-dual ${meta.cls}${lowCls}${isOpen ? " is-open" : ""}">
      ${cardHead(r, "", expandable, isOpen, meta)}
      ${lowBadge}
      <div class="q-win-row">
        <span class="q-win-lbl">${usedMode() ? "用" : "余"}</span>
        <span class="qbar ${lvl}"><i style="width:${pct}%"></i></span>
        <span class="pct ${lvl}">${shown}%</span>
        ${reset}
      </div>
      ${fcstLine}
      ${noteLine}${errorLine(r)}${drawer}
    </div>`;
  }

  function statsRow(r) {
    const key = r.app || r.name || "";
    const expandable = hasDetailDrawer(r);
    const isOpen = expandable && expanded.has(key);
    const meta = rowMeta(r);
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
    return `<div class="q-row q-stats ${meta.cls}${isOpen ? " is-open" : ""}">
      ${cardHead(r, "", expandable, isOpen, meta)}
      ${cards ? `<div class="q-stats-grid">${cards}</div>` : ""}
      ${errorLine(r)}${drawer}
    </div>`;
  }

  function noneRow(r) {
    const meta = rowMeta(r);
    const errBadge = r.error_hint ? `<span class="q-err" title="${I.esc(r.error || "")}">取数失败</span>` : "";
    return `<div class="q-row q-none ${meta.cls}">
      <span class="q-name">${I.esc(r.name || "")}</span>
      <span class="q-note" title="${I.esc(r.note || "")}">${I.esc(r.note || "")}</span>
      ${meta.confBadge}${meta.abnBadge}${errBadge}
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
        <button type="button" class="q-top-btn" data-quota-export="1" title="导出脱敏诊断文件（仅本地保存）">导出诊断</button>
        <button type="button" class="q-top-btn" data-quota-refresh="1" title="清除缓存并立即刷新额度">刷新</button>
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

      // 凭据续期只读 / 停用提醒（写回保命降级后明确告知用户去原工具刷新）
      const rn = data && data.oauth_renewal && Array.isArray(data.oauth_renewal.reminders)
        ? data.oauth_renewal.reminders.filter(Boolean)
        : [];
      const remind = rn.length
        ? `<div class="q-oauth-warn" role="status">${rn.map((m) => `<div>${I.esc(m)}</div>`).join("")}</div>`
        : "";

      return `${head}${remind}${body}${foot}`;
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
      return `<span class="bi-ico ${lvl}" title="${I.esc(label)}">${
        I.icons.wallet
      }${lvl ? '<i class="bi-dot"></i>' : ""}</span>`;
    },
  });
})(window.Atoll);
