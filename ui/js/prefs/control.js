/* 设置窗 · 控制层（导航 / 动作派发 / 事件绑定 / 启动） */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;
  const R = B.refs;

  const cfg = f.cfg, ui = f.ui, ap = f.ap, wx = f.wx, qw = f.qw,
    clips = f.clips, searchs = f.searchs, stashc = f.stashc, barCfg = f.barCfg,
    agentsCfg = f.agentsCfg, t = f.t, esc = f.esc, toast = f.toast, savedMsg = f.savedMsg,
    isEn = f.isEn, readVal = f.readVal, validHotkey = f.validHotkey, savePatch = f.savePatch,
    loadWxQuota = f.loadWxQuota, loadQuotaProviders = f.loadQuotaProviders, loadAgentHooks = f.loadAgentHooks,
    RND = f.renderers;
  const DEF_STASH = B.DEF_STASH;

  function renderNav() {
    R.nav.innerHTML = B.PAGES.map(
      (p) =>
        `<button data-nav="${p.id}" class="${p.id === S.page ? "on" : ""}"><span class="n-dot"></span><span>${esc(
          t(p.key)
        )}</span></button>`
    ).join("");
  }

  function renderPage() {
    const r = RND;
    let html = "";
    if (S.page === "general") html = r.pageGeneral();
    else if (S.page === "appearance") html = r.pageAppearance();
    else if (S.page === "dock") html = r.pageDock();
    else if (S.page === "modules") html = r.pageModules();
    else if (S.page === "weather") html = r.pageWeather();
    else if (S.page === "agents") html = r.pageAgents();
    else if (S.page === "quota") html = r.pageQuota();
    else if (S.page === "hotkeys") html = r.pageHotkeys();
    else html = r.pageAbout();
    R.root.innerHTML = html;
    R.root.scrollTop = 0;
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
      const on = !f.isEnabled(d.id);
      await savePatch({ modules: { ...(c.modules || {}), [d.id]: on } });
      try {
        S.catalog = (await I.invoke("module_catalog")) || S.catalog;
      } catch (_) {}
      return renderPage();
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
      S.updateState = { busy: true, text: "正在检查更新…", ok: null, res: null };
      renderPage();
      try {
        const r = await I.invoke("update_check", { url: readVal("updUrl") });
        S.updateState = {
          busy: false,
          ok: true,
          res: r,
          text: r.has_update
            ? `发现新版本 v${r.latest}（当前 v${r.current}），可点「一键更新」`
            : `已是最新版本 v${r.current}（清单版本 v${r.latest}）`,
        };
      } catch (e) {
        S.updateState = { busy: false, ok: false, res: null, text: String(e && e.message ? e.message : e) };
      }
      return renderPage();
    }
    if (name === "update-apply") {
      if (!(S.updateState.res && S.updateState.res.has_update)) return toast("先点「检查更新」");
      S.updateState = { ...S.updateState, busy: true, text: "正在下载并校验安装包…" };
      renderPage();
      try {
        const msg = await I.invoke("update_apply", { url: readVal("updUrl") });
        S.updateState = { busy: false, ok: true, text: String(msg || "已开始更新"), res: S.updateState.res };
        toast(String(msg || "已开始更新"));
      } catch (e) {
        S.updateState = {
          busy: false,
          ok: false,
          res: S.updateState.res,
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
      S.agentAdapters.formOpen = !S.agentAdapters.formOpen;
      S.agentAdapters.advOpen = false;
      S.agentAdapters.testMsg = "";
      if (S.agentAdapters.formOpen) {
        try {
          S.agentAdapters.running = (await I.invoke("agent_running_apps")) || [];
        } catch (_) {}
      }
      return renderPage();
    }
    if (name === "agent-adapter-adv") {
      S.agentAdapters.form = {
        app: readVal("agApp") || S.agentAdapters.form.app,
        process: readVal("agProc") || S.agentAdapters.form.process,
        busy: readVal("agBusy") || S.agentAdapters.form.busy,
        wait: readVal("agWait") || S.agentAdapters.form.wait,
        watch: readVal("agWatch") || S.agentAdapters.form.watch,
      };
      S.agentAdapters.advOpen = !S.agentAdapters.advOpen;
      return renderPage();
    }
    if (name === "goto-agents-page") {
      S.page = "agents";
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
      const found = (S.agentHooks.added || []).find((x) => x.app === d.app && x.spec);
      if (found && found.spec) {
        const sp = found.spec;
        S.agentAdapters.form = {
          app: sp.app || "",
          process: sp.process || "",
          busy: ((sp.uia && sp.uia.busy_buttons) || []).join(","),
          wait: ((sp.uia && sp.uia.wait_buttons) || []).join(","),
          watch: ((sp.watch && sp.watch.paths) || []).join(","),
        };
        S.agentAdapters.formOpen = true;
        S.agentAdapters.advOpen = true;
        S.agentAdapters.testMsg = "";
        return renderPage();
      }
      return;
    }
    if (name === "agent-managed-test") {
      if (d.kind === "adapter") {
        const found = (S.agentHooks.added || []).find((x) => x.app === d.app && x.spec);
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
      const spec = RND.buildAdapterSpecFromForm();
      S.agentAdapters.form = {
        app: readVal("agApp") || S.agentAdapters.form.app,
        process: readVal("agProc") || S.agentAdapters.form.process,
        busy: readVal("agBusy") || S.agentAdapters.form.busy,
        wait: readVal("agWait") || S.agentAdapters.form.wait,
        watch: readVal("agWatch") || S.agentAdapters.form.watch,
      };
      S.agentAdapters.testMsg = String(await I.invoke("agent_adapter_test", { spec }));
      return renderPage();
    }
    if (name === "agent-adapter-save") {
      const spec = RND.buildAdapterSpecFromForm();
      const msg = await I.invoke("agent_adapter_save", { spec });
      toast(String(msg || "已保存"));
      S.agentAdapters.formOpen = false;
      S.agentAdapters.advOpen = false;
      S.agentAdapters.testMsg = "";
      S.agentAdapters.form = {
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
    if (key === "update-url") {
      const u = String(val || "").trim();
      if (u && !/^https?:\/\/.+/i.test(u)) return toast("更新源要以 http:// 或 https:// 开头");
      await savePatch({ updates: { ...(cfg().updates || {}), manifest_url: u } });
      S.updateState.res = null;
      S.updateState.text = "";
      return toast(savedMsg());
    }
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
      S.catalog = (await I.invoke("module_catalog")) || [];
    } catch (e) {
      I.log(`设置窗读模块目录失败：${e}`);
    }
  }

  async function boot() {
    try {
      const qp = new URLSearchParams(location.search).get("page");
      if (qp && B.PAGES.some((p) => p.id === qp)) S.page = qp;
    } catch (_) {}
    await I.cfg.load();
    I.theme.apply();
    if (I.i18n) {
      I.i18n.refresh();
      I.i18n.apply(R.root);
    }
    if (I.appearance) I.appearance.apply();

    try {
      S.cfgPath = (await I.invoke("config_path")) || "";
    } catch (_) {
      S.cfgPath = "";
    }
    try {
      S.keyStatus = (await I.invoke("qweather_key_status")) || S.keyStatus;
    } catch (_) {}
    await loadWxQuota();
    await loadAgentHooks();
    await loadQuotaProviders();
    try {
      S.catalog = (await I.invoke("module_catalog")) || [];
    } catch (_) {}
    try {
      S.trRoutes = (await I.invoke("tr_routes")) || S.trRoutes;
    } catch (_) {}

    render();

    if (I.listen) {
      I.listen("atoll://prefs-goto", async (ev) => {
        const target = String((ev && ev.payload) || "").trim();
        if (target && B.PAGES.some((p) => p.id === target)) {
          S.page = target;
          if (S.page === "agents") await loadAgentHooks();
          if (S.page === "quota") await loadQuotaProviders();
          if (S.page === "weather") await loadWxQuota();
          render();
        }
      });
      I.listen("atoll://cfg-changed", async () => {
        if (Date.now() - S.lastSaveAt < 250) return;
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

    I.el("pwClose").addEventListener("click", () => {
      I.invoke("prefs_close").catch(() => {});
    });

    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && !(e.target && /INPUT|TEXTAREA|SELECT/.test(e.target.tagName))) {
        I.invoke("prefs_close").catch(() => {});
      }
    });
  }

  /* 对外暴露少量句柄（供测试 / 其他模块兜底） */
  B.api = { render, renderPage, renderNav, act, changed, reloadState, boot };

  boot();
})(window.Atoll);
