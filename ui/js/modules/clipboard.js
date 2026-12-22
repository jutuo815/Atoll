/* 剪贴板中转站（模块 id: tray）—— 数据来自后端 clipboard.rs
 *
 * 后端只读监听系统剪贴板（2s 看一次序号），内存里留最近 8 条，不落盘；
 * 带「别记我」标记的复制（密码管理器）根本不进这条链。
 * 点一条 = 把它的文本放回剪贴板，壳里接（[data-clip]）。
 */
(function (I) {
  const KIND = { text: "文本", files: "文件", image: "图片" };

  function ago(ms) {
    if (!ms) return "";
    const d = Date.now() - ms;
    if (d < 60_000) return "刚刚";
    if (d < 3_600_000) return `${Math.floor(d / 60_000)} 分钟前`;
    if (d < 86_400_000) return `${Math.floor(d / 3_600_000)} 小时前`;
    return `${Math.floor(d / 86_400_000)} 天前`;
  }

  I.registry.defineModule({
    id: "tray",
    title: "剪贴板中转站",
    icon: I.icons.tray,
    tint: "tray",
    order: 70,

    render: ({ data }) => {
      const items = (data && data.items) || [];
      if (!items.length) {
        return `<div class="state"><div class="state-txt">
          <b>还没抓到内容</b>
          <span class="dim">复制点文字、或者在外面 Ctrl+C 一个文件，这里就会出现最近 8 条</span>
        </div></div>`;
      }
      const rows = items
        .map((it, i) => {
          const kind = KIND[it.kind] || "内容";
          const meta =
            it.kind === "text" ? `${it.chars} 字 · ${ago(it.at)}` : `${kind} · ${ago(it.at)}`;
          const tag = it.copyable ? `<i class="cp">复制</i>` : `<i class="cp off">不可复制</i>`;
          // 不可复制项（文件/图片）不挂 data-clip：挂了点击会调 clip_copy(0) 报错
          return `<div class="clip-row${i === 0 ? " fresh" : ""}${it.copyable ? "" : " nocopy"}"${
            it.copyable ? ` data-clip="${it.seq}" data-tip="点一下复制回剪贴板"` : ""
          }>
            <span class="clip-kind k-${I.esc(it.kind)}">${I.esc(kind)}</span>
            <span class="clip-txt">${I.esc(it.preview || "(空)")}</span>
            <span class="clip-meta">${I.esc(meta)}</span>
            ${tag}
          </div>`;
        })
        .join("");
      return `<div class="clip-list">${rows}</div>`;
    },

    footer: (data) => I.esc((data && data.note) || ""),

    barItem: () => I.badge("tray", I.icons.tray),
  });
})(window.Atoll);
