/* 额度（模块 id: quota）
 *
 * 电池是模块自己的形状（§9.3），但不许变形：永远是 26×13 的横向电池，
 * 只让里面的填充宽度和颜色变。颜色阈值在这里统一算，后端只给 pct；
 * 阈值和后端 quota.rs 保持一致：≤25% 黄，≤10% 红（level=off 的条目不计入长条）。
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
    icon: I.icons.battery,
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
        <div class="row">
          <span class="name">${I.esc(r.name)}</span>
          <span class="bat ${lvl}"><i style="width:${pct}%"></i></span>
          <span class="pct ${lvl}">${pct}%</span>
          <span class="st">${I.esc(r.note)}</span>
        </div>`;
        })
        .join("");
      return rows;
    },

    footer: (data) =>
      `电量跟着额度变：≤${WARN_PCT}% 变黄、≤${BAD_PCT}% 变红并呼吸` +
      (data.source ? ` · ${I.esc(data.source)}` : ""),

    /** 长条上只放一个钱包图标：取最紧的那一档，坏消息才值得占位置
     *（面板里仍然是电池——电池是额度页自己的形状，钱包只是长条上的入口；
     * level=off 的已过期/停用条目不算「最紧」，否则钱包会永远报警） */
    barItem: ({ data }) => {
      const rows = ((data && data.rows) || []).filter((r) => r.level !== "off");
      if (!rows.length) {
        return `<span title="额度">${I.badge("quota", I.icons.wallet, "")}</span>`;
      }
      const worst = rows.reduce((a, r) => Math.min(a, Math.max(0, Math.min(100, Number(r.pct) || 0))), 100);
      const lvl = worst <= BAD_PCT ? "bad" : worst <= WARN_PCT ? "warn" : "";
      const label = `额度最低 ${worst}%`;
      return `<span title="${I.esc(label)}">${I.badge("quota", I.icons.wallet, lvl)}</span>`;
    },
  });
})(window.Atoll);