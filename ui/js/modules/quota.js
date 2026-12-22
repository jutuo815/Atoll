/* 额度（模块 id: quota）
 *
 * V2：面板去掉电池套娃框，改用 Linear 风格 6px 纤细圆角进度条；右侧对齐
 * tabular-nums 百分比与简洁配额说明。颜色阈值在这里统一算，后端只给 pct；
 * 阈值和后端 quota.rs 保持一致：≤25% 黄，≤10% 红（level=off 的条目不计入长条）。
 * 长条入口是 26×26 透明热区 + 15px 中性单色钱包线条图标，仅告警时染语义色。
 */
(function (I) {
  const WARN_PCT = 25;
  const BAD_PCT = 10;

  function level(pct, given) {
    if (given === "off" || given === "warn" || given === "bad") return given; // off / warn / bad 由数据源决定（比如"已过期"）
    if (pct <= BAD_PCT) return "bad";
    if (pct <= WARN_PCT) return "warn";
    return "";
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
      const rows = list
        .map((r) => {
          const pct = Math.max(0, Math.min(100, Number(r.pct) || 0));
          const lvl = level(pct, r.level);
          return `
        <div class="q-row">
          <span class="q-name">${I.esc(r.name)}</span>
          <span class="qbar ${lvl}"><i style="width:${pct}%"></i></span>
          <span class="pct ${lvl}">${pct}%</span>
          <span class="q-note" title="${I.esc(r.note || "")}">${I.esc(r.note || "")}</span>
        </div>`;
        })
        .join("");
      return rows;
    },

    footer: (data) =>
      `≤${WARN_PCT}% 转琥珀、≤${BAD_PCT}% 转朱红并呼吸` + (data.source ? ` · ${I.esc(data.source)}` : ""),

    /** 长条上只放一个中性钱包线条图标：取最紧的那一档，坏消息才染一点色
     *（level=off 的已过期/停用条目不算「最紧」，否则图标会永远报警） */
    barItem: ({ data }) => {
      const rows = ((data && data.rows) || []).filter((r) => r.level !== "off");
      if (!rows.length) {
        return `<span class="bi-ico" title="额度">${I.icons.wallet}</span>`;
      }
      const worst = rows.reduce((a, r) => Math.min(a, Math.max(0, Math.min(100, Number(r.pct) || 0))), 100);
      const lvl = worst <= BAD_PCT ? "bad" : worst <= WARN_PCT ? "warn" : "";
      const label = `额度最低 ${worst}%`;
      return `<span class="bi-ico ${lvl}" title="${I.esc(label)}">${I.icons.wallet}${
        lvl ? '<i class="bi-dot"></i>' : ""
      }</span>`;
    },
  });
})(window.Atoll);