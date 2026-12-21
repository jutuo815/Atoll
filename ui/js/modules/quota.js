/* 额度（模块 id: quota）
 *
 * 电池是模块自己的形状（§9.3），但不许变形：永远是 26×13 的横向电池，
 * 只让里面的填充宽度和颜色变。颜色阈值在这里统一算，后端只给 pct。
 */
(function (I) {
  function level(pct, given) {
    if (given) return given; // off / warn / bad 由数据源决定（比如"已过期"）
    if (pct <= 10) return "bad";
    if (pct <= 20) return "warn";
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
          return `
        <div class="row">
          <span class="name">${I.esc(r.name)}</span>
          <span class="bat ${level(pct, r.level)}"><i style="width:${pct}%"></i></span>
          <span class="pct ${level(pct, r.level)}">${pct}%</span>
          <span class="st">${I.esc(r.note)}</span>
        </div>`;
        })
        .join("");
      return rows;
    },

    footer: (data) =>
      `电量跟着额度变：≤20% 变黄、≤10% 变红并呼吸` +
      (data.source ? ` · ${I.esc(data.source)}` : ""),

    /** 长条上只放一个钱包图标：取最紧的那一档，坏消息才值得占位置
     *（面板里仍然是电池——电池是额度页自己的形状，钱包只是长条上的入口） */
    barItem: ({ data }) => {
      const rows = (data && data.rows) || [];
      const worst = rows.reduce((a, r) => Math.min(a, Number(r.pct) || 0), 100);
      const lvl = worst <= 10 ? "bad" : worst <= 20 ? "warn" : "";
      const label = rows.length ? `额度最低 ${worst}%` : "额度";
      return `<span title="${I.esc(label)}">${I.badge("quota", I.icons.wallet, lvl)}</span>`;
    },
  });
})(window.Atoll);
