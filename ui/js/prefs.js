/* 设置窗（V3）：左侧 7 组导航 + 右侧卡片
 *
 * 分组：通用 / 外观与排版 / 停靠与长条 / 模块管理 / 天气 / 翻译与热键 / 关于
 * 所有改动走 I.cfg.save（后端 save_config 负责：模块开关即时生效、热键重注册、开机自启写注册表、
 * 停靠位置变化重新贴边，并广播 atoll://cfg-changed 给岛和搜索窗）。
 * 外观（字体/字号/缩放/圆角）与语言：保存后立即 apply，不用重启。
 */
(function (I) {
  const root = I.el("pwRoot");
  const nav = I.el("pwNav");
  const t = (k) => I.t(k);
  const esc = I.esc;

  const PAGES = [
    { id: "general", key: "g.general" },
    { id: "appearance", key: "g.appearance" },
    { id: "dock", key: "g.dock" },
    { id: "modules", key: "g.modules" },
    { id: "weather", key: "g.weather" },
    { id: "agents", key: "g.agents" },
    { id: "quota", key: "g.quota" },
    { id: "hotkeys", key: "g.hotkeys" },
    { id: "about", key: "g.about" },
  ];

  let page = "general";
  let catalog = [];
  let cfgPath = "";
  let keyStatus = { exists: false, path: "" };
  let trRoutes = { items: [], current: "" };
  let searchState = { q: "", items: [], busy: false, err: "" };
  let testState = { busy: false, ok: null, text: "" };
  let wxQuota = { date: "", count: 0, limit: 1000, soft_limit: 850, hard_limit: 980, mode: "normal" };
  let quotaProviders = { loading: false, error: "", agents: [] };
  let agentHooks = { loading: false, error: "", port: 17850, listening: false, added: [], discovered: [] };
  let agentAdapters = {
    running: [],
    formOpen: false,
    advOpen: false,
    testMsg: "",
    form: {
      app: "",
      process: "",
      busy: "停止,停止生成,停止回答,Stop,取消生成",
      wait: "继续生成,确认,允许",
      watch: "",
    },
  };
  let updateState = { busy: false, text: "", ok: null, res: null };
  let lastSaveAt = 0;

  async function loadWxQuota() {
    try {
      wxQuota = (await I.invoke("weather_quota")) || wxQuota;
    } catch (e) {
      I.log(`读取天气调用计数失败：${e}`);
    }
  }

  /** 额度接入清单：只含本机已安装或已上岛的 Agent（后端 quota_providers） */
  async function loadQuotaProviders() {
    quotaProviders.loading = true;
    quotaProviders.error = "";
    try {
      const r = await I.invoke("quota_providers");
      quotaProviders.agents = Array.isArray(r && r.agents) ? r.agents : [];
    } catch (e) {
      quotaProviders.agents = [];
      quotaProviders.error = String(e && e.message ? e.message : e);
    }
    quotaProviders.loading = false;
  }

  async function loadAgentHooks() {
    agentHooks.loading = true;
    agentHooks.error = "";
    try {
      const r = await I.invoke("agent_manage_state");
      agentHooks.port = (r && r.port) || 17850;
      agentHooks.listening = !!(r && r.listening);
      agentHooks.added = Array.isArray(r && r.added) ? r.added : [];
      agentHooks.discovered = Array.isArray(r && r.discovered) ? r.discovered : [];
    } catch (e) {
      agentHooks.error = String(e && e.message ? e.message : e);
    }
    try {
      agentAdapters.running = (await I.invoke("agent_running_apps")) || [];
    } catch (_) {}
    agentHooks.loading = false;
  }

  const agentsCfg = () => cfg().agents || {};

  const cfg = () => I.cfg.get();
  const ui = () => cfg().ui || {};
  const ap = () => cfg().appearance || {};
  const wx = () => cfg().weather || {};
  const qw = () => (cfg().weather && cfg().weather.qweather) || {};
  const clips = () => cfg().clip || {};
  const searchs = () => cfg().search || {};
  const stashc = () => cfg().stash || {};
  const DEF_STASH = {
    hotkey: "Alt+V",
    auto_capture: true,
    max_items: 200,
    max_days: 30,
    blacklist: [],
  };
  const barCfg = () => cfg().bar || { left: [], right: [] };

  function isEnabled(id) {
    const m = (cfg().modules || {})[id];
    if (m !== undefined) return !!m;
    const c = catalog.find((x) => x.id === id);
    return !!(c && c.enabled);
  }

  /* settings.js 可能要用到的极小 store 垫片（兼容保留） */
  I.store = I.store || {
    get: () => ({ id: "prefs", data: null, status: "ok" }),
    isEnabled,
    order: () => catalog.filter((c) => isEnabled(c.id)).map((c) => c.id),
    refresh: (id) => I.invoke("refresh_module", { id }).catch(() => {}),
    reloadCatalog: async () => {
      catalog = (await I.invoke("module_catalog")) || [];
      return catalog;
    },
    all: () => [],
  };

  /* ── 小控件生成器 ─────────────────────────────────────── */
  function seg(act, cur, opts) {
    return `<div class="seg-ctl">${opts
      .map(
        (o) =>
          `<button class="seg-btn${String(o.v) === String(cur) ? " on" : ""}" data-act="${act}" data-val="${esc(
            String(o.v)
          )}">${esc(o.label)}</button>`
      )
      .join("")}</div>`;
  }

  function sw(act, on, extra) {
    return `<button class="sw${on ? " on" : ""}" data-act="${act}" ${extra || ""} aria-pressed="${on ? "true" : "false"}"><i></i></button>`;
  }

  function row(label, _desc, control) {
    return `<div class="set-row"><div class="set-l"><b>${esc(label)}</b></div>${control || ""}</div>`;
  }

  function chip(label, attrs, on) {
    return `<button class="chip${on ? " on" : ""}" ${attrs || ""}>${esc(label)}</button>`;
  }

  const PRESET_FONTS = ["system", "harmony", "sourcehan", "yahei", "mono"];

  /* ── 各分组页 ─────────────────────────────────────────── */
  function pageGeneral() {
    const c = cfg();
    const themeCur = c.theme || "auto";
    const langCur = ui().lang || "system";
    const hc = Number(ui().hover_close_ms) || 1500;
    const he = Number(ui().hover_expand_ms);
    const sens = he <= 110 ? "quick" : he >= 280 ? "calm" : "normal";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.general"))}</div>
      <div class="set-card">
        ${row(
          t("set.theme"),
          t("set.theme.desc"),
          seg("theme", themeCur, [
            { v: "ink", label: t("set.theme.ink") },
            { v: "porcelain", label: t("set.theme.porcelain") },
            { v: "auto", label: t("set.theme.auto") },
          ])
        )}
        ${row(
          t("set.lang"),
          t("set.lang.desc"),
          seg("lang", langCur, [
            { v: "zh", label: t("set.lang.zh") },
            { v: "en", label: t("set.lang.en") },
            { v: "system", label: t("set.lang.system") },
          ])
        )}
        ${row(t("set.autostart"), t("set.autostart.desc"), sw("autostart", !!ui().autostart))}
        ${row(t("set.fullscreen"), t("set.fullscreen.desc"), sw("fullscreen", ui().fullscreen_avoid !== false))}
        ${row(
          t("set.hover_close"),
          t("set.hover_close.desc"),
          seg("hover-close", hc <= 1000 ? 800 : hc >= 2200 ? 3000 : 1500, [
            { v: 800, label: t("set.hover_close.800") },
            { v: 1500, label: t("set.hover_close.1500") },
            { v: 3000, label: t("set.hover_close.3000") },
          ])
        )}
        ${row(
          t("set.hover_sens"),
          t("set.hover_sens.desc"),
          seg("hover-sens", sens, [
            { v: "quick", label: t("set.hover_sens.quick") },
            { v: "normal", label: t("set.hover_sens.normal") },
            { v: "calm", label: t("set.hover_sens.calm") },
          ])
        )}
        ${row(t("set.privacy"), t("set.privacy.desc"), sw("privacy", c.privacy !== false))}
      </div>
    </div>`;
  }

  function pageAppearance() {
    const a = ap();
    const font = a.font || "system";
    const isPreset = PRESET_FONTS.includes(font);
    const fs = Number(a.font_size) || 14;
    const sc = Number(a.scale) || 1;
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.appearance"))}</div>
      <div class="set-card">
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.font"))}</b></div>
          <div class="chips" style="padding-top:4px">
            ${PRESET_FONTS.map((f) => chip(t("set.font." + f), `data-act="font" data-val="${f}"`, font === f)).join("")}
          </div>
          <div class="set-form" style="flex-basis:100%; padding-top:4px">
            <input class="set-in grow" id="fontCustom" data-change="font-custom" placeholder="${esc(
              t("set.font.custom_ph")
            )}" value="${isPreset ? "" : esc(font)}" />
            <button class="chip" data-act="font-custom">${esc(t("set.font.custom"))}</button>
          </div>
        </div>
        ${row(
          t("set.font_size"),
          t("set.font_size.desc"),
          seg(
            "font-size",
            fs,
            [12, 13, 14, 15, 16].map((n) => ({ v: n, label: String(n) + " px" }))
          )
        )}
        ${row(
          t("set.scale"),
          t("set.scale.desc"),
          seg(
            "scale",
            sc,
            [0.9, 1.0, 1.1, 1.2].map((n) => ({ v: n, label: Math.round(n * 100) + "%" }))
          )
        )}
        ${row(
          t("set.radius"),
          t("set.radius.desc"),
          seg("radius", a.radius === "square" ? "square" : "round", [
            { v: "round", label: t("set.radius.round") },
            { v: "square", label: t("set.radius.square") },
          ])
        )}
      </div>
    </div>`;
  }

  function barSideHtml(side) {
    const list = (barCfg()[side] || []).slice();
    const rows = list.length
      ? list
          .map((id, i) => {
            const spec = I.registry.get(id);
            const title = spec ? spec.title : id;
            return `<div class="set-item">
              <span class="nm">${esc(title)}</span>
              <button class="mv" data-act="bar-move" data-side="${side}" data-id="${esc(id)}" data-dir="-1" title="上移" ${
              i === 0 ? "disabled" : ""
            }>↑</button>
              <button class="mv" data-act="bar-move" data-side="${side}" data-id="${esc(id)}" data-dir="1" title="下移" ${
              i === list.length - 1 ? "disabled" : ""
            }>↓</button>
              <button class="mv rm" data-act="bar-rm" data-side="${side}" data-id="${esc(id)}" title="移出">✕</button>
            </div>`;
          })
          .join("")
      : `<div class="set-empty">${esc(t("set.bar_empty"))}</div>`;

    const other = side === "left" ? "right" : "left";
    const avail = I.registry
      .list()
      .filter((s) => s.id !== "prefs" && s.id !== "agents" && s.barItem && isEnabled(s.id))
      .filter((s) => !list.includes(s.id) && !(barCfg()[other] || []).includes(s.id));
    const addKey = side === "left" ? "bar.add_left" : "bar.add_right";
    const add =
      avail.length > 0
        ? `<div class="set-avail">${avail
            .map((s) => chip(`${t(addKey)} ${s.title}`, `data-act="bar-add" data-side="${side}" data-id="${s.id}"`))
            .join("")}</div>`
        : "";
    return `<div class="set-block"><div class="set-l"><b>${esc(
      t(side === "left" ? "set.bar_left" : "set.bar_right")
    )}</b></div>${rows}${add}</div>`;
  }

  function pageDock() {
    const w = cfg().window || {};
    const edgeCur = w.edge || "top";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.dock"))}</div>
      <div class="set-card">
        ${row(
          t("set.dock_edge"),
          t("set.dock_edge.desc"),
          seg("dock", edgeCur, [
            { v: "top", label: t("set.dock_edge.top") },
            { v: "left", label: t("set.dock_edge.left") },
            { v: "right", label: t("set.dock_edge.right") },
          ])
        )}
        ${row(
          t("set.recenter"),
          t("set.recenter.desc"),
          chip(t("set.recenter.btn"), `data-act="recenter"`)
        )}
      </div>
      <div class="set-card" style="padding:0 12px">${barSideHtml("left")}${barSideHtml("right")}</div>
    </div>`;
  }

  function pageModules() {
    const rows = catalog
      .filter((c) => c.id !== "prefs" && c.id !== "settings")
      .map((c) => {
        const on = isEnabled(c.id);
        return `<div class="set-item">
          <span class="nm">${esc(c.title || c.id)}</span>
          ${sw("module", on, `data-id="${esc(c.id)}"`)}
        </div>`;
      })
      .join("");
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.modules"))}</div>
      <div class="set-card">${rows || `<div class="set-empty">—</div>`}</div>
    </div>`;
  }

  function pageWeather() {
    const w = wx();
    const q = qw();
    const srcCur = w.source === "open-meteo" ? "open-meteo" : "qweather";
    const locs = searchState.items.length
      ? `<div class="set-loc">${searchState.items
          .map((it, i) => {
            const label = it.label || [it.adm1, it.name].filter(Boolean).join(" · ") || it.name || "?";
            return `<button data-act="place-pick" data-i="${i}"><span>${esc(label)}</span><small>${Number(
              it.lat
            ).toFixed(2)}, ${Number(it.lon).toFixed(2)}</small></button>`;
          })
          .join("")}</div>`
      : "";
    const searchErr = searchState.err
      ? `<div class="set-out bad"><span class="k">!</span><span>${esc(searchState.err)}</span></div>`
      : "";
    const testCls = testState.busy ? "" : testState.ok === true ? "ok" : testState.ok === false ? "bad" : "";
    const quotaCount = Number(wxQuota.count) || 0;
    const quotaLimit = Number(wxQuota.limit) || 1000;
    const quotaRow = `<div class="set-row" id="wxQuotaRow">
      <div class="set-l"><b>${esc(isEn() ? "QWeather calls today" : "今日和风调用")}</b></div>
      <div class="set-val" style="font-variant-numeric:tabular-nums"><b>${quotaCount} / ${quotaLimit}</b></div>
    </div>`;
    const testHtml = testState.busy
      ? `<div class="set-out"><span class="k">…</span><span>${esc(t("set.qw_test.running"))}</span></div>`
      : testState.text
      ? `<div class="set-out ${testCls}"><span class="k">${
          testState.ok ? "✓ " + esc(t("set.qw_test.ok")) : "✕ " + esc(t("set.qw_test.fail"))
        }</span><span>${esc(testState.text)}</span></div>`
      : `<div class="set-out" id="qwTestOut"></div>`;

    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.weather"))}</div>

      <div class="set-card">
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.place"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="wxPlaceInput" data-change="place-input" placeholder="${esc(
              t("set.place.ph")
            )}" value="${esc(searchState.q || w.place || "")}" />
            <button class="chip" data-act="place-search" ${searchState.busy ? "disabled" : ""}>${
      searchState.busy ? esc(t("set.place.searching")) : esc(t("set.place.search"))
    }</button>
          </div>
          ${locs}
          ${searchErr}
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.latlon"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in num" id="wxLatInput" data-change="lat-input" value="${esc(
              String(w.lat ?? "")
            )}" placeholder="lat" />
            <input class="set-in num" id="wxLonInput" data-change="lon-input" value="${esc(
              String(w.lon ?? "")
            )}" placeholder="lon" />
            <button class="chip" data-act="latlon-save">${esc(t("btn.save"))}</button>
          </div>
        </div>
        ${row(
          t("set.source"),
          t("set.source.desc"),
          seg("wx-source", srcCur, [
            { v: "qweather", label: t("set.source.qweather") },
            { v: "open-meteo", label: t("set.source.open") },
          ])
        )}
      </div>

      <div class="set-card">
        ${quotaRow}
        ${row(t("set.qw_enabled"), t("set.qw_enabled.desc"), sw("qw-enabled", q.enabled !== false))}
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.qw_dev"))}</b></div>
          <input class="set-in full" id="qwDev" data-change="qw-dev" value="${esc(q.developer_id || "")}" placeholder="Qxxxxxxxxx" />
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.qw_kid"))}</b></div>
          <input class="set-in full" id="qwKid" data-change="qw-kid" value="${esc(q.kid || "")}" placeholder="Pxxxxxxxxx" />
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.qw_sub"))}</b></div>
          <input class="set-in full" id="qwSub" data-change="qw-sub" value="${esc(q.sub || "")}" placeholder="Project ID" />
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.qw_host"))}</b></div>
          <input class="set-in full" id="qwHost" data-change="qw-host" value="${esc(
            q.host || ""
          )}" placeholder="${esc(t("set.qw_host_ph"))}" />
        </div>
        <div class="set-row">
          <div class="set-l"><b>${esc(t("set.qw_key"))}</b></div>
          <div class="set-val"><span class="set-dot ${keyStatus.exists ? "ok" : "bad"}"></span>${
      keyStatus.exists ? esc(t("set.qw_key.found")) : esc(t("set.qw_key.missing"))
    }<br />${esc(keyStatus.path || "")}</div>
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.qw_test"))}</b></div>
          <div class="chips">
            ${chip(testState.busy ? t("set.qw_test.running") : t("set.qw_test.btn"), `data-act="qw-test" ${
      testState.busy ? "disabled" : ""
    }`)}
            ${chip(t("set.qw_refresh"), `data-act="wx-refresh"`)}
          </div>
          <div style="flex-basis:100%">${testHtml}</div>
        </div>
      </div>
    </div>`;
  }

  /* ── 额度（Layer 2：按需连接账号 / 填 API Key）── */
  function methodHtml(a, m) {
    const app = esc(a.app || "");
    const id = esc(m.id || "");
    const label = esc(m.label || m.id || "");
    const placeholder = m.placeholder ? esc(m.placeholder) : "";
    const hint = m.hint ? esc(m.hint) : "";
    const configured = !!m.configured;

    if (m.type === "key") {
      const ph = configured ? esc(t("set.quota.saved")) : placeholder || hint || label;
      return `<div class="q-method">
        <div class="q-method-head"><b>${label}</b>${
          configured
            ? `<span class="q-tag ok">${esc(t("set.quota.configured"))}</span>`
            : `<span class="q-tag">${esc(t("set.quota.unconfigured"))}</span>`
        }</div>
        <div class="set-form">
          <input class="set-in grow" id="qk-${id}" type="password" autocomplete="off" placeholder="${ph}" />
          <button class="chip" data-act="quota-key-save" data-provider="${id}" data-app="${app}">${esc(t("btn.save"))}</button>
          ${configured ? `<button class="chip plain" data-act="quota-key-clear" data-provider="${id}" data-app="${app}">${esc(t("set.quota.clear"))}</button>` : ""}
        </div>
        ${hint && !configured ? `<div class="set-sub">${hint}</div>` : ""}
      </div>`;
    }

    // type === "login"：连接 / 完成连接 / 断开连接；登录窗弹出后完成连接按钮仍留在设置窗上可点
    return `<div class="q-method">
      <div class="q-method-head"><b>${label}</b>${
        configured
          ? `<span class="q-tag ok">${esc(t("set.quota.connected"))}</span>`
          : `<span class="q-tag">${esc(t("set.quota.disconnected"))}</span>`
      }</div>
      <div class="chips">
        <button class="chip" data-act="quota-connect" data-app="${app}">${esc(t("set.quota.connect"))}</button>
        <button class="chip plain" data-act="quota-finish" data-app="${app}">${esc(t("set.quota.finish"))}</button>
        ${configured ? `<button class="chip danger" data-act="quota-disconnect" data-provider="${id}">${esc(t("set.quota.disconnect"))}</button>` : ""}
      </div>
      ${hint ? `<div class="set-sub">${hint}</div>` : ""}
    </div>`;
  }

  function providerCard(a) {
    const app = esc(a.app || "");
    const name = esc(a.name || a.app || "");
    const tags = [
      a.active ? `<span class="q-tag ok">${esc(t("set.quota.on_island"))}</span>` : "",
      a.auto_detected ? `<span class="q-tag ok">${esc(isEn() ? "Auto-detected" : "本地已就绪")}</span>` : "",
      a.installed ? `<span class="q-tag">${esc(t("set.quota.installed"))}</span>` : "",
    ].join("");
    const methods = Array.isArray(a.methods) ? a.methods : [];
    const methodsHtml = methods.length
      ? methods.map((m) => methodHtml(a, m)).join("")
      : `<div class="set-sub">${esc(a.note || t("set.quota.local_note"))}</div>`;
    const noteHtml = a.note && methods.length ? `<div class="set-sub">${esc(a.note)}</div>` : "";
    return `<div class="set-card q-provider">
      <div class="q-provider-head"><span class="q-provider-name">${name}</span>${tags}</div>
      ${noteHtml}
      ${methodsHtml}
    </div>`;
  }

  function pageQuota() {
    const agents = quotaProviders.agents || [];
    const loading = quotaProviders.loading
      ? `<div class="set-out"><span class="k">…</span><span>${esc(t("set.quota.loading"))}</span></div>`
      : "";
    const err = quotaProviders.error
      ? `<div class="set-out bad"><span class="k">!</span><span>${esc(quotaProviders.error)}</span></div>`
      : "";
    const cards = agents.length
      ? agents.map((a) => providerCard(a)).join("")
      : loading
      ? ""
      : `<div class="set-card"><div class="set-row" style="flex-direction:column;align-items:flex-start;gap:8px;padding:10px 0">
          <b>还没有已接入的 Agent</b>
          <span style="font-size:12px;color:var(--t3)">开箱默认不预置任何 Agent。在「Agent 接入」添加后，岛上与这里会自动同步显示对应 Agent 的额度、积分或用量。</span>
          <button class="chip on" data-act="goto-agents-page">前往添加 Agent</button>
        </div></div>`;
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.quota"))}</div>
      <div class="set-hint">${esc(t("set.quota.desc"))}</div>
      ${loading}${err}${cards}
    </div>`;
  }

  function pageHotkeys() {
    const c = clips();
    const st = { ...DEF_STASH, ...stashc() };
    const route = c.route === "zen" ? "zen" : "magpie";
    const to = String(c.to || "中文").toLowerCase() === "english" || c.to === "en" ? "en" : "zh";
    const gwOptions = (trRoutes.items || [])
      .map((it) => `<option value="${esc(it.id)}" ${it.id === c.gw_model ? "selected" : ""}>${esc(it.name || it.id)}</option>`)
      .join("");
    const hasGw = (trRoutes.items || []).some((it) => it.id === c.gw_model);
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.hotkeys"))}</div>
      <div class="set-card">
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.clip_hotkey"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="clipHotkey" value="${esc(c.hotkey || "")}" placeholder="Alt+Shift+S" />
          </div>
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.search_hotkey"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="searchHotkey" value="${esc(searchs().hotkey || "")}" placeholder="Alt+Space" />
          </div>
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.stash_hotkey"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="stashHotkey" value="${esc(st.hotkey || "")}" placeholder="Alt+V" />
            <button class="chip" data-act="hotkeys-save">${esc(t("btn.apply_hk"))}</button>
          </div>
        </div>
      </div>

      <div class="set-card">
        <div class="pw-title" style="margin-bottom:4px">${esc(t("g.hotkeys"))} · ${esc(isEn() ? "Clipboard stash" : "剪贴板中转站")}</div>
        ${row(t("set.stash_auto"), t("set.stash_auto.desc"), seg("stash-auto", st.auto_capture ? "1" : "0", [
          { v: "1", label: t("set.stash_auto.on") },
          { v: "0", label: t("set.stash_auto.off") },
        ]))}
        <div class="set-ctl-row">
          <div class="set-l"><b>${esc(t("set.stash_max_items"))}</b></div>
          <div class="set-form">
            <input class="set-in" id="stashMaxItems" type="number" min="10" max="2000" step="10" value="${esc(
              String(st.max_items || 200)
            )}" style="width:100px" />
          </div>
        </div>
        <div class="set-ctl-row">
          <div class="set-l"><b>${esc(t("set.stash_max_days"))}</b></div>
          <div class="set-form">
            <input class="set-in" id="stashMaxDays" type="number" min="1" max="365" step="1" value="${esc(
              String(st.max_days || 30)
            )}" style="width:100px" />
          </div>
        </div>
        <div class="set-ctl-row" style="align-items:flex-start">
          <div class="set-l"><b>${esc(t("set.stash_blacklist"))}</b></div>
          <div class="set-form" style="flex-direction:column;align-items:stretch;gap:6px">
            <textarea class="set-in" id="stashBlacklist" rows="4" spellcheck="false" style="resize:vertical">${esc(
              (st.blacklist || []).join("\n")
            )}</textarea>
            <button class="chip" data-act="stash-save" style="align-self:flex-end">${esc(t("set.stash_save"))}</button>
          </div>
        </div>
      </div>

      <div class="set-card">
        ${row(
          t("set.tr_route"),
          t("set.tr_route.desc"),
          seg("tr-route", route, [
            { v: "magpie", label: t("set.tr_route.magpie") },
            { v: "zen", label: t("set.tr_route.zen") },
          ])
        )}
        ${row(
          t("set.tr_to"),
          t("set.tr_to.desc"),
          seg("tr-to", to, [
            { v: "zh", label: t("set.tr_to.zh") },
            { v: "en", label: t("set.tr_to.en") },
          ])
        )}
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.gw_base"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="gwBase" value="${esc(c.gw_base || "")}" placeholder="http://127.0.0.1:3425/v1" />
            <button class="chip" data-act="gw-base-save">${esc(t("btn.save"))}</button>
          </div>
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.gw_model"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <select class="set-sel" id="gwModel" data-change="gw-model" style="flex:1 1 150px">
              ${!hasGw && c.gw_model ? `<option value="${esc(c.gw_model)}" selected>${esc(c.gw_model)}</option>` : ""}
              ${gwOptions || `<option value="">—</option>`}
            </select>
          </div>
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.zen_key"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="zenKey" type="password" autocomplete="off" placeholder="${esc(
              c.zen_key ? t("set.zen_key.saved_ph") : t("set.zen_key.ph")
            )}" />
            <button class="chip" data-act="zen-key-save">${esc(t("btn.save"))}</button>
          </div>
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.zen_model"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="zenModel" data-change="zen-model" value="${esc(c.zen_model || "")}" placeholder="gpt-5-mini" />
          </div>
        </div>
      </div>
    </div>`;
  }

  function pageAbout() {
    const ups = cfg().updates || {};
    const ur = updateState.res;
    const updMsg = updateState.text
      ? `<div class="set-hint" style="color:${updateState.ok === false ? "var(--st-err, #e0433a)" : "var(--t2)"}">${esc(
          updateState.text
        )}</div>`
      : "";
    const notes =
      ur && ur.has_update && ur.notes
        ? `<div class="set-hint">${esc(String(ur.latest || "") + "：" + String(ur.notes || ""))}</div>`
        : "";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.about"))}</div>
      <div class="pw-about">
        <svg class="mark" viewBox="140 140 744 744" aria-hidden="true">
          <path d="M 812.70 402.55 A 320 320 0 1 1 621.45 211.30" />
          <circle cx="738.27" cy="285.73" r="72" />
        </svg>
        <b>Atoll</b>
      </div>
      <div class="set-card">
        ${row(t("set.about.version"), "", `<span class="set-val">v0.3.0 · Release</span>`)}
        ${row(t("set.about.config"), "", `<span class="set-val">${esc(cfgPath || "—")}</span>`)}
        ${row(
          "更新源",
          "",
          `<div class="set-form" style="flex:1 1 260px"><input class="set-in grow" id="updUrl" data-change="update-url" placeholder="https://…/atoll-update.json" value="${esc(
            ups.manifest_url || ""
          )}" /></div>`
        )}
        ${row(
          "更新",
          "",
          `<div class="set-form"><button class="chip" data-act="update-check" ${updateState.busy ? "disabled" : ""}>${
            updateState.busy ? "检查中…" : "检查更新"
          }</button><button class="chip" data-act="update-apply" ${
            updateState.busy || !(ur && ur.has_update) ? "disabled" : ""
          }>一键更新${ur && ur.has_update ? " v" + esc(ur.latest) : ""}</button></div>`
        )}
        ${updMsg}${notes}
        ${row(
          "首次启动引导",
          "",
          `<button class="chip" data-act="onboarding-open">重新打开引导</button>`
        )}
      </div>
    </div>`;
  }

  function renderNav() {
    nav.innerHTML = PAGES.map(
      (p) =>
        `<button data-nav="${p.id}" class="${p.id === page ? "on" : ""}"><span class="n-dot"></span><span>${esc(
          t(p.key)
        )}</span></button>`
    ).join("");
  }

  function buildAdapterSpecFromForm() {
    const app = (readVal("agApp") || agentAdapters.form.app || "").trim();
    const process = (readVal("agProc") || agentAdapters.form.process || "").trim();
    const busyRaw = readVal("agBusy") || agentAdapters.form.busy || "";
    const waitRaw = readVal("agWait") || agentAdapters.form.wait || "";
    const watchRaw = (readVal("agWatch") || agentAdapters.form.watch || "").trim();
    const splitCsv = (s) =>
      String(s)
        .split(/[,，\n]/)
        .map((x) => x.trim())
        .filter(Boolean);
    const busy_buttons = splitCsv(busyRaw);
    const wait_buttons = splitCsv(waitRaw);
    const paths = splitCsv(watchRaw);
    return {
      app,
      letter: "",
      process,
      aliases: [],
      desktop: true,
      enabled: true,
      uia: busy_buttons.length || wait_buttons.length ? { busy_buttons, wait_buttons } : null,
      watch: paths.length ? { paths } : null,
    };
  }

  function pageAgents() {
    const a = agentsCfg();
    const dotColor = agentHooks.listening ? "var(--st-run)" : "var(--t3)";
    const statusText = agentHooks.listening
      ? `桥接就绪 · 127.0.0.1:${agentHooks.port}`
      : `端口 ${agentHooks.port} 未监听`;

    const runOpts = (agentAdapters.running || [])
      .map(
        (r) =>
          `<option value="${esc(r.process)}" data-title="${esc(r.title)}">${esc(r.process)} — ${esc(r.title)}</option>`
      )
      .join("");

    const advHtml = agentAdapters.advOpen
      ? `
        <input id="agBusy" class="set-in" placeholder="干活时出现的按钮词（逗号分隔）" value="${esc(agentAdapters.form.busy)}" />
        <input id="agWait" class="set-in" placeholder="等你确认的按钮词（逗号分隔）" value="${esc(agentAdapters.form.wait)}" />
        <input id="agWatch" class="set-in" placeholder="可选：监控日志/库路径（支持 %LOCALAPPDATA% 与 *）" value="${esc(agentAdapters.form.watch)}" />`
      : "";

    const formHtml = agentAdapters.formOpen
      ? `
        <div class="set-card">
          <div class="set-h" style="display:flex;justify-content:space-between;align-items:center">
            <span>添加 / 编辑 Agent</span>
            <button class="chip" data-act="agent-adapter-toggle">关闭</button>
          </div>
          <div class="set-row" style="flex-direction:column;align-items:stretch;gap:8px;padding-top:8px">
            <div style="display:flex;gap:8px;align-items:center">
              <select id="agPick" class="set-in" style="flex:1" data-in="ag-pick">
                <option value="">从当前运行窗口快选…</option>
                ${runOpts}
              </select>
              <button class="chip" data-act="agent-hooks-refresh">刷新</button>
            </div>
            <div style="display:flex;gap:8px">
              <input id="agApp" class="set-in" style="flex:1" placeholder="显示名（如 豆包 / Kimi / 元宝）" value="${esc(agentAdapters.form.app)}" />
              <input id="agProc" class="set-in" style="flex:1" placeholder="进程名（不含 .exe）" value="${esc(agentAdapters.form.process)}" />
            </div>
            <div style="display:flex;align-items:center;justify-content:space-between">
              <button class="chip" data-act="agent-adapter-adv">${agentAdapters.advOpen ? "收起高级规则 ▴" : "高级探测规则（已预填通用词）▾"}</button>
              <span style="font-size:11px;color:var(--t3)">保存为标准 JSON，热加载立即生效</span>
            </div>
            ${advHtml}
            ${agentAdapters.testMsg ? `<div style="font-size:11.5px;color:var(--t2)">${esc(agentAdapters.testMsg)}</div>` : ""}
            <div style="display:flex;gap:8px;justify-content:flex-end">
              <button class="chip" data-act="agent-adapter-test-form">实测</button>
              <button class="chip on" data-act="agent-adapter-save">保存</button>
            </div>
          </div>
        </div>`
      : "";

    const addedList = agentHooks.added || [];
    const addedHtml = agentHooks.loading
      ? `<div class="set-row"><div class="set-l"><b>正在读取…</b></div></div>`
      : addedList.length
      ? addedList
          .map(
            (it) => `
          <div class="set-row">
            <div class="set-l">
              <b>${esc(it.app)} <span style="font-weight:500;font-size:11px;color:var(--t3);margin-left:4px">${esc(it.mode_label)}</span></b>
              <span style="font-size:11.5px;color:var(--t3);display:block;margin-top:2px">${esc(it.note)}</span>
            </div>
            <div style="display:flex;gap:6px;flex:none">
              <button class="chip" data-act="agent-managed-test" data-id="${esc(it.id)}" data-app="${esc(it.app)}" data-kind="${esc(it.kind)}">测试</button>
              ${it.can_edit ? `<button class="chip" data-act="agent-managed-edit" data-app="${esc(it.app)}">编辑</button>` : ""}
              <button class="chip" data-act="agent-managed-remove" data-id="${esc(it.id)}" data-app="${esc(it.app)}">移除</button>
            </div>
          </div>`
          )
          .join("")
      : `
        <div class="set-row" style="flex-direction:column;align-items:flex-start;gap:8px;padding:12px 0">
          <b>还没有接入任何 Agent</b>
          <span style="font-size:12px;color:var(--t3)">从下方「本机发现」一键添加，或点右上角「+ 添加 Agent」选择任意软件，也可以点「让 AI 帮我接」把标准提示词发给你的 AI 自己配。</span>
          <div style="display:flex;gap:8px;margin-top:2px">
            <button class="chip on" data-act="agent-adapter-toggle">+ 添加 Agent</button>
            <button class="chip" data-act="agent-copy-prompt">让 AI 帮我接</button>
          </div>
        </div>`;

    const discList = agentHooks.discovered || [];
    const discCard = discList.length
      ? `
        <div class="set-card">
          <div class="set-h">本机发现（可一键添加）</div>
          ${discList
            .map(
              (d) => `
            <div class="set-row">
              <div class="set-l">
                <b>${esc(d.app)} <span style="font-weight:500;font-size:11px;color:var(--t3);margin-left:4px">${esc(d.mode_label)}</span></b>
                <span style="font-size:11.5px;color:var(--t3);display:block;margin-top:2px">${esc(d.note)}</span>
              </div>
              <button class="chip on" data-act="agent-add-discovered" data-id="${esc(d.id)}">+ 添加</button>
            </div>`
            )
            .join("")}
        </div>`
      : "";

    return `
      <div class="set-card">
        <div class="set-row" style="padding:2px 0">
          <div class="set-l" style="display:flex;align-items:center;gap:8px">
            <i style="width:7px;height:7px;border-radius:50%;background:${dotColor};display:inline-block"></i>
            <span style="font-size:12.5px;color:var(--t2)">${esc(statusText)}</span>
          </div>
          <div style="display:flex;gap:6px;flex:none">
            <button class="chip" data-act="agent-copy-prompt" title="复制标准接口提示词，发给任意 Agent 即可自动接入">让 AI 帮我接</button>
            <button class="chip on" data-act="agent-adapter-toggle">+ 添加 Agent</button>
          </div>
        </div>
      </div>
      ${formHtml}
      <div class="set-card">
        <div class="set-h" style="display:flex;justify-content:space-between;align-items:center">
          <span>我的 Agent（${addedList.length}）</span>
          <button class="chip" data-act="agent-hooks-refresh">刷新</button>
        </div>
        ${addedHtml}
      </div>
      ${discCard}
      <div class="set-card">
        <div class="set-h">交互与提醒</div>
        ${row("允许在岛内直接审批（Allow / Deny）", "", sw("agent-inline-approval", !!a.inline_approval))}
        ${row("长任务完成 / 等待审批柔和提示音（全屏静音）", "", sw("agent-sound-notify", !!a.sound_notify))}
      </div>`;
  }

  function renderPage() {
    let html = "";
    if (page === "general") html = pageGeneral();
    else if (page === "appearance") html = pageAppearance();
    else if (page === "dock") html = pageDock();
    else if (page === "modules") html = pageModules();
    else if (page === "weather") html = pageWeather();
    else if (page === "agents") html = pageAgents();
    else if (page === "quota") html = pageQuota();
    else if (page === "hotkeys") html = pageHotkeys();
    else html = pageAbout();
    root.innerHTML = html;
    // 切页时回到顶部
    root.scrollTop = 0;
  }

  function render() {
    renderNav();
    renderPage();
  }

  /* ── 保存工具 ─────────────────────────────────────────── */
  async function savePatch(patch) {
    lastSaveAt = Date.now();
    await I.cfg.save(patch);
    lastSaveAt = Date.now();
  }

  function readVal(id) {
    const el = document.getElementById(id);
    return el ? String(el.value || "").trim() : "";
  }

  /** 和后端 hotkey::parse 同一套口径：至少一个修饰键 + 恰好一个主键 */
  function validHotkey(s) {
    const parts = String(s || "")
      .toLowerCase()
      .split("+")
      .map((x) => x.trim())
      .filter(Boolean);
    if (parts.length < 2) return false;
    const mods = ["alt", "ctrl", "control", "shift", "win", "super", "meta"];
    let keys = 0;
    for (const p of parts) {
      if (mods.includes(p)) continue;
      const ok =
        /^[a-z0-9]$/.test(p) ||
        /^f([1-9]|1[0-2])$/.test(p) ||
        ["`", "·", "backquote", "oem_3", ".", "period", ",", "comma", "space", "spacebar", "tab", "enter", "return"].includes(p);
      if (!ok) return false;
      keys++;
    }
    return keys === 1 && parts.filter((p) => mods.includes(p)).length >= 1;
  }

  const isEn = () => (I.i18n && I.i18n.lang() === "en") || document.documentElement.lang === "en";
  const toast = (m) => (I.toast ? I.toast(m) : I.log(m));
  const savedMsg = () => (isEn() ? "Saved" : "已保存");

  /** 额度接入变更后：刷新额度模块快照 + 重拉清单 + 重渲染 */
  async function quotaSync() {
    I.invoke("refresh_module", { id: "quota" }).catch(() => {});
    await loadQuotaProviders();
    renderPage();
  }

  /* ── 点按钮：改配置 ───────────────────────────────────── */
  async function act(name, d) {
    const c = cfg();
    const u = ui();
    const a = ap();
    const w = wx();
    const q = qw();

    if (name === "theme") {
      lastSaveAt = Date.now();
      I.theme.set(d.val === "auto" ? null : d.val);
      lastSaveAt = Date.now();
      return renderPage();
    }
    if (name === "lang") {
      await savePatch({ ui: { lang: d.val } });
      if (I.i18n) I.i18n.refresh();
      if (I.appearance) I.appearance.apply();
      return render();
    }
    if (name === "autostart") return savePatch({ ui: { autostart: !u.autostart } }).then(renderPage);
    if (name === "fullscreen")
      return savePatch({ ui: { fullscreen_avoid: u.fullscreen_avoid === false } }).then(renderPage);
    if (name === "hover-close")
      return savePatch({ ui: { hover_close_ms: Number(d.val) || 1500 } }).then(renderPage).then(() => toast(savedMsg()));
    if (name === "hover-sens") {
      const map = {
        quick: { hover_expand_ms: 80, hover_switch_ms: 40 },
        normal: { hover_expand_ms: 180, hover_switch_ms: 70 },
        calm: { hover_expand_ms: 320, hover_switch_ms: 110 },
      };
      return savePatch({ ui: map[d.val] || map.normal }).then(renderPage);
    }
    if (name === "privacy") {
      await savePatch({ privacy: c.privacy === false });
      I.invoke("refresh_module", { id: "quota" }).catch(() => {});
      return renderPage();
    }
    if (name === "font") {
      await savePatch({ appearance: { ...a, font: d.val } });
      if (I.appearance) I.appearance.apply();
      return renderPage();
    }
    if (name === "font-custom") {
      const name2 = readVal("fontCustom");
      if (!name2) return toast(isEn() ? "Type a font name first" : "先填一个字体名");
      await savePatch({ appearance: { ...a, font: name2 } });
      if (I.appearance) I.appearance.apply();
      return renderPage();
    }
    if (name === "font-size") {
      await savePatch({ appearance: { ...a, font_size: Number(d.val) || 14 } });
      if (I.appearance) I.appearance.apply();
      return renderPage();
    }
    if (name === "scale") {
      await savePatch({ appearance: { ...a, scale: Number(d.val) || 1 } });
      if (I.appearance) I.appearance.apply();
      return renderPage();
    }
    if (name === "radius") {
      await savePatch({ appearance: { ...a, radius: d.val === "square" ? "square" : "round" } });
      if (I.appearance) I.appearance.apply();
      return renderPage();
    }
    if (name === "dock") {
      await I.invoke("set_dock", { edge: d.val });
      await I.cfg.load();
      I.theme.apply();
      if (I.appearance) I.appearance.apply();
      return renderPage();
    }
    if (name === "recenter") {
      await I.invoke("recenter_atoll");
      await I.cfg.load();
      I.theme.apply();
      return renderPage().then(() => toast(savedMsg()));
    }
    if (name === "bar-move") {
      const side = d.side === "right" ? "right" : "left";
      const list = (barCfg()[side] || []).slice();
      const i = list.indexOf(d.id);
      const j = i + (Number(d.dir) || 0);
      if (i < 0 || j < 0 || j >= list.length) return;
      [list[i], list[j]] = [list[j], list[i]];
      await savePatch({ bar: { ...barCfg(), [side]: list } });
      return renderPage();
    }
    if (name === "bar-rm") {
      const side = d.side === "right" ? "right" : "left";
      const list = (barCfg()[side] || []).filter((x) => x !== d.id);
      await savePatch({ bar: { ...barCfg(), [side]: list } });
      return renderPage();
    }
    if (name === "bar-add") {
      const side = d.side === "right" ? "right" : "left";
      const other = side === "left" ? "right" : "left";
      const nextBar = {
        left: (barCfg().left || []).filter((x) => x !== d.id),
        right: (barCfg().right || []).filter((x) => x !== d.id),
      };
      nextBar[side] = nextBar[side].concat([d.id]);
      void other;
      await savePatch({ bar: nextBar });
      return renderPage();
    }
    if (name === "module") {
      const on = !isEnabled(d.id);
      await savePatch({ modules: { ...(c.modules || {}), [d.id]: on } });
      try {
        catalog = (await I.invoke("module_catalog")) || catalog;
      } catch (_) {}
      return renderPage();
    }
    if (name === "place-search") {
      const qq = readVal("wxPlaceInput");
      if (!qq) return toast(isEn() ? "Type a city name" : "先填城市名");
      searchState = { q: qq, items: [], busy: true, err: "" };
      renderPage();
      try {
        const arr = await I.invoke("qweather_search", { q: qq });
        searchState = { q: qq, items: Array.isArray(arr) ? arr : [], busy: false, err: "" };
        if (!searchState.items.length) searchState.err = t("set.place.none");
      } catch (e) {
        searchState = { q: qq, items: [], busy: false, err: String(e && e.message ? e.message : e) };
      }
      return renderPage();
    }
    if (name === "place-pick") {
      const it = searchState.items[Number(d.i)];
      if (!it) return;
      await savePatch({ weather: { place: it.name || it.label || "", lat: Number(it.lat), lon: Number(it.lon) } });
      searchState = { q: "", items: [], busy: false, err: "" };
      I.invoke("refresh_module", { id: "weather" }).catch(() => {});
      return renderPage().then(() => toast(isEn() ? `Location: ${it.name || it.label}` : `地点改成 ${it.name || it.label}`));
    }
    if (name === "latlon-save") {
      const lat = parseFloat(readVal("wxLatInput"));
      const lon = parseFloat(readVal("wxLonInput"));
      if (!Number.isFinite(lat) || lat < -90 || lat > 90) return toast(isEn() ? "Latitude must be -90..90" : "纬度要在 -90 到 90 之间");
      if (!Number.isFinite(lon) || lon < -180 || lon > 180) return toast(isEn() ? "Longitude must be -180..180" : "经度要在 -180 到 180 之间");
      await savePatch({ weather: { lat, lon } });
      I.invoke("refresh_module", { id: "weather" }).catch(() => {});
      return renderPage().then(() => toast(savedMsg()));
    }
    if (name === "wx-source") {
      await savePatch({ weather: { source: d.val === "open-meteo" ? "open-meteo" : "qweather" } });
      I.invoke("refresh_module", { id: "weather" }).catch(() => {});
      return renderPage();
    }
    if (name === "qw-enabled") {
      await savePatch({ weather: { qweather: { ...q, enabled: q.enabled === false } } });
      I.invoke("refresh_module", { id: "weather" }).catch(() => {});
      return renderPage();
    }
    if (name === "qw-test") {
      testState = { busy: true, ok: null, text: "" };
      renderPage();
      try {
        const r = await I.invoke("qweather_test");
        const parts = [r.summary || "OK"];
        if (r.warns) parts.push(isEn() ? `${r.warns} alert(s)` : `预警 ${r.warns} 条`);
        if (r.aqi && r.aqi.aqi != null) parts.push(`AQI ${r.aqi.aqi} ${r.aqi.category || ""}`.trim());
        testState = { busy: false, ok: true, text: parts.join(" · ") };
      } catch (e) {
        testState = { busy: false, ok: false, text: String(e && e.message ? e.message : e) };
      }
      await loadWxQuota();
      return renderPage();
    }
    if (name === "wx-refresh") {
      try {
        const msg = await I.invoke("weather_refresh");
        await loadWxQuota();
        await renderPage();
        return toast(String(msg || (isEn() ? "Weather refresh requested" : "已让天气模块刷新")));
      } catch (e) {
        return toast(String(e && e.message ? e.message : e));
      }
    }
    if (name === "hotkeys-save") {
      const clipKey = readVal("clipHotkey");
      const searchKey = readVal("searchHotkey");
      const stashKey = readVal("stashHotkey");
      if (!validHotkey(clipKey)) return toast(`${isEn() ? "Bad screenshot hotkey: " : "截图热键写法不对："}${clipKey || "(空)"}`);
      if (!validHotkey(searchKey)) return toast(`${isEn() ? "Bad search hotkey: " : "搜索热键写法不对："}${searchKey || "(空)"}`);
      if (!validHotkey(stashKey)) return toast(`${isEn() ? "Bad clipboard hotkey: " : "中转站浮层热键写法不对："}${stashKey || "(空)"}`);
      await savePatch({
        clip: { ...clips(), hotkey: clipKey },
        search: { ...searchs(), hotkey: searchKey },
        stash: { ...DEF_STASH, ...stashc(), hotkey: stashKey },
      });
      toast(isEn() ? "Hotkeys re-registered" : "热键已重新注册");
      return renderPage();
    }
    if (name === "stash-auto") {
      await savePatch({ stash: { ...DEF_STASH, ...stashc(), auto_capture: d.val === "1" } });
      return renderPage();
    }
    if (name === "stash-save") {
      const mi = parseInt(readVal("stashMaxItems"), 10);
      const md = parseInt(readVal("stashMaxDays"), 10);
      const max_items = Number.isFinite(mi) ? Math.min(2000, Math.max(10, mi)) : 200;
      const max_days = Number.isFinite(md) ? Math.min(365, Math.max(1, md)) : 30;
      const bl = String(readVal("stashBlacklist") || "")
        .split(/[\n,;，；]+/)
        .map((s) => s.trim().replace(/\.exe$/i, ""))
        .filter(Boolean);
      await savePatch({ stash: { ...DEF_STASH, ...stashc(), max_items, max_days, blacklist: bl } });
      toast(isEn() ? "Clipboard policy saved" : "中转站策略已保存");
      return renderPage();
    }
    if (name === "tr-route") {
      await savePatch({ clip: { ...clips(), route: d.val === "zen" ? "zen" : "magpie" } });
      return renderPage();
    }
    if (name === "tr-to") {
      await savePatch({ clip: { ...clips(), to: d.val === "en" ? "English" : "中文" } });
      return renderPage();
    }
    if (name === "gw-base-save") {
      const base = readVal("gwBase");
      if (!/^https?:\/\/.+/i.test(base)) return toast(isEn() ? "Gateway URL must start with http:// or https://" : "网关地址要以 http:// 或 https:// 开头");
      await savePatch({ clip: { ...clips(), gw_base: base } });
      toast(isEn() ? "Gateway URL saved" : "网关地址已保存");
      return renderPage();
    }
    if (name === "update-check") {
      updateState = { busy: true, text: "正在检查更新…", ok: null, res: null };
      renderPage();
      try {
        const r = await I.invoke("update_check", { url: readVal("updUrl") });
        updateState = {
          busy: false,
          ok: true,
          res: r,
          text: r.has_update
            ? `发现新版本 v${r.latest}（当前 v${r.current}），可点「一键更新」`
            : `已是最新版本 v${r.current}（清单版本 v${r.latest}）`,
        };
      } catch (e) {
        updateState = { busy: false, ok: false, res: null, text: String(e && e.message ? e.message : e) };
      }
      return renderPage();
    }
    if (name === "update-apply") {
      if (!(updateState.res && updateState.res.has_update)) return toast("先点「检查更新」");
      updateState = { ...updateState, busy: true, text: "正在下载并校验安装包…" };
      renderPage();
      try {
        const msg = await I.invoke("update_apply", { url: readVal("updUrl") });
        updateState = { busy: false, ok: true, text: String(msg || "已开始更新"), res: updateState.res };
        toast(String(msg || "已开始更新"));
      } catch (e) {
        updateState = {
          busy: false,
          ok: false,
          res: updateState.res,
          text: String(e && e.message ? e.message : e),
        };
      }
      return renderPage();
    }
    if (name === "onboarding-open") {
      try {
        await I.invoke("onboarding_open");
      } catch (e) {
        toast(`打开引导失败：${e}`);
      }
      return;
    }
    if (name === "zen-key-save") {
      const key = readVal("zenKey");
      if (!key) return toast(isEn() ? "Empty — key unchanged" : "没填 key（不改）");
      await savePatch({ clip: { ...clips(), zen_key: key } });
      toast(isEn() ? "Zen key saved" : "Zen Key 已保存");
      return renderPage();
    }

    /* ── Agent 接入管理 ── */
    if (name === "agent-hooks-refresh") {
      await loadAgentHooks();
      return renderPage();
    }
    if (name === "agent-inline-approval") {
      const a = agentsCfg();
      await savePatch({ agents: { ...a, inline_approval: !a.inline_approval } });
      I.invoke("refresh_module", { id: "agents" }).catch(() => {});
      toast(!a.inline_approval ? "已开启岛内直接审批" : "已关闭岛内直接审批（回退终端确认）");
      return renderPage();
    }
    if (name === "agent-sound-notify") {
      const a = agentsCfg();
      await savePatch({ agents: { ...a, sound_notify: !a.sound_notify } });
      I.invoke("refresh_module", { id: "agents" }).catch(() => {});
      toast(!a.sound_notify ? "已开启柔和提示音" : "已关闭提示音");
      return renderPage();
    }
    if (name === "agent-hook-install") {
      const msg = await I.invoke("agent_hook_install", { id: d.id });
      toast(String(msg || "接入成功"));
      await loadAgentHooks();
      return renderPage();
    }
    if (name === "agent-hook-uninstall") {
      const msg = await I.invoke("agent_hook_uninstall", { id: d.id });
      toast(String(msg || "已卸载"));
      await loadAgentHooks();
      return renderPage();
    }
    if (name === "agent-hook-test") {
      const msg = await I.invoke("agent_hook_test", { app: d.app || "Claude Code" });
      toast(String(msg || "已发送测试信号"));
      return;
    }
    if (name === "agent-copy-prompt") {
      const prompt = await I.invoke("agent_integration_prompt");
      try {
        await I.invoke("clip_set_text", { text: String(prompt || "") });
      } catch (_) {
        if (navigator.clipboard) await navigator.clipboard.writeText(String(prompt || ""));
      }
      toast("已复制标准接入提示词，直接发给你的 Agent 即可");
      return;
    }
    if (name === "agent-adapter-toggle") {
      agentAdapters.formOpen = !agentAdapters.formOpen;
      agentAdapters.advOpen = false;
      agentAdapters.testMsg = "";
      if (agentAdapters.formOpen) {
        try {
          agentAdapters.running = (await I.invoke("agent_running_apps")) || [];
        } catch (_) {}
      }
      return renderPage();
    }
    if (name === "agent-adapter-adv") {
      agentAdapters.form = {
        app: readVal("agApp") || agentAdapters.form.app,
        process: readVal("agProc") || agentAdapters.form.process,
        busy: readVal("agBusy") || agentAdapters.form.busy,
        wait: readVal("agWait") || agentAdapters.form.wait,
        watch: readVal("agWatch") || agentAdapters.form.watch,
      };
      agentAdapters.advOpen = !agentAdapters.advOpen;
      return renderPage();
    }
    if (name === "goto-agents-page") {
      page = "agents";
      await loadAgentHooks();
      return render();
    }
    if (name === "agent-add-discovered") {
      const msg = await I.invoke("agent_add_discovered", { id: d.id });
      toast(String(msg || "已添加"));
      await loadAgentHooks();
      await loadQuotaProviders();
      return renderPage();
    }
    if (name === "agent-managed-remove") {
      const msg = await I.invoke("agent_remove", { id: d.id || "", app: d.app || "" });
      toast(String(msg || "已移除"));
      await loadAgentHooks();
      await loadQuotaProviders();
      return renderPage();
    }
    if (name === "agent-managed-edit") {
      const found = (agentHooks.added || []).find((x) => x.app === d.app && x.spec);
      if (found && found.spec) {
        const sp = found.spec;
        agentAdapters.form = {
          app: sp.app || "",
          process: sp.process || "",
          busy: ((sp.uia && sp.uia.busy_buttons) || []).join(","),
          wait: ((sp.uia && sp.uia.wait_buttons) || []).join(","),
          watch: ((sp.watch && sp.watch.paths) || []).join(","),
        };
        agentAdapters.formOpen = true;
        agentAdapters.advOpen = true;
        agentAdapters.testMsg = "";
        return renderPage();
      }
      return;
    }
    if (name === "agent-managed-test") {
      if (d.kind === "adapter") {
        const found = (agentHooks.added || []).find((x) => x.app === d.app && x.spec);
        if (found && found.spec) {
          const res = await I.invoke("agent_adapter_test", { spec: found.spec });
          toast(`${d.app}：${res}`);
          return;
        }
      }
      const msg = await I.invoke("agent_hook_test", { app: d.app || "Claude Code" });
      toast(String(msg || "已发送测试信号"));
      return;
    }
    if (name === "agent-adapter-test-form") {
      const spec = buildAdapterSpecFromForm();
      agentAdapters.form = {
        app: readVal("agApp") || agentAdapters.form.app,
        process: readVal("agProc") || agentAdapters.form.process,
        busy: readVal("agBusy") || agentAdapters.form.busy,
        wait: readVal("agWait") || agentAdapters.form.wait,
        watch: readVal("agWatch") || agentAdapters.form.watch,
      };
      agentAdapters.testMsg = String(await I.invoke("agent_adapter_test", { spec }));
      return renderPage();
    }
    if (name === "agent-adapter-save") {
      const spec = buildAdapterSpecFromForm();
      const msg = await I.invoke("agent_adapter_save", { spec });
      toast(String(msg || "已保存"));
      agentAdapters.formOpen = false;
      agentAdapters.advOpen = false;
      agentAdapters.testMsg = "";
      agentAdapters.form = {
        app: "",
        process: "",
        busy: "停止,停止生成,停止回答,Stop,取消生成",
        wait: "继续生成,确认,允许",
        watch: "",
      };
      await loadAgentHooks();
      return renderPage();
    }

    /* ── 额度接入：API Key 保存 / 清除、账号连接 / 完成连接 / 断开 ── */
    if (name === "quota-key-save") {
      const key = readVal(`qk-${d.provider}`);
      if (!key) return toast(t("set.quota.key_empty"));
      await I.invoke("quota_set_key", { provider: d.provider, key });
      toast(t("set.quota.key_saved"));
      return quotaSync();
    }
    if (name === "quota-key-clear") {
      await I.invoke("quota_set_key", { provider: d.provider, key: "" });
      toast(t("set.quota.key_cleared"));
      return quotaSync();
    }
    if (name === "quota-connect") {
      await I.invoke("quota_connect", { app: d.app });
      toast(t("set.quota.opened"));
      return quotaSync();
    }
    if (name === "quota-finish") {
      await I.invoke("quota_finish_connect", { app: d.app });
      toast(t("set.quota.connected_done"));
      return quotaSync();
    }
    if (name === "quota-disconnect") {
      await I.invoke("quota_disconnect", { provider: d.provider });
      toast(t("set.quota.disconnected"));
      return quotaSync();
    }
  }

  /** 输入框 / 下拉：change 时落盘（文本输入回车触发 change，失焦也触发） */
  async function changed(key, val, el) {
    const c = cfg();
    const w = wx();
    const q = qw();
    if (key === "font-custom") {
      // 留空不覆盖；有值才当自定义字体应用
      if (!String(val || "").trim()) return;
      return act("font-custom");
    }
    if (key === "place-input") {
      searchState.q = String(val || "");
      return;
    }
    if (key === "lat-input" || key === "lon-input") return;
    if (key === "qw-dev" || key === "qw-kid" || key === "qw-sub" || key === "qw-host") {
      const field =
        key === "qw-dev" ? "developer_id" : key === "qw-kid" ? "kid" : key === "qw-sub" ? "sub" : "host";
      await savePatch({ weather: { qweather: { ...q, [field]: String(val || "").trim() } } });
      I.invoke("refresh_module", { id: "weather" }).catch(() => {});
      return toast(savedMsg());
    }
    if (key === "gw-model") {
      await savePatch({ clip: { ...clips(), gw_model: String(val || "") } });
      return;
    }
    if (key === "update-url") {
      const u = String(val || "").trim();
      if (u && !/^https?:\/\/.+/i.test(u)) return toast("更新源要以 http:// 或 https:// 开头");
      await savePatch({ updates: { ...(cfg().updates || {}), manifest_url: u } });
      updateState.res = null;
      updateState.text = "";
      return toast(savedMsg());
    }
    if (key === "ag-pick") {
      const proc = String(val || "").trim();
      if (proc) {
        const hit = (agentAdapters.running || []).find((r) => r.process === proc);
        const niceName = proc.charAt(0).toUpperCase() + proc.slice(1);
        agentAdapters.form.process = proc;
        if (!readVal("agApp")) agentAdapters.form.app = (hit && hit.title && hit.title.length <= 14 ? hit.title : niceName);
        renderPage();
      }
      return;
    }
    if (key === "zen-model") {
      await savePatch({ clip: { ...clips(), zen_model: String(val || "").trim() } });
      return;
    }
    void w;
    void c;
  }

  /* ── 启动 ─────────────────────────────────────────────── */
  async function reloadState() {
    await I.cfg.load();
    I.theme.apply();
    if (I.i18n) I.i18n.refresh();
    if (I.appearance) I.appearance.apply();
    try {
      catalog = (await I.invoke("module_catalog")) || [];
    } catch (e) {
      I.log(`设置窗读模块目录失败：${e}`);
    }
  }

  async function boot() {
    try {
      const qp = new URLSearchParams(location.search).get("page");
      if (qp && PAGES.some((p) => p.id === qp)) page = qp;
    } catch (_) {}
    await I.cfg.load();
    I.theme.apply();
    if (I.i18n) {
      I.i18n.refresh();
      I.i18n.apply(root);
    }
    if (I.appearance) I.appearance.apply();

    try {
      cfgPath = (await I.invoke("config_path")) || "";
    } catch (_) {
      cfgPath = "";
    }
    try {
      keyStatus = (await I.invoke("qweather_key_status")) || keyStatus;
    } catch (_) {}
    await loadWxQuota();
    await loadAgentHooks();
    await loadQuotaProviders();
    try {
      catalog = (await I.invoke("module_catalog")) || [];
    } catch (_) {}
    try {
      trRoutes = (await I.invoke("tr_routes")) || trRoutes;
    } catch (_) {}

    render();

    if (I.listen) {
      I.listen("atoll://prefs-goto", async (ev) => {
        const target = String((ev && ev.payload) || "").trim();
        if (target && PAGES.some((p) => p.id === target)) {
          page = target;
          if (page === "agents") await loadAgentHooks();
          if (page === "quota") await loadQuotaProviders();
          if (page === "weather") await loadWxQuota();
          render();
        }
      });
      I.listen("atoll://cfg-changed", async () => {
        if (Date.now() - lastSaveAt < 250) return;
        await reloadState();
        if (I.i18n) {
          I.i18n.apply(document);
        }
        render();
      });
    }

    document.addEventListener("click", async (e) => {
      const nb = e.target.closest("[data-nav]");
      if (nb) {
        page = nb.dataset.nav;
        renderNav();
        renderPage();
        if (page === "weather") loadWxQuota().then(renderPage);
        if (page === "agents") loadAgentHooks().then(renderPage);
        if (page === "quota") loadQuotaProviders().then(renderPage);
        return;
      }
      const btn = e.target.closest("[data-act]");
      if (!btn || btn.disabled) return;
      e.preventDefault();
      try {
        await act(btn.dataset.act, btn.dataset);
      } catch (err) {
        I.log(`设置项 ${btn.dataset.act} 失败：${err && err.message ? err.message : err}`);
        toast(`${isEn() ? "Failed: " : "没改成："}${err && err.message ? err.message : err}`);
      }
    });

    document.addEventListener("change", async (e) => {
      const el = e.target.closest("[data-change]");
      if (!el) return;
      try {
        await changed(el.dataset.change, el.value, el);
      } catch (err) {
        I.log(`设置项 ${el.dataset.change} 失败：${err && err.message ? err.message : err}`);
        toast(`${isEn() ? "Failed: " : "没改成："}${err && err.message ? err.message : err}`);
      }
    });

    I.el("pwClose").addEventListener("click", () => {
      I.invoke("prefs_close").catch(() => {});
    });

    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && !(e.target && /INPUT|TEXTAREA|SELECT/.test(e.target.tagName))) {
        I.invoke("prefs_close").catch(() => {});
      }
    });
  }

  boot();
})(window.Atoll);