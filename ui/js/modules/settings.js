/* 设置（模块 id: prefs）—— 独立设置窗的内容定义
 *
 * V2（对标 macOS System Settings / Raycast）：单列清晰分组卡片，
 * 每组统一「label 左对齐 + 控件右对齐」的行式布局；
 * 主题 / 左右位置 / 隐私 / 翻译通道用原生感 Segmented Control，
 * 模块开关用 Toggle Switch。
 *
 * 数据来自 config.json（prefs.js 直接拿 I.cfg.get() 喂进来）。
 * 点控件 / 填输入框 → I.cfg.save() → 后端落盘并广播 atoll://cfg-changed → 各窗同步。
 */
(function (I) {
  /** 能放上长条的条目：模块自报 barItem 的都能放；agents 固定最左不参与配置 */
  function items() {
    return I.registry.list().filter((s) => s.barItem && s.id !== "agents");
  }

  /* ── Magpie 路由组清单：模块级缓存（P0-5）── */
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

  /** Segmented Control 的一段 */
  const segBtn = (on, attr, label) =>
    `<button class="seg-btn${on ? " on" : ""}" ${attr}>${label}</button>`;

  const mod = {
    id: "prefs",
    title: "设置",
    icon: I.icons.gear,
    tint: "",
    order: 90,
    noMeasure: true,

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

      /* ── 1. 外观 ── */
      const gAppear = `
        <section class="set-group">
          <div class="set-gh">外观</div>
          <div class="set-card">
            <div class="set-row">
              <div class="set-l"><b>主题</b><span>岛、搜索窗与设置窗同步切换，立即生效</span></div>
              <div class="seg-ctl">
                ${segBtn(themeVal === "ink", `data-set="theme" data-val="ink"`, "耀黑")}
                ${segBtn(themeVal === "porcelain", `data-set="theme" data-val="porcelain"`, "瓷白")}
                ${segBtn(themeVal === "auto", `data-set="theme" data-val="auto"`, "跟随系统")}
              </div>
            </div>
          </div>
        </section>`;

      /* ── 2. 长条布局：每个模块三段选择 左 / 右 / 不在长条 ── */
      const barRows = avail
        .map((s) => {
          const val = inLeft(s.id) ? "left" : inRight(s.id) ? "right" : "none";
          return `<div class="set-row">
            <div class="set-l">${I.badge(s.tint, s.icon)}<b>${I.esc(s.title)}</b></div>
            <div class="seg-ctl">
              ${segBtn(val === "left", `data-set="bar-pos" data-id="${I.esc(s.id)}" data-val="left"`, "左")}
              ${segBtn(val === "right", `data-set="bar-pos" data-id="${I.esc(s.id)}" data-val="right"`, "右")}
              ${segBtn(val === "none", `data-set="bar-pos" data-id="${I.esc(s.id)}" data-val="none"`, "不在长条")}
            </div>
          </div>`;
        })
        .join("");
      const gBar = `
        <section class="set-group">
          <div class="set-gh">长条布局</div>
          <div class="set-card">
            <div class="set-row">
              <div class="set-l">${I.badge("", I.icons.user)}<b>Agent 状态</b><span>永远固定在最左侧</span></div>
              <span class="set-fixed">固定</span>
            </div>
            ${barRows}
          </div>
        </section>`;

      /* ── 3. 模块开关 ── */
      const modRows = I.registry
        .list()
        .filter((s) => s.id !== "prefs")
        .map((s) => {
          const on = I.store.isEnabled(s.id);
          return `<div class="set-row">
            <div class="set-l">${I.badge(s.tint, s.icon)}<b>${I.esc(s.title)}</b></div>
            <button class="sw${on ? " on" : ""}" data-set="module" data-id="${I.esc(s.id)}" role="switch"
              aria-checked="${on}" aria-label="${I.esc(s.title)}" title="${on ? "已开启，点击关闭" : "已关闭，点击开启"}"><i></i></button>
          </div>`;
        })
        .join("");
      const gMods = `
        <section class="set-group">
          <div class="set-gh">模块</div>
          <div class="set-card">${modRows}</div>
        </section>`;

      /* ── 4. 天气地点 ── */
      const wx = data.weather || {};
      const placeChips = PLACES.map(([name, lat, lon]) => {
        const on = wx.place === name;
        return `<button class="chip${on ? " on" : ""}" data-set="place" data-place="${name}" data-lat="${lat}" data-lon="${lon}">${name}</button>`;
      }).join("");
      const gPlace = `
        <section class="set-group">
          <div class="set-gh">天气地点</div>
          <div class="set-card set-block">
            <div class="set-line">
              <b>${I.esc(wx.place || "没设")}</b>
              <span class="dim">${
                wx.lat != null ? Number(wx.lat).toFixed(2) : "?"
              }, ${wx.lon != null ? Number(wx.lon).toFixed(2) : "?"}</span>
            </div>
            <div class="chips">${placeChips}</div>
            <div class="set-sub">自定义城市 / 经纬度</div>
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
        </section>`;

      /* ── 5. 隐私 ── */
      const privacyOn = data.privacy !== false;
      const gPrivacy = `
        <section class="set-group">
          <div class="set-gh">隐私</div>
          <div class="set-card">
            <div class="set-row">
              <div class="set-l"><b>额度备注里的账号</b><span>默认脱敏，防屏幕共享时泄露</span></div>
              <div class="seg-ctl">
                ${segBtn(privacyOn, `data-set="privacy" data-val="1"`, "脱敏账号")}
                ${segBtn(!privacyOn, `data-set="privacy" data-val="0"`, "显示原文")}
              </div>
            </div>
          </div>
        </section>`;

      /* ── 6. 翻译 ── */
      const clip = data.clip || {};
      const isMagpie = (clip.route || "magpie") !== "zen";
      const gTrans = `
        <section class="set-group">
          <div class="set-gh">翻译</div>
          <div class="set-card">
            <div class="set-row">
              <div class="set-l"><b>通道</b><span>截图页的「译」走哪条路</span></div>
              <div class="seg-ctl">
                ${segBtn(isMagpie, `data-set="tr-route" data-val="magpie"`, "Magpie 网关")}
                ${segBtn(!isMagpie, `data-set="tr-route" data-val="zen"`, "OpenCode Zen")}
              </div>
            </div>
            <div class="set-block-in">
              <div class="set-sub">Magpie 网关地址 <span class="dim">本机 · 免 key</span></div>
              <div class="set-form">
                <input class="set-in grow" id="gwBase" type="text" spellcheck="false" value="${I.esc(
                  clip.gw_base || ""
                )}" placeholder="http://127.0.0.1:3425/v1" />
                <button class="chip plain" data-set="gw-base">保存地址</button>
              </div>
              <div class="set-sub">OpenCode Zen Key <span class="dim">${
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
                  ? `<div class="set-sub set-sub-row">路由组
                      <span class="dim">换个组＝换一批模型；点一下立刻生效</span>
                      <button class="chip mini" data-set="tr-refresh" title="重新问网关要清单">刷新清单</button>
                    </div>
                    <div class="chips" data-tr-routes>${routeHtml()}</div>`
                  : ""
              }
            </div>
          </div>
        </section>`;

      /* ── 7. 全局热键 ── */
      const search = data.search || {};
      const gKeys = `
        <section class="set-group">
          <div class="set-gh">全局热键</div>
          <div class="set-card">
            <div class="set-row">
              <label class="set-l" for="clipHotkey"><b>截图</b></label>
              <input class="set-in" id="clipHotkey" type="text" spellcheck="false" value="${I.esc(
                clip.hotkey || "Alt+`"
              )}" placeholder="Alt+\`" />
            </div>
            <div class="set-row">
              <label class="set-l" for="searchHotkey"><b>搜索</b></label>
              <input class="set-in" id="searchHotkey" type="text" spellcheck="false" value="${I.esc(
                search.hotkey || "Alt+S"
              )}" placeholder="Alt+S" />
            </div>
            <div class="set-row">
              <div class="set-l"><span>写法如 Alt+\` / Alt+S；支持字母、数字、F1–F12</span></div>
              <button class="chip plain" data-set="hotkeys">保存热键</button>
            </div>
          </div>
        </section>`;

      /* ── 8. 已隐藏的 Agent ── */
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
      const gHidden = `
        <section class="set-group">
          <div class="set-gh">已隐藏的 Agent</div>
          <div class="set-card set-block">
            <div class="chips">${hiddenBlock}</div>
            <div class="set-sub">隐藏只是不显示在长条和列表里，数据照常刷新</div>
          </div>
        </section>`;

      /* ── 9. 位置 ── */
      const gPos = `
        <section class="set-group">
          <div class="set-gh">位置</div>
          <div class="set-card">
            <div class="set-row">
              <div class="set-l"><b>岛的位置</b><span>拖到屏幕顶边会自动贴顶；也可以一键回到屏幕中间并贴顶</span></div>
              <button class="chip plain" data-set="recenter">回到屏幕中间并贴顶</button>
            </div>
          </div>
        </section>`;

      /* ── 10. 数据源 ── */
      const q = (I.store.get("quota") || {}).data || {};
      const gData = `
        <section class="set-group">
          <div class="set-gh">数据源</div>
          <div class="set-card">
            <div class="set-row">
              <div class="set-l"><b>截图热键</b></div>
              <span class="set-val">${I.esc(clip.hotkey || "Alt+`")} · 框选后 Esc 取消</span>
            </div>
            <div class="set-row">
              <div class="set-l"><b>翻译通道</b></div>
              <span class="set-val">${
                isMagpie
                  ? "Magpie 网关 · " + I.esc(clip.gw_base || "http://127.0.0.1:3425/v1") + " · " + I.esc(clip.gw_model || "")
                  : "OpenCode Zen · " + (clip.zen_key ? "已配 key" : "还没配 key")
              }</span>
            </div>
            <div class="set-row">
              <div class="set-l"><b>额度文件</b></div>
              <span class="set-val">${I.esc((q && q.file) || "quota.json")} · ${
                q && q.rows ? q.rows.length : 0
              } 条</span>
            </div>
            <div class="set-row">
              <div class="set-l"><b>配置</b></div>
              <span class="set-val">${I.esc(data.path || "config.json")}</span>
            </div>
            <div class="set-row">
              <div class="set-l"><span>天气 / 额度 / Agent 都是只读实时数据，卡住时点这里</span></div>
              <button class="chip plain" data-set="refresh-all">全部重新取一遍</button>
            </div>
          </div>
        </section>`;

      /* ── 11. 退出 ── */
      const gQuit = `
        <section class="set-group">
          <div class="set-gh">退出</div>
          <div class="set-card">
            <div class="set-row">
              <div class="set-l"><b>退出 Atoll</b><span>托盘左键显示 / 隐藏，右键也能退出</span></div>
              <button class="chip plain danger" data-set="quit">退出 Atoll</button>
            </div>
          </div>
        </section>`;

      return `<div class="set-wrap">
        ${gAppear}
        ${gBar}
        ${gMods}
        ${gPlace}
        ${gPrivacy}
        ${gTrans}
        ${gKeys}
        ${gHidden}
        ${gPos}
        ${gData}
        ${gQuit}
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