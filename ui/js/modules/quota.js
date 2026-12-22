/* 额度（模块 id: quota）
 *
 * V3.4：只展示本机上岛 Agent 的本地用量，彻底剥离 Magpie quotas.json 与多账号趋势。
 * 三档行类型（与后端 snapshot.data.rows[] 对齐）：
 *  - percent：剩余百分比进度条（≤25% warn 琥珀 / ≤10% bad 朱砂）+ 重置短文本
 *  - stats  ：本地用量统计项（今日 Token / 费用 / 轮次…），不画假进度条、不造假百分比
 *  - none   ：不计额 / 暂无本地数据，灰色弱化
 * 长条钱包只统计 percent 行的最低剩余百分比；没有 percent 行但有数据时显示普通钱包图标。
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

  /* percent：纤细圆角进度条 + 百分比 + 备注 + 重置时间 */
  function percentRow(r) {
    const pct = Math.max(0, Math.min(100, Number(r.pct) || 0));
    const lvl = levelOf(pct, r.level);
    const reset = r.reset
      ? `<span class="q-reset" title="${I.esc(r.reset)}">${I.esc(r.reset)}</span>`
      : "";
    return `<div class="q-row">
      <span class="q-name">${I.esc(r.name || "")}</span>
      <span class="qbar ${lvl}"><i style="width:${pct}%"></i></span>
      <span class="pct ${lvl}">${pct}%</span>
      <span class="q-note" title="${I.esc(r.note || "")}">${I.esc(r.note || "")}</span>
      ${reset}
    </div>`;
  }

  /* stats：本地用量小卡（label/value 对）+ 备注 + 可选来源标签 */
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
    const note = r.note
      ? `<div class="q-note" title="${I.esc(r.note || "")}">${I.esc(r.note)}</div>`
      : "";
    const src = r.source ? `<span class="q-src">${I.esc(r.source)}</span>` : "";
    return `<div class="q-row q-stats">
      <div class="q-stats-head"><span class="q-name">${I.esc(r.name || "")}</span>${src}</div>
      ${cards ? `<div class="q-stats-grid">${cards}</div>` : ""}
      ${note}
    </div>`;
  }

  /* none：不计额 / 暂无本地数据，灰色弱化，不占位过多 */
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
      if (!rows.length) {
        const empty = (data && data.note) || (I.t ? I.t("quota.empty") : "暂无数据");
        return `<div class="state"><div class="state-txt">
          <b>${I.esc(empty)}</b>
        </div></div>`;
      }
      return rows
        .map((r) => {
          if (r.kind === "stats") return statsRow(r);
          if (r.kind === "none") return noneRow(r);
          return percentRow(r);
        })
        .join("");
    },

    /** 长条钱包：只取 percent 行里最紧的一档；≤30% 轻脉冲提醒 */
    barItem: ({ data }) => {
      const percentRows = ((data && data.rows) || []).filter((r) => r.kind === "percent");
      if (!percentRows.length) {
        return `<span class="bi-ico" title="额度">${I.icons.wallet}</span>`;
      }
      const worst = percentRows.reduce(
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
