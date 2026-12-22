/* 额度（模块 id: quota）
 *
 * V3：多账号折叠展开 + 消耗速率/剩余天数趋势 + 临近阈值钱包轻脉冲。
 * 阈值和后端 quota.rs 保持一致：≤25% 黄，≤10% 红（level=off 的条目不计入长条）。
 */
(function (I) {
  const WARN_PCT = 25;
  const BAD_PCT = 10;

  function level(pct, given) {
    if (given === "off" || given === "warn" || given === "bad") return given;
    if (pct <= BAD_PCT) return "bad";
    if (pct <= WARN_PCT) return "warn";
    return "";
  }

  function rowHtml(r, extraCls) {
    const pct = Math.max(0, Math.min(100, Number(r.pct) || 0));
    const lvl = level(pct, r.level);
    return `
        <div class="q-row ${extraCls || ""}">
          <span class="q-name">${I.esc(r.name || "")}</span>
          <span class="qbar ${lvl}"><i style="width:${pct}%"></i></span>
          <span class="pct ${lvl}">${pct}%</span>
          <span class="q-note" title="${I.esc(r.note || "")}">${I.esc(r.note || "")}</span>
        </div>`;
  }

  function trendHtml(r) {
    if (!r.trend) return "";
    return `<div class="q-trend${r.days_left != null && r.days_left <= 2 ? " urgent" : ""}">${I.esc(r.trend)}</div>`;
  }

  function accountRow(a) {
    const pct = Math.max(0, Math.min(100, Number(a.pct) || 0));
    const lvl = level(pct, a.level);
    return `<div class="q-acc">
      <span class="q-acc-id">${I.esc(a.account || "账号")}</span>
      <span class="qbar ${lvl}"><i style="width:${pct}%"></i></span>
      <span class="pct ${lvl}">${pct}%</span>
      <span class="q-note" title="${I.esc(a.note || "")}">${I.esc(a.note || "")}</span>
    </div>`;
  }

  I.registry.defineModule({
    id: "quota",
    title: "额度",
    icon: I.icons.wallet,
    tint: "quota",
    order: 30,

    render: ({ data }) => {
      const list = data.rows || [];
      if (!list.length) {
        return `<div class="state"><div class="state-txt">
          <b>还没有额度数据</b>
          <span class="dim">${I.esc(
            (data && data.note) || "在 quota.json 里按 name / pct / note 写几条，半分钟内就会出现"
          )}</span>
        </div></div>`;
      }
      return list
        .map((r) => {
          const accs = Array.isArray(r.accounts) ? r.accounts : [];
          if (accs.length > 1) {
            return `<details class="q-fold">
              <summary>${rowHtml(r, "q-main")}<span class="q-count">${accs.length} 账号</span></summary>
              ${trendHtml(r)}
              <div class="q-subs">${accs.map(accountRow).join("")}</div>
            </details>`;
          }
          return `<div class="q-one">${rowHtml(r)}${trendHtml(r)}</div>`;
        })
        .join("");
    },

    footer: (data) =>
      `≤${WARN_PCT}% 转琥珀、≤${BAD_PCT}% 转朱红并呼吸 · 趋势按本机 24h 采样估算` +
      (data.source ? ` · ${I.esc(data.source)}` : ""),

    /** 长条钱包：取最紧的那一档，坏消息才染一点色；临近阈值（≤30%）轻脉冲提醒 */
    barItem: ({ data }) => {
      const rows = ((data && data.rows) || []).filter((r) => r.level !== "off");
      if (!rows.length) {
        return `<span class="bi-ico" title="额度">${I.icons.wallet}</span>`;
      }
      const worst = rows.reduce(
        (a, r) => Math.min(a, Math.max(0, Math.min(100, Number(r.pct) || 0))),
        100
      );
      const lvl = worst <= BAD_PCT ? "bad" : worst <= WARN_PCT ? "warn" : "";
      const near = worst <= 30;
      const label = `额度最低 ${worst}%` + (near ? " · 接近阈值" : "");
      return `<span class="bi-ico ${lvl}${near ? " pulse" : ""}" title="${I.esc(label)}">${I.icons.wallet}${
        lvl ? '<i class="bi-dot"></i>' : ""
      }</span>`;
    },
  });
})(window.Atoll);