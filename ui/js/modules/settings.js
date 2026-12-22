/* 设置（模块 id: prefs）—— 独立设置窗的内容定义
 *
 * 数据来自 config.json（prefs.js 直接拿 I.cfg.get() 喂进来）。
 * 点按钮 / 填输入框 → I.cfg.save() → 后端落盘并广播 atoll://cfg-changed → 各窗同步。
 * 设置页已经搬出岛面板，只剩独立窗口一个入口；模块定义留着是为了复用渲染。
 */
(function (I) {
  /** 能放上长条的条目：模块自报 barItem 的都能放；agents 固定最左不参与配置 */
  function items() {
    return I.registry.list().filter((s) => s.barItem && s.id !== "agents");
  }

  /* ── Magpie 路由组清单：模块级缓存（P0-5）
     以前 onMount 只跑一次，每次 render() 重写 innerHTML 又把 [data-tr-routes] 重置成
     「正在问网关要清单…」且永不再拉。现在清单缓存在这里，render 直接回填；手动刷新走按钮。 */
  const routes = { loading: false, tried: false, loaded: false, error: null, items: [], current: "", note: "" };

  function routeHtml() {
    if (routes.loading) return `<span class="dim">正在问网关要清单…</span>`;
    if (routes.error) return `<span class="dim">问不到网关：${I.esc(routes.error)}</span>`;
    if (!routes.loaded) return `<span class="dim">还没拉清单，点「刷新清单」问问网关</span>`;
    const list = routes.items || [];
    if (!list.length) return `<span class="dim">${I.esc(routes.note || "网关里没有可选模型")}</span>`;
    const cur = routes.current || "";
    const pick = (m) =>
      `<button class="chip${m.id === cur ? " on" : ""}" data-set="tr-model" data-val="${I.esc(m.id)}" title="${I.esc(
        m.id
      )}">${I.esc(m.name || m.id)}</button>`;
    const groups = list.filter((m) => m.group);
    const models = list.filter((m) => !m.group).slice(0, 6);
    return (
      groups.map(pick).join("") +
      models.map(pick).join("") +
      `<span class="dim">当前 ${I.esc(cur)} · 网关共 ${list.length} 个，其余可改 config.json</span>`
    );
  }

  function paintRoutes() {
    document.querySelectorAll("[data-tr-routes]").forEach((box) => {
      box.innerHTML = routeHtml();
    });
  }

  async function loadRoutes(force) {
    if (routes.loading) return;
    if (!force && (routes.loaded || routes.tried)) return;
    routes.loading = true;
    routes.tried = true;
    routes.error = null;
    paintRoutes();
    try {
      const r = await I.invoke("tr_routes");
      routes.items = (r && r.items) || [];
      routes.current = (r && r.current) || "";
      routes.note = (r && r.note) || "";
      routes.loaded = true;
    } catch (e) {
      routes.error = String(e && e.message ? e.message : e);
      routes.loaded = false;
    }
    routes.loading = false;
    paintRoutes();
  }

  function chip(id, on, set) {
    const spec = I.registry.get(id);
    return `<button class="chip${on ? " on" : ""}" data-set="${set}" data-id="${id}">
      ${I.badge(spec ? spec.tint : "", spec ? spec.icon : I.icons.dot)}<span>${I.esc(
      spec ? spec.title : id
    )}</span></button>`;
  }

  /** 天气地点候选（点选）；要精确坐标用下面的自定义输入框 */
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

  const mod = {
    id: "prefs",
    title: "设置",
    icon: I.icons.gear,
    tint: "",
    order: 90,
    noMeasure: true, // 设置页比别的页长，自己在面板里滚，不把面板一起顶高

    /** 手动刷新路由组清单（prefs.js 的 data-set=tr-refresh 调这个） */
    refreshRoutes: () => loadRoutes(true),

    render: ({ data }) => {
      const bar = data.bar || { left: [], right: [] };
      const left = bar.left || [];
      const right = bar.right || [];
      const avail = items();
      const inLeft = (id) => left.includes(id);
      const inRight = (id) => right.includes(id);

      const themeVal = data.theme || "auto"; // 配置里 null = 跟随系统
      const themeChip = (val, label) =>
        `<button class="chip${themeVal === val ? " on" : ""}" data-set="theme" data-val="${val}">${label}</button>`;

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

      // 翻译通道：Magpie 网关（本机、免 key）或 OpenCode Zen（要 key）
      const clip = data.clip || {};
      const isMagpie = (clip.route || "magpie") !== "zen";
      const trChip = (val, label, on) =>
        `<button class="chip${on ? " on" : ""}" data-set="tr-route" data-val="${val}">${label}</button>`;
      const trBlock = `
        <div class="set-blk">
          <div class="set-h">翻译 <span class="dim">截图页的「译」走哪条路</span></div>
          <div class="chips">
            ${trChip("magpie", "Magpie 网关（本机·免 key）", isMagpie)}
            ${trChip("zen", "OpenCode Zen（要 key）", !isMagpie)}
          </div>
          <div class="set-h2">Magpie 网关地址</div>
          <div class="set-form">
            <input class="set-in grow" id="gwBase" type="text" spellcheck="false" value="${I.esc(
              clip.gw_base || ""
            )}" placeholder="http://127.0.0.1:3425/v1" />
            <button class="chip plain" data-set="gw-base">保存地址</button>
          </div>
          <div class="set-h2">OpenCode Zen Key <span class="dim">${
            clip.zen_key ? "已配置（留空＝不改）" : "还没配"
          } · 模型 ${I.esc(clip.zen_model || "gpt-5-mini")}</span></div>
          <div class="set-form">
            <input class="set-in grow" id="zenKey" type="password" autocomplete="off" spellcheck="false" placeholder="${
              clip.zen_key ? "••••••••（留空不改）" : "填 API Key"
            }" />
            <button class="chip plain" data-set="zen-key">保存 Key</button>
          </div>
          ${
            isMagpie
              ? `<div class="set-h2">路由组 <span class="dim">换个组＝换一批模型；点一下立刻生效</span>
                   <button class="chip mini" data-set="tr-refresh" title="重新问网关要清单">刷新清单</button></div>
                 <div class="chips" data-tr-routes>${routeHtml()}</div>`
              : ""
          }
        </div>`;

      const hiddenAgents = ((data.agents || {}).hidden || []).slice();
      const hiddenBlock = hiddenAgents.length
        ? hiddenAgents
            .map(
              (a) =>
                `<button class="chip" data-set="agent-unhide" data-app="${I.esc(a)}" title="恢复显示这条 Agent">恢复 ${I.esc(
                  a
                )}</button>`
            )
            .join("") + `<button class="chip plain" data-set="agent-unhide-all">全部恢复</button>`
        : `<span class="dim">没有被隐藏的 Agent</span>`;

      const search = data.search || {};
      const privacyOn = data.privacy !== false;

      return `
        <div class="set-blk">
          <div class="set-h">主题</div>
          <div class="chips">${themeChip("ink", "耀黑")}${themeChip("porcelain", "瓷白")}${themeChip(
        "auto",
        "跟随系统"
      )}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">长条左侧 <span class="dim">点一下加/去掉；同一项只会在一边，点另一侧会自动移过去</span></div>
          <div class="chips">${leftChips}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">长条右侧 <span class="dim">与左侧互斥：加到这边会自动从左边移除</span></div>
          <div class="chips">${rightChips}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">已隐藏的 Agent <span class="dim">隐藏只是不显示，数据照常刷新</span></div>
          <div class="chips">${hiddenBlock}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">位置</div>
          <div class="chips">
            <button class="chip plain" data-set="recenter">回到屏幕中间并贴顶</button>
          </div>
        </div>

        <div class="set-blk">
          <div class="set-h">天气地点 <span class="dim">现在：${I.esc(wx.place || "没设")} · ${
        wx.lat != null ? Number(wx.lat).toFixed(2) : "?"
      }, ${wx.lon != null ? Number(wx.lon).toFixed(2) : "?"}</span></div>
          <div class="chips">${placeChips}</div>
          <div class="set-h2">自定义城市 / 经纬度</div>
          <div class="set-form">
            <input class="set-in" id="wxPlaceInput" type="text" spellcheck="false" value="${I.esc(
              wx.place || ""
            )}" placeholder="城市名" />
            <input class="set-in num" id="wxLatInput" type="text" inputmode="decimal" value="${
              wx.lat != null ? I.esc(wx.lat) : ""
            }" placeholder="纬度" />
            <input class="set-in num" id="wxLonInput" type="text" inputmode="decimal" value="${
              wx.lon != null ? I.esc(wx.lon) : ""
            }" placeholder="经度" />
            <button class="chip plain" data-set="place-custom">保存地点</button>
          </div>
        </div>

        <div class="set-blk">
          <div class="set-h">模块开关</div>
          <div class="chips">${mods}</div>
        </div>

        <div class="set-blk">
          <div class="set-h">隐私 <span class="dim">额度备注里的账号默认脱敏，防屏幕共享泄露</span></div>
          <div class="chips">
            <button class="chip${privacyOn ? " on" : ""}" data-set="privacy" data-val="1">脱敏账号（推荐）</button>
            <button class="chip${!privacyOn ? " on" : ""}" data-set="privacy" data-val="0">显示原文</button>
          </div>
        </div>

        ${trBlock}

        <div class="set-blk">
          <div class="set-h">全局热键 <span class="dim">写法如 Alt+\` / Alt+S；支持字母、数字、F1–F12</span></div>
          <div class="set-form">
            <label class="set-lbl">截图</label>
            <input class="set-in grow" id="clipHotkey" type="text" spellcheck="false" value="${I.esc(
              clip.hotkey || "Alt+`"
            )}" placeholder="Alt+\`" />
          </div>
          <div class="set-form">
            <label class="set-lbl">搜索</label>
            <input class="set-in grow" id="searchHotkey" type="text" spellcheck="false" value="${I.esc(
              search.hotkey || "Alt+S"
            )}" placeholder="Alt+S" />
            <button class="chip plain" data-set="hotkeys">保存热键</button>
          </div>
        </div>

        <div class="set-blk">
          <div class="set-h">数据源 <span class="dim">改这里要动文件，岛只读</span></div>
          <div class="kv">
            <div><b>截图热键</b><span>${I.esc(clip.hotkey || "Alt+`")} · 框选后 Esc 取消</span></div>
            <div><b>翻译通道</b><span>${
              isMagpie
                ? "Magpie 网关 · " + I.esc(clip.gw_base || "http://127.0.0.1:3425/v1") + " · " + I.esc(clip.gw_model || "")
                : "OpenCode Zen · " + (clip.zen_key ? "已配 key" : "还没配 key")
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
            <button class="chip plain danger" data-set="quit">退出 Atoll</button>
            <span class="dim">托盘左键显示/隐藏，右键也能退出</span>
          </div>
        </div>`;
    },

    // 每次 render 后都会调（幂等）：缓存里有清单就直接回填，没有才去问网关
    onMount: () => {
      paintRoutes();
      loadRoutes(false);
    },

    footer: (data) =>
      data.path ? `配置：${data.path}` : "配置存在 %APPDATA%\\atoll\\config.json",
  };

  I.registry.defineModule(mod);
})(window.Atoll);