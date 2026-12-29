/* 设置窗 · 控制层（导航 / 搜索 / 动作派发 / 事件绑定 / 启动） */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;
  const R = B.refs;

  const cfg = f.cfg, ui = f.ui, ap = f.ap, wx = f.wx, qw = f.qw,
    clips = f.clips, searchs = f.searchs, stashc = f.stashc, barCfg = f.barCfg,
    agentsCfg = f.agentsCfg, t = f.t, esc = f.esc, toast = f.toast, savedMsg = f.savedMsg,
    isEn = f.isEn, readVal = f.readVal, validHotkey = f.validHotkey, savePatch = f.savePatch,
    loadWxQuota = f.loadWxQuota, loadQuotaProviders = f.loadQuotaProviders, loadAgentHooks = f.loadAgentHooks;
  const DEF_STASH = B.DEF_STASH;
  const RND = f.renderers;

  const RENDERERS = {
    general: "pageGeneral",
    appearance: "pageAppearance",
    dock: "pageDock",
    modules: "pageModules",
    assistant: "pageAssistant",
    agents: "pageAgents",
    quota: "pageQuota",
    weather: "pageWeather",
    calendar: "pageCalendar",
    clipboard: "pageClipboard",
    search: "pageSearch",
    clip: "pageClip",
    hotkeys: "pageHotkeys",
    network: "pageNetwork",
    data: "pageData",
    about: "pageAbout",
  };
  /* 这些页不显示「恢复本页默认值」 */
  const NO_DEFAULTS = new Set(["modules", "data", "about"]);

  /* ── 导航 ───────────────────────────────────────────────────── */
  function visibleGroups() {
    const q = S.searchQuery;
    const hitPages = new Set(f.searchSettings(q).map((h) => h.page));
    return B.NAV_GROUPS.map((g) => ({
      ...g,
      pages: g.pages.filter((p) => {
        if (!f.pageVisible(p.id)) return false;
        if (!q) return true;
        if (hitPages.has(p.id)) return true;
        return t(p.key).toLowerCase().includes(q.toLowerCase());
      }),
    })).filter((g) => g.pages.length);
  }

  function renderNav() {
    const groups = visibleGroups();
    const html = groups
      .map((g) => {
        const pages = g.pages
          .map((p) => {
            const ico = (I.icons && I.icons[p.icon]) || "";
            const on = p.id === S.page;
            return `<button type="button" data-nav="${p.id}" class="${on ? "on" : ""}"${on ? ' aria-current="page"' : ""}><span class="n-ico" aria-hidden="true">${ico}</span><span>${esc(t(p.key))}</span></button>`;
          })
          .join("");
        return `<div class="pw-nav-group"><div class="pw-nav-group-title">${esc(t(g.key))}</div>${pages}</div>`;
      })
      .join("");
    const upd = S.updateState.res || {};
    const dotCls = upd.has_update ? "on" : "";
    const footer = `<button type="button" class="pw-nav-foot" data-act="goto-page" data-id="network" title="${esc(t("set.about.goto_network"))}">
      <span class="pw-ver">${esc(S.appVersion ? "v" + S.appVersion : "—")}</span>
      <span class="pw-dot ${dotCls}" aria-hidden="true"></span>
    </button>`;
    const prevNavTop = R.nav.scrollTop || 0;
    const prevGroups = R.nav.querySelector && R.nav.querySelector(".pw-nav-groups");
    const prevGroupsTop = prevGroups ? prevGroups.scrollTop || 0 : 0;
    R.nav.innerHTML = `<div class="pw-nav-groups">${String(html)}</div>${String(footer)}`;
    R.nav.scrollTop = prevNavTop;
    const nextGroups = R.nav.querySelector && R.nav.querySelector(".pw-nav-groups");
    if (nextGroups) nextGroups.scrollTop = prevGroupsTop;
  }

  /* ── 页面 ───────────────────────────────────────────────────── */
  function defaultsFooter() {
    if (NO_DEFAULTS.has(S.page)) return "";
    return `<div class="pw-page-defaults">
      <button class="chip plain" data-act="page-defaults" data-page="${esc(S.page)}">${esc(t("btn.page_defaults"))}</button>
    </div>`;
  }

  function emptyStateHtml(q) {
    const hot = [
      { id: "quota", label: t("g.quota") },
      { id: "hotkeys", label: t("g.hotkeys") },
      { id: "network", label: t("g.network") },
    ];
    return `<div class="set-empty-state">
      <div class="set-empty-title">${esc(t("set.search.empty").replace("{q}", q))}</div>
      <div class="set-sub">${esc(t("set.search.hot"))}</div>
      <div class="chips">${hot
        .map((h) => `<button class="chip" data-act="goto-page" data-id="${h.id}">${esc(h.label)}</button>`)
        .join("")}</div>
    </div>`;
  }

  /** 搜索过滤：未命中行隐藏，命中行高亮；DOM 不可用时静默跳过 */
  function applySearch() {
    const q = S.searchQuery;
    if (!R.root || !R.root.querySelectorAll) return;
    R.root.querySelectorAll(".set-row, .set-ctl-row").forEach((el) => {
      if (!el.dataset || el.dataset.setKey == null) return;
      const ok = f.rowMatches(el.dataset, q);
      el.classList.toggle("hidden-row", !ok);
      el.classList.toggle("set-hit", ok && !!q);
    });
    if (q) {
      const anyVisible = [...R.root.querySelectorAll(".set-row, .set-ctl-row")].some(
        (el) => el.dataset && el.dataset.setKey != null && !el.classList.contains("hidden-row")
      );
      let box = R.root.querySelector(".set-empty-state");
      if (!anyVisible) {
        if (!box) {
          box = document.createElement("div");
          R.root.appendChild(box);
        }
        box.outerHTML = emptyStateHtml(q);
      } else if (box) {
        box.remove();
      }
    }
  }

  let lastPage = null;

  function renderPage() {
    if (B.agentActs) B.agentActs.stopAllDiagPolls();
    S.searchIndex = [];
    const samePage = lastPage === S.page;
    const prevTop = samePage ? R.root.scrollTop || 0 : 0;
    lastPage = S.page;
    const name = RENDERERS[S.page] || "pageGeneral";
    const html = RND[name] ? RND[name]() : RND.pageGeneral();
    R.root.innerHTML = html + defaultsFooter();
    R.root.scrollTop = prevTop;
    if (B.agentActs) B.agentActs.restartOpenDiagPolls();
    applySearch();
  }

  function render() {
    renderNav();
    renderPage();
  }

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

    /* 危险动作：两步确认，首点只记录 */
    if (f.isDangerous(name) && !f.confirmGate(name)) {
      return toast(t("msg.confirm_again"));
    }

    if (name === "theme") {
      S.lastSaveAt = Date.now();
      I.theme.set(d.val === "auto" ? null : d.val);
      S.lastSaveAt = Date.now();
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
      renderPage();
      toast(savedMsg());
      return;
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
      const nextBar = {
        left: (barCfg().left || []).filter((x) => x !== d.id),
        right: (barCfg().right || []).filter((x) => x !== d.id),
      };
      nextBar[side] = nextBar[side].concat([d.id]);
      await savePatch({ bar: nextBar });
      return renderPage();
    }
    if (name === "module") {
      const on = !f.isEnabled(d.id);
      await savePatch({ modules: { ...(c.modules || {}), [d.id]: on } });
      try {
        S.catalog = (await I.invoke("module_catalog")) || S.catalog;
      } catch (_) {}
      return render();
    }
    if (name === "place-search") {
      const qq = readVal("wxPlaceInput");
      if (!qq) return toast(isEn() ? "Type a city name" : "先填城市名");
      S.searchState = { q: qq, items: [], busy: true, err: "" };
      renderPage();
      try {
        const arr = await I.invoke("qweather_search", { q: qq });
        S.searchState = { q: qq, items: Array.isArray(arr) ? arr : [], busy: false, err: "" };
        if (!S.searchState.items.length) S.searchState.err = t("set.place.none");
      } catch (e) {
        S.searchState = { q: qq, items: [], busy: false, err: String(e && e.message ? e.message : e) };
      }
      return renderPage();
    }
    if (name === "place-pick") {
      const it = S.searchState.items[Number(d.i)];
      if (!it) return;
      await savePatch({ weather: { place: it.name || it.label || "", lat: Number(it.lat), lon: Number(it.lon) } });
      S.searchState = { q: "", items: [], busy: false, err: "" };
      I.invoke("refresh_module", { id: "weather" }).catch(() => {});
      renderPage();
      toast(isEn() ? `Location: ${it.name || it.label}` : `地点改成 ${it.name || it.label}`);
      return;
    }
    if (name === "latlon-save") {
      const lat = parseFloat(readVal("wxLatInput"));
      const lon = parseFloat(readVal("wxLonInput"));
      if (!Number.isFinite(lat) || lat < -90 || lat > 90) return toast(isEn() ? "Latitude must be -90..90" : "纬度要在 -90 到 90 之间");
      if (!Number.isFinite(lon) || lon < -180 || lon > 180) return toast(isEn() ? "Longitude must be -180..180" : "经度要在 -180 到 180 之间");
      await savePatch({ weather: { lat, lon } });
      I.invoke("refresh_module", { id: "weather" }).catch(() => {});
      renderPage();
      toast(savedMsg());
      return;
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
      S.testState = { busy: true, ok: null, text: "" };
      renderPage();
      try {
        const r = await I.invoke("qweather_test");
        const parts = [r.summary || "OK"];
        if (r.warns) parts.push(isEn() ? `${r.warns} alert(s)` : `预警 ${r.warns} 条`);
        if (r.aqi && r.aqi.aqi != null) parts.push(`AQI ${r.aqi.aqi} ${r.aqi.category || ""}`.trim());
        S.testState = { busy: false, ok: true, text: parts.join(" · ") };
      } catch (e) {
        S.testState = { busy: false, ok: false, text: String(e && e.message ? e.message : e) };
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
      const v = ["off", "compat", "zen", "magpie"].includes(d.val) ? d.val : "off";
      await savePatch({ clip: { ...clips(), route: v } });
      return renderPage();
    }
    if (name === "compat-key-save") {
      const key = readVal("clipApiKey");
      if (!key) return toast(isEn() ? "Empty — key unchanged" : "没填 key（不改）");
      await savePatch({ clip: { ...clips(), api_key: key } });
      toast(isEn() ? "API key saved" : "API Key 已保存");
      return renderPage();
    }
    if (name === "tr-to") {
      await savePatch({ clip: { ...clips(), to: d.val === "en" ? "English" : "中文" } });
      return renderPage();
    }
    if (name === "gw-base-save") {
      const base = readVal("gwBase").trim();
      if (base && !/^https?:\/\/.+/i.test(base)) return toast(isEn() ? "Gateway URL must start with http:// or https://" : "网关地址要以 http:// 或 https:// 开头");
      await savePatch({ clip: { ...clips(), gw_base: base } });
      toast(isEn() ? "Gateway URL saved" : "网关地址已保存");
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

    /* ── 新增动作（常规 /  dock / 模块 / 日历 / 剪贴板 / 搜索 / 截图 / 网络 / 数据 / 热键）── */
    if (B.extraActs && (await B.extraActs.try(name, d, ctx()))) return;

    /* ── Agent 接入管理 / 实时探测仪 / UIA 差分动作（agents-actions.js）── */
    if (B.agentActs && (await B.agentActs.try(name, d, { toast, agentsCfg, savePatch, loadAgentHooks, loadQuotaProviders, render, renderPage })))
      return;

    /* ── 额度 / 网络动作（quota-actions.js）── */
    if (B.quotaActs && (await B.quotaActs.try(name, d, { toast, t, isEn, readVal, savePatch, renderPage, quotaSync, agentsCfg, cfg }))) return;
  }

  function ctx() {
    return {
      toast, t, isEn, readVal, savePatch, render, renderPage, renderNav, cfg,
      ui, wx, clips, searchs, stashc, agentsCfg, loadAgentHooks, loadQuotaProviders,
    };
  }

  /** 输入框 / 下拉：change 时落盘 */
  async function changed(key, val, el) {
    const c = cfg();
    const q = qw();
    if (key === "font-custom") {
      if (!String(val || "").trim()) return;
      return act("font-custom");
    }
    if (key === "place-input") {
      S.searchState.q = String(val || "");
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
    if (key === "zen-model") {
      await savePatch({ clip: { ...clips(), zen_model: String(val || "").trim() } });
      return;
    }
    if (B.extraChanged && (await B.extraChanged.try(key, val, el, ctx()))) return;
    if (key === "ag-pick") {
      const proc = String(val || "").trim();
      if (proc) {
        const hit = (S.agentAdapters.running || []).find((r) => r.process === proc);
        const niceName = proc.charAt(0).toUpperCase() + proc.slice(1);
        S.agentAdapters.form.process = proc;
        if (!readVal("agApp")) S.agentAdapters.form.app = (hit && hit.title && hit.title.length <= 14 ? hit.title : niceName);
        renderPage();
      }
      return;
    }
    if (key === "proxy-url") {
      const u = String(val || "").trim();
      if (u && !/^(https?|socks5?):\/\/.+/i.test(u)) return toast(isEn() ? "Proxy must start with http:// or https://" : "代理地址需以 http:// 或 https:// 开头");
      await savePatch({ proxy_url: u });
      I.invoke("refresh_module", { id: "quota" }).catch(() => {});
      return toast(savedMsg());
    }
    if (key === "relay-base") {
      const u = String(val || "").trim();
      if (u && !/^https?:\/\/.+/i.test(u)) return toast(isEn() ? "Base URL must start with http:// or https://" : "中转站地址需以 http:// 或 https:// 开头");
      try {
        await I.invoke("quota_set_relay_base", { base: u });
      } catch (err) {
        return toast(String(err && err.message ? err.message : err));
      }
      await loadQuotaProviders();
      renderPage();
      return toast(savedMsg());
    }
    void c;
  }

  /* ── 启动 ─────────────────────────────────────────────── */
  async function reloadState() {
    await I.cfg.load();
    I.theme.apply();
    if (I.i18n) I.i18n.refresh();
    if (I.appearance) I.appearance.apply();
    try {
      S.catalog = (await I.invoke("module_catalog")) || [];
    } catch (e) {
      I.log(`设置窗读模块目录失败：${e}`);
    }
  }

  async function boot() {
    try {
      const qp = new URLSearchParams(location.search).get("page");
      if (qp && B.isKnownPage(qp)) S.page = qp;
    } catch (_) {}
    await I.cfg.load();
    I.theme.apply();
    if (I.i18n) {
      I.i18n.refresh();
      I.i18n.apply(R.root);
    }
    if (I.appearance) I.appearance.apply();

    try { S.cfgPath = (await I.invoke("config_path")) || ""; } catch (_) { S.cfgPath = ""; }
    try { S.appVersion = (await I.invoke("app_version")) || ""; } catch (_) { S.appVersion = ""; }
    try { S.hotkeys = (await I.invoke("hotkeys_status")) || S.hotkeys; } catch (_) {}
    try { S.keyStatus = (await I.invoke("qweather_key_status")) || S.keyStatus; } catch (_) {}
    await f.loadDataPaths();
    await f.loadMonitors();
    await loadWxQuota();
    await loadAgentHooks();
    await loadQuotaProviders();
    try { S.catalog = (await I.invoke("module_catalog")) || []; } catch (_) {}
    try { S.trRoutes = (await I.invoke("tr_routes")) || S.trRoutes; } catch (_) {}
    try { S.searchIndexStatus = (await I.invoke("search_index_status")) || null; } catch (_) {}

    /* 当前页被隐藏时回退常规 */
    if (!f.pageVisible(S.page)) S.page = "general";
    render();

    if (I.listen) {
      I.listen("atoll://prefs-goto", async (ev) => {
        const target = String((ev && ev.payload) || "").trim();
        if (target && B.isKnownPage(target)) {
          S.page = target;
          if (S.page === "agents") await loadAgentHooks();
          if (S.page === "quota") await loadQuotaProviders();
          if (S.page === "weather") await loadWxQuota();
          render();
        }
      }).catch(() => {});
      I.listen("atoll://cfg-changed", async () => {
        if (Date.now() - S.lastSaveAt < 250) return;
        await reloadState();
        if (I.i18n) I.i18n.apply(document);
        render();
      }).catch(() => {});
    }

    document.addEventListener("click", async (e) => {
      const nb = e.target.closest("[data-nav]");
      if (nb) {
        S.page = nb.dataset.nav;
        renderNav();
        renderPage();
        if (S.page === "weather") loadWxQuota().then(renderPage);
        if (S.page === "agents") loadAgentHooks().then(renderPage);
        if (S.page === "quota") loadQuotaProviders().then(renderPage);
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

    /* 搜索框：输入过滤 / Ctrl+F 聚焦 / Esc 清空 */
    const searchEl = R.search;
    if (searchEl) {
      searchEl.addEventListener("input", () => {
        S.searchQuery = searchEl.value || "";
        renderNav();
        applySearch();
      });
      searchEl.addEventListener("keydown", (e) => {
        if (e.key === "Escape") {
          searchEl.value = "";
          S.searchQuery = "";
          renderNav();
          applySearch();
        }
      });
      document.addEventListener("keydown", (e) => {
        if ((e.ctrlKey || e.metaKey) && String(e.key).toLowerCase() === "f") {
          e.preventDefault();
          searchEl.focus();
          searchEl.select();
        }
      });
    }

    /* 热键录制：全局 keydown 捕获 */
    document.addEventListener("keydown", async (e) => {
      if (!S.recording) return;
      if (e.target && /INPUT|TEXTAREA|SELECT/.test(e.target.tagName) && e.key !== "Escape") return;
      e.preventDefault();
      if (e.key === "Escape") {
        S.recording = null;
        return renderPage();
      }
      const combo = f.formatHotkeyEvent(e);
      if (!f.validHotkey(combo)) return;
      S.hotkeyDraft[S.recording] = combo;
      S.recording = null;
      await act("hotkeys-apply", {});
    });

    const closePrefs = () => {
      if (B.agentActs) B.agentActs.stopAllDiagPolls();
      I.invoke("prefs_close").catch(() => {});
    };
    document.addEventListener("visibilitychange", () => {
      if (document.hidden && B.agentActs) B.agentActs.stopAllDiagPolls();
    });
    window.addEventListener("beforeunload", () => {
      if (B.agentActs) B.agentActs.stopAllDiagPolls();
    });

    I.el("pwClose").addEventListener("click", closePrefs);

    window.addEventListener("keydown", (e) => {
      if (S.recording) return;
      if (e.key === "Escape" && !(e.target && /INPUT|TEXTAREA|SELECT/.test(e.target.tagName))) {
        closePrefs();
      }
    });
  }

  B.api = { render, renderPage, renderNav, act, changed, reloadState, boot };

  boot();
})(window.Atoll);
