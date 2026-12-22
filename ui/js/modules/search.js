/* 本地搜索（模块 id: search）—— 数据来自后端 search.rs
 *
 * 这一页干两件事：
 *   1. 报索引状态（建到哪了、每盘多少、最近改了什么）；
 *   2. 入口：叫出**可激活的搜索小窗**（Alt+S）——岛本体 NOACTIVATE 收不到键盘，
 *      真正能打字的那一页是 ui/search.html，这里只负责开它 / 把剪贴板喂给它。
 */
(function (I) {
  function size(n) {
    if (n >= 1_000_000) return `${(n / 10_000).toFixed(0)} 万`;
    if (n >= 10_000) return `${(n / 1000).toFixed(1)}k`;
    return String(n);
  }

  function ago(ms) {
    if (!ms) return "";
    if (ms < 60_000) return "刚刚";
    if (ms < 3_600_000) return `${Math.floor(ms / 60_000)} 分钟前`;
    if (ms < 86_400_000) return `${Math.floor(ms / 3_600_000)} 小时前`;
    return `${Math.floor(ms / 86_400_000)} 天前`;
  }

  I.registry.defineModule({
    id: "search",
    title: "本地搜索",
    icon: I.icons.search,
    tint: "search",
    order: 50,

    render: ({ data }) => {
      const d = data || {};
      const drives = d.drives || [];
      const recent = d.recent || [];

      const head = d.building
        ? `<div class="sch-run"><i></i><b>正在建索引</b><span>${I.esc(size(d.total || 0))} 个文件 · ${d.dirs || 0} 个目录 · 队列剩 ${d.queued || 0}</span></div>`
        : `<div class="sch-run done"><i></i><b>索引已建好</b><span>${I.esc(size(d.total || 0))} 个文件 · 用时 ${d.took || 0} 秒</span></div>`;

      const rows = drives
        .map(
          (x) => `<div class="sch-drive"><span class="sch-d">${I.esc(x.drive)}</span>
            <span class="sch-n">${I.esc(size(x.files || 0))} 个文件</span>
            <span class="sch-mb">索引 ${x.mb || 0} MB</span></div>`
        )
        .join("");

      const recentRows = recent
        .map(
          (r) => `<div class="sch-file" title="${I.esc((r.dir || "") + "\\" + (r.name || ""))}">
            <span class="sch-fn">${I.esc(r.name || "")}</span>
            <span class="sch-fd">${I.esc(r.dir || "")}</span>
            <span class="sch-fa">${I.esc(ago(r.ago))}</span>
          </div>`
        )
        .join("");

      return `<div class="sch-acts">
          <button class="chip on" data-open-search>开搜索窗 <b>Alt+S</b></button>
          <button class="chip" data-search-clip title="把剪贴板里的文字填进搜索窗">搜剪贴板</button>
          <span class="dim">只在名称里找，不读文件内容</span>
        </div>
        ${head}
        <div class="sch-drives">${rows}</div>
        ${recentRows ? `<div class="sch-h">最近改动</div><div class="sch-files">${recentRows}</div>` : ""}
        ${d.building ? `<div class="sch-cur">正在扫：${I.esc(d.current || "…")}</div>` : ""}`;
    },

    footer: (data) => {
      if (!data) return "";
      const skip = (data.skip_list || []).join(" / ");
      return I.esc(`${data.note || ""}${skip ? `｜跳过：${skip}` : ""}`);
    },

    barItem: () => `<span class="bi-ico">${I.icons.search}</span>`,
  });
})(window.Atoll);
