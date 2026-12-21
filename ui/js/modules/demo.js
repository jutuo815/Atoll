/* 示例模块（模块 id: demo）—— 后端默认关闭，打开就能看到面板里多一页
 *
 * 这也是新增模块的模板：抄这个文件 + 抄 modules/demo.rs，
 * 把 id / title / 图标 / render 换掉，再在两边的注册处各加一行，就完事了。
 */
(function (I) {
  I.registry.defineModule({
    id: "demo",
    title: "示例模块",
    icon: I.icons.feed,
    tint: "feed",
    order: 90,

    render: ({ data, hhmm }) => `
      <div class="row">
        <span class="name">已刷新</span>
        <span class="st">${data.hits} 次</span>
        <span class="tm">${hhmm(data.at)}</span>
      </div>
      <div class="row muted">
        <span class="name" style="width:auto">${I.esc(data.note || "")}</span>
      </div>`,
  });
})(window.Atoll);
