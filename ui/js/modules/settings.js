/* 设置（模块 id: prefs）——「左右显示什么」在这里配
 *
 * 它是个普通模块：数据来自 prefs.rs（就是那份 config.json），
 * 点按钮 → I.cfg.save() → 刷新 prefs → 长条按新配置重排。
 * 面板结构不用为它特判，加它没动框架一行。
 */
(function (I) {
  /** 能放上长条的条目：模块自报 barItem 的都能放；agents 固定最左不参与配置 */
  function items() {
    return I.registry.list().filter((s) => s.barItem && s.id !== "agents");
  }

  function chip(id, on, set) {
    const spec = I.registry.get(id);
    return `<button class="chip${on ? " on" : ""}" data-set="${set}" data-id="${id}">
      ${I.badge(spec ? spec.tint : "", spec ? spec.icon : I.icons.dot)}<span>${I.esc(
      spec ? spec.title : id
    )}</span></button>`;
  }

  /** 天气地点候选。
   *
   * 为什么是「点选」而不是输入框：岛的窗口是 WS_EX_NOACTIVATE，永远不是前台窗口，
   * 点进输入框也收不到键盘（键盘事件全给前台那个程序）。真要打字得另开一个可激活的
   * 小窗，那是另一件事；先用固定候选把「能改」这条路走通，精确坐标仍可改 config.json。
   */
  const PLACES = [
    ["塔城", 46.75, 82.98],
    ["乌鲁木齐", 43.83, 87.62],
    ["北京", 39.9, 116.41],
    ["上海", 31.23, 121.47],
    ["广州", 23.13, 113.26],
    ["成都", 30.57, 104.07],
    ["杭州", 30.27, 120.16],
    ["深圳", 22.54, 114.06],
  ];

  I.registry.defineModule({
    id: "prefs",
    title: "设置",
    icon: I.icons.gear,
    tint: "",
    order: 90,
    noMeasure: true, // 设置页比别的页长，自己在面板里滚，不把面板一起顶高

    render: ({ data }) => {
      const bar = data.bar || { left: [], right: [] };
      const avail = items();
      const inLeft = (id) => (bar.left || []).includes(id);
      const inRight = (id) => (bar.right || []).includes(id);

      const theme = document.documentElement.dataset.theme;
      const themeChip = (val, label) =>
        `<button class="chip${theme === val ? " on" : ""}" data-set="theme" data-val="${val}">${label}</button>`;

      const leftChips =
        `<button class="chip lock" disabled>${I.badge("", I.icons.user)}<span>Agent 状态（固定）</span></button>` +
        avail.map((s) => chip(s.id, inLeft(s.id), "left")).join("");

      const rightChips = avail.map((s) => chip(s.id, inRight(s.id), "right")).join("");

      const wx = data.weather || {};
      const q = (I.store.get("quota") || {}).data || {};
      const placeChips = PLACES.map(([name, lat, lon]) => {
        const on = wx.place === name;
        return `<button class="chip${on ? " on" : ""}" data-set="place" data-place="${name}" data-lat="${lat}" data-lon="${lon}">${name}</button>`;
      }).join("");

      const mods = I.registry
        .list()
        .filter((s) => s.id !== "prefs")
        .map((s) => {
          const on = I.store.isEnabled(s.id);
          return `<button class="chip${on ? " on" : ""}" data-set="module" data-id="${s.id}">
            ${I.badge(s.tint, s.icon)}<span>${I.esc(s.title)}</span></button>`;
        })
        .join("");

      return `
        <div class="set-blk">
          <div class="set-h">主题</div>
          <div class="chips">${themeChip("ink", "耀黑")}${themeChip("porcelain", "瓷白")}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">长条左侧 <span class="dim">点一下加/去掉</span></div>
          <div class="chips">${leftChips}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">长条右侧</div>
          <div class="chips">${rightChips}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">位置</div>
          <div class="chips">
            <button class="chip plain" data-set="recenter">回到屏幕中间并贴顶</button>
          </div>
        </div>

        <div class="set-blk">
          <div class="set-h">天气地点 <span class="dim">现在：${I.esc(wx.place || "没设")}</span></div>
          <div class="chips">${placeChips}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">模块开关</div>
          <div class="chips">${mods}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">数据源 <span class="dim">改这里要动文件，岛只读</span></div>
          <div class="kv">
            <div><b>截图热键</b><span>${I.esc((data.clip && data.clip.hotkey) || "Alt+`")} · 框选后 Esc 取消</span></div>
            <div><b>翻译通道</b><span>${
              data.clip && data.clip.zen_key
                ? "OpenCode Zen · 已配 key（" + I.esc(data.clip.zen_model || "默认模型") + "）"
                : "OpenCode Zen · 还没配 key，翻译按钮会提示去配"
            }</span></div>
            <div><b>额度文件</b><span>${I.esc((q && q.file) || "quota.json")} · ${
        q && q.rows ? q.rows.length : 0
      } 条</span></div>
            <div><b>配置</b><span>${I.esc(data.path || "config.json")}</span></div>
          </div>
          <div class="chips">
            <button class="chip plain" data-set="refresh-all">全部重新取一遍</button>
            <span class="dim">天气/额度/Agent 都是只读的实时数据，卡住时点这里</span>
          </div>
        </div>

        <div class="set-blk">
          <div class="set-h">退出</div>
          <div class="chips">
            <button class="chip plain danger" data-set="quit">退出纯展示岛</button>
            <span class="dim">托盘左键显示/隐藏，右键也能退出</span>
          </div>
        </div>`;
    },

    footer: (data) =>
      data.path ? `配置：${data.path}` : "配置存在 %APPDATA%\\atoll\\config.json",
  });
})(window.Atoll);
