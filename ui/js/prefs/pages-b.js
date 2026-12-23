/* 设置窗 · 分组页渲染（热键 / 关于 / Agent 接入） */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;

  const cfg = f.cfg, clips = f.clips, searchs = f.searchs, stashc = f.stashc,
    agentsCfg = f.agentsCfg, row = f.row, seg = f.seg, sw = f.sw, chip = f.chip,
    esc = f.esc, t = f.t, isEn = f.isEn, readVal = f.readVal;
  const DEF_STASH = B.DEF_STASH;

  function pageHotkeys() {
    const c = clips();
    const st = { ...DEF_STASH, ...stashc() };
    const route = ["off", "compat", "zen", "magpie"].includes(c.route) ? c.route : "off";
    const hkItems = (S.hotkeys && S.hotkeys.items) || [];
    const hkBadge = (id) => {
      const h = hkItems.find((x) => x.id === id);
      if (!h) return "";
      if (!h.ok) return `<div class="set-sub" style="color:var(--st-err,#e0433a)">未注册：${esc(h.error || "热键被占用")}，请换一个组合键后重新应用</div>`;
      if (h.fallback_from)
        return `<div class="set-sub" style="color:#d29922">配置的 ${esc(h.fallback_from)} 被占用，当前临时使用 ${esc(h.key)}</div>`;
      return `<div class="set-sub">已注册 ✓</div>`;
    };
    const to = String(c.to || "中文").toLowerCase() === "english" || c.to === "en" ? "en" : "zh";
    const gwOptions = (S.trRoutes.items || [])
      .map((it) => `<option value="${esc(it.id)}" ${it.id === c.gw_model ? "selected" : ""}>${esc(it.name || it.id)}</option>`)
      .join("");
    const hasGw = (S.trRoutes.items || []).some((it) => it.id === c.gw_model);
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.hotkeys"))}</div>
      <div class="set-card">
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.clip_hotkey"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="clipHotkey" value="${esc(c.hotkey || "")}" placeholder="Alt+Shift+S" />
          </div>
        </div>
        ${hkBadge("clip")}
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.search_hotkey"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="searchHotkey" value="${esc(searchs().hotkey || "")}" placeholder="Alt+Space" />
          </div>
        </div>
        ${hkBadge("search")}
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.stash_hotkey"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="stashHotkey" value="${esc(st.hotkey || "")}" placeholder="Alt+V" />
            <button class="chip" data-act="hotkeys-save">${esc(t("btn.apply_hk"))}</button>
          </div>
        </div>
        ${hkBadge("stash")}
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
          seg("tr-route", ["off", "compat", "zen", "magpie"].includes(route) ? route : "off", [
            { v: "off", label: t("set.tr_route.off") },
            { v: "compat", label: t("set.tr_route.compat") },
            { v: "zen", label: t("set.tr_route.zen") },
            { v: "magpie", label: t("set.tr_route.magpie") },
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
            <input class="set-in grow" id="gwBase" value="${esc(c.gw_base || "")}" placeholder="https://api.openai.com/v1" />
            <button class="chip" data-act="gw-base-save">${esc(t("btn.save"))}</button>
          </div>
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.api_key"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="clipApiKey" type="password" autocomplete="off" placeholder="${esc(
              c.api_key ? t("set.zen_key.saved_ph") : "sk-…"
            )}" />
            <button class="chip" data-act="compat-key-save">${esc(t("btn.save"))}</button>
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
    const ur = S.updateState.res;
    const updMsg = S.updateState.text
      ? `<div class="set-hint" style="color:${S.updateState.ok === false ? "var(--st-err, #e0433a)" : "var(--t2)"}">${esc(
          S.updateState.text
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
        ${row(t("set.about.version"), "", `<span class="set-val">${esc(S.appVersion ? "v" + S.appVersion : "—")}</span>`)}
        ${row(t("set.about.config"), "", `<span class="set-val">${esc(S.cfgPath || "—")}</span>`)}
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
          `<div class="set-form"><button class="chip" data-act="update-check" ${S.updateState.busy ? "disabled" : ""}>${
            S.updateState.busy ? "检查中…" : "检查更新"
          }</button><button class="chip" data-act="update-apply" ${
            S.updateState.busy || !(ur && ur.has_update) ? "disabled" : ""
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

  /* ── v3 规格序列化 / 回填 ────────────────────────────────────────
   * 表单字段 → 契约 §2.1 的 AgentAdapterSpec JSON；
   * 同时在顶层保留 v1 的 uia / watch 字段，旧后端读取时按契约自动并入 probes.uia，
   * 避免升级期间出现规则丢失。 */

  const splitCsv = (s) =>
    String(s || "")
      .split(/[,，\n]/)
      .map((x) => x.trim())
      .filter(Boolean);

  /** 复选框读取：元素不存在时回退到表单缓存值（渲染阶段 DOM 可能尚未挂载） */
  const checkVal = (id, fallback) => {
    const el = document.getElementById(id);
    return el ? !!el.checked : !!fallback;
  };

  /** 把一条后端规格回填到表单状态（编辑时用） */
  function formStateFromSpec(sp) {
    sp = sp || {};
    const u = sp.uia || (sp.probes && sp.probes.uia) || {};
    const io = sp.probes && sp.probes.io_stream || {};
    const t = sp.probes && sp.probes.title || {};
    const w = sp.watch || (sp.probes && sp.probes.watch) || {};
    const ic = sp.icon || {};
    const csv = (a) => (a || []).join(",");
    return {
      id: sp.id || "",
      app: sp.app || "",
      process: sp.process || "",
      aliases: csv(sp.aliases),
      busy: csv(u.busy_buttons),
      wait: csv(u.wait_buttons),
      watch: csv(w.paths),
      brand_color: sp.brand_color || "",
      icon_path: ic.path || "",
      icon_data_url: ic.data_url || "",
      exe: ic.exe || "",
      package_family: sp.package_family || "",
      uwp_host: !!sp.uwp_host,
      notes: sp.notes || "",
      busy_match: csv(u.busy_match),
      wait_match: csv(u.wait_match),
      busy_ids: csv(u.busy_automation_ids),
      wait_ids: csv(u.wait_automation_ids),
      control_types: csv(u.control_types),
      region: u.region || "bottom",
      wake_chromium: !!u.wake_chromium,
      uwp_corewindow: !!u.uwp_corewindow,
      busy_when_disabled: !!u.busy_when_disabled,
      scan_limit: u.scan_limit || 400,
      io_enabled: !!io.enabled,
      io_include_child: io.include_child_processes !== false,
      io_min_bytes: io.min_bytes_per_sec || 256,
      io_max_bytes: io.max_bytes_per_sec || 600000,
      io_min_ops: io.min_ops_per_sec || 4,
      io_enter_secs: io.enter_secs || 2,
      io_exit_secs: io.exit_secs || 3,
      title_busy: csv(t.busy_patterns),
      title_wait: csv(t.wait_patterns),
    };
  }

  function buildAdapterSpecFromForm() {
    const st = S.agentAdapters.form;
    const app = (readVal("agApp") || st.app || "").trim();
    const process = (readVal("agProc") || st.process || "").trim();
    const aliases = splitCsv(readVal("agAliases") || st.aliases);
    const busy_buttons = splitCsv(readVal("agBusy") || st.busy);
    const wait_buttons = splitCsv(readVal("agWait") || st.wait);
    const watchPaths = splitCsv(readVal("agWatch") || st.watch);

    /* 图标规则：本地路径 / data URL / exe 三选一或组合；空则交给后端自动抽取 */
    const iconPath = (readVal("agIconPath") || st.icon_path || "").trim();
    const iconDataUrl = (readVal("agIconDataUrl") || st.icon_data_url || "").trim();
    const exePath = (readVal("agExe") || st.exe || "").trim();
    const icon =
      iconPath || iconDataUrl || exePath
        ? { path: iconPath || null, data_url: iconDataUrl || null, exe: exePath || null }
        : null;

    /* probes.uia：v1 按钮词 + v2 名称/自动化 ID/控件类型/区域/扫描开关 */
    const uia = {
      busy_buttons,
      wait_buttons,
      busy_match: splitCsv(readVal("agBusyMatch") || st.busy_match),
      wait_match: splitCsv(readVal("agWaitMatch") || st.wait_match),
      busy_automation_ids: splitCsv(readVal("agBusyIds") || st.busy_ids),
      wait_automation_ids: splitCsv(readVal("agWaitIds") || st.wait_ids),
      control_types: splitCsv(readVal("agControlTypes") || st.control_types),
      region: readVal("agRegion") || st.region || "bottom",
      wake_chromium: checkVal("agWakeChromium", st.wake_chromium),
      uwp_corewindow: checkVal("agUwpCorewindow", st.uwp_corewindow),
      busy_when_disabled: checkVal("agBusyWhenDisabled", st.busy_when_disabled),
      scan_limit: Number(readVal("agScanLimit")) || st.scan_limit || 400,
    };

    /* probes.io_stream：默认值对齐契约（256 B/s 下限、600 KB/s 上限、2s 进入 / 3s 退出） */
    const io = {
      enabled: checkVal("agIoEnabled", st.io_enabled),
      include_child_processes: checkVal("agIoIncludeChild", st.io_include_child),
      min_bytes_per_sec: Number(readVal("agIoMinBytes")) || st.io_min_bytes || 256,
      max_bytes_per_sec: Number(readVal("agIoMaxBytes")) || st.io_max_bytes || 600000,
      min_ops_per_sec: Number(readVal("agIoMinOps")) || st.io_min_ops || 4,
      enter_secs: Number(readVal("agIoEnter")) || st.io_enter_secs || 2,
      exit_secs: Number(readVal("agIoExit")) || st.io_exit_secs || 3,
    };

    /* probes.title：窗口标题关键词 → 忙 / 闲 */
    const title = {
      busy_patterns: splitCsv(readVal("agTitleBusy") || st.title_busy),
      wait_patterns: splitCsv(readVal("agTitleWait") || st.title_wait),
    };

    const brandColor = (readVal("agBrandColor") || st.brand_color || "").trim();
    /* 未触碰取色器时输入框是占位默认色，不写进规格，避免给旧配置强加品牌色 */
    const brandOut = brandColor === "#3B82F6" && !st.brand_color ? "" : brandColor;
    const spec = {
      id: (readVal("agId") || st.id || "").trim(),
      app,
      letter: "",
      process,
      aliases,
      desktop: true,
      enabled: true,
      brand_color: brandOut || null,
      uwp_host: checkVal("agUwpHost", st.uwp_host),
      package_family: (readVal("agPkgFamily") || st.package_family || "").trim() || null,
      icon,
      probes: { uia, io_stream: io, watch: { paths: watchPaths }, title },
      notes: (readVal("agNotes") || st.notes || "").trim() || null,
      /* v1 兼容层：顶层 uia / watch 随规格一起落盘 */
      uia: busy_buttons.length || wait_buttons.length ? { busy_buttons, wait_buttons } : null,
      watch: watchPaths.length ? { paths: watchPaths } : null,
    };
    return spec;
  }

  /* ── 徽章预览 / 诊断卡片渲染（供页面与轮询刷新共用）────────────── */

  /** 徽章内层：优先 data URL 图标，否则首字 + brand_color 底色 */
  function badgePreview(sp) {
    sp = sp || {};
    const brand = sp.brand_color || "";
    const dataUrl = sp.icon && sp.icon.data_url;
    const letter = esc(sp.letter || (sp.app || "?").slice(0, 1).toUpperCase());
    const inner = dataUrl
      ? `<img class="agp-img" src="${I.attrUrl(dataUrl)}" alt="" draggable="false">`
      : `<span class="agp-ch" style="background:${brand}">${letter}</span>`;
    return `<span class="agp-badge">${inner}</span>`;
  }

  /** 图标来源说明（与后端 icon::resolve 的 source 口径对齐；配置里能直接判断的先说明） */
  function iconSourceLabel(sp) {
    const ic = (sp && sp.icon) || {};
    if (ic.data_url) return "自定义（粘贴的图片数据）";
    if (ic.path) return "自定义（本地文件）";
    if (ic.exe) return "从 exe 抽取";
    return "自动抽取（安装包 / 进程）";
  }

  const LAYER_LABEL = { process: "进程", uia: "UIA", io_stream: "IO流", watch: "文件监控", title: "标题" };

  function layerChip(name, d) {
    if (!d)
      return `<div class="ag-layer"><span class="lamp">○</span><span class="ag-l-name">${esc(
        LAYER_LABEL[name] || name
      )}</span><span class="ag-l-detail">—</span></div>`;
    const lamp = d.ok ? (d.hit ? "✓" : "○") : "✗";
    const cls = d.ok ? (d.hit ? "hit" : "idle") : "bad";
    const ms = d.ms != null ? ` · ${d.ms}ms` : "";
    return `<div class="ag-layer ${cls}">
      <span class="lamp">${lamp}</span>
      <span class="ag-l-name">${esc(LAYER_LABEL[name] || name)}</span>
      <span class="ag-l-detail">${esc(d.detail || "")}${ms}</span>
    </div>`;
  }

  /** 诊断详情主体：徽章预览 + 图标来源 + 更换/重抽 + 五层探针灯牌 + 最终裁决。
   *  diag 缺字段 / 命令不存在时降级为提示文案，不抛异常。 */
  function renderDiagBody(entry, diag) {
    const sp = (entry && entry.spec) || {};
    const key = entry.key;
    const ic = sp.icon || {};
    if (!diag || diag.error) {
      return `<div class="set-hint">${esc((diag && diag.error) || "暂无诊断数据")}</div>`;
    }
    const layers = ["process", "uia", "io_stream", "watch", "title"]
      .map((k) => layerChip(k, diag[k]))
      .join("");
    return `
      <div class="ag-diag-grid">
        <div class="ag-preview">
          ${badgePreview(sp)}
          <div class="ag-preview-meta">
            <div class="ag-preview-src">图标来源：${esc(iconSourceLabel(sp))}</div>
            <div class="ag-icon-edit">
              <input id="agIconPath-${esc(key)}" class="set-in" placeholder="本地 .png/.ico/.svg 路径" value="${esc(ic.path || "")}" />
              <input id="agIconDataUrl-${esc(key)}" class="set-in" placeholder="或 data URL" value="${esc(ic.data_url || "")}" />
              <button class="chip mini on" data-act="agent-icon-set" data-key="${esc(key)}">应用图标</button>
              <button class="chip mini" data-act="agent-icon-refresh" data-key="${esc(key)}">重新抽图</button>
            </div>
          </div>
        </div>
        <div class="ag-layers">${layers}</div>
      </div>
      <div class="ag-verdict">${esc(diag.verdict || "—")}</div>`;
  }

  /** 合并注册表与旧 Hook 型条目：注册表是主数据源，manage_state 里的 Hook 条目补位兼容 */
  function mergedRows() {
    const byKey = new Map();
    (S.agentAdapters.registry || []).forEach((e) => {
      const sp = e.spec || {};
      const key = f.agentKey(sp.id || sp.app);
      byKey.set(key, { key, app: sp.app, spec: sp, file: e.file_path || "", hook: false });
    });
    (S.agentHooks.added || []).forEach((it) => {
      const key = f.agentKey(it.app);
      if (!byKey.has(key)) {
        byKey.set(key, {
          key,
          app: it.app,
          spec: it.spec || null,
          file: "",
          hook: true,
          id: it.id,
          kind: it.kind,
          mode_label: it.mode_label,
          note: it.note,
        });
      }
    });
    return [...byKey.values()];
  }

  function pageAgents() {
    const a = agentsCfg();
    const dotColor = S.agentHooks.listening ? "var(--st-run)" : "var(--t3)";
    const statusText = S.agentHooks.listening
      ? `桥接就绪 · 127.0.0.1:${S.agentHooks.port}`
      : `端口 ${S.agentHooks.port} 未监听`;

    const runOpts = (S.agentAdapters.running || [])
      .map(
        (r) =>
          `<option value="${esc(r.process)}" data-title="${esc(r.title)}">${esc(r.process)} — ${esc(r.title)}</option>`
      )
      .join("");

    const st = S.agentAdapters.form;
    const advOpen = S.agentAdapters.advOpen;

    /* 高级规则折叠区：UIA / IO流 / 标题 / 监控路径 / 归属信息 */
    const advHtml = advOpen
      ? `
        <div class="set-block-in">
          <div class="set-sub-h">界面识别（UIA）</div>
          <div class="set-form">
            <input id="agBusy" class="set-in grow" placeholder="干活时按钮词（逗号分隔）" value="${esc(st.busy)}" />
            <input id="agWait" class="set-in grow" placeholder="等你确认按钮词（逗号分隔）" value="${esc(st.wait)}" />
          </div>
          <div class="set-form">
            <input id="agBusyMatch" class="set-in grow" placeholder="忙态名称/帮助文本/类名（逗号分隔）" value="${esc(st.busy_match)}" />
            <input id="agWaitMatch" class="set-in grow" placeholder="闲态名称/帮助文本/类名（逗号分隔）" value="${esc(st.wait_match)}" />
          </div>
          <div class="set-form">
            <input id="agBusyIds" class="set-in grow" placeholder="忙态 AutomationId（逗号分隔）" value="${esc(st.busy_ids)}" />
            <input id="agWaitIds" class="set-in grow" placeholder="闲态 AutomationId（逗号分隔）" value="${esc(st.wait_ids)}" />
          </div>
          <div class="set-form">
            <input id="agControlTypes" class="set-in grow" placeholder="控件类型（Button/ProgressBar/Text…）" value="${esc(st.control_types)}" />
            <select id="agRegion" class="set-sel">
              ${["all", "bottom", "top"].map((v) => `<option value="${v}" ${st.region === v ? "selected" : ""}>${v === "bottom" ? "bottom（窗口底部 35%）" : v}</option>`).join("")}
            </select>
            <input id="agScanLimit" class="set-in num" type="number" min="50" max="2000" step="50" placeholder="扫描上限" value="${esc(String(st.scan_limit))}" />
          </div>
          <label class="set-check"><input type="checkbox" id="agWakeChromium" ${st.wake_chromium ? "checked" : ""} /> 扫描前唤醒无障碍树（Chromium 内核）</label>
          <label class="set-check"><input type="checkbox" id="agUwpCorewindow" ${st.uwp_corewindow ? "checked" : ""} /> 穿透 ApplicationFrameHost 找 CoreWindow（UWP）</label>
          <label class="set-check"><input type="checkbox" id="agBusyWhenDisabled" ${st.busy_when_disabled ? "checked" : ""} /> 发送按钮禁用时也算“生成中”</label>
        </div>
        <div class="set-block-in">
          <div class="set-sub-h">IO 流探测</div>
          <label class="set-check"><input type="checkbox" id="agIoEnabled" ${st.io_enabled ? "checked" : ""} /> 启用 IO 流探测</label>
          <label class="set-check"><input type="checkbox" id="agIoIncludeChild" ${st.io_include_child ? "checked" : ""} /> 递归子进程（含 WebView2 / mojo 子进程）</label>
          <div class="set-form">
            <input id="agIoMinBytes" class="set-in num" type="number" min="0" step="64" placeholder="最小 B/s" value="${esc(String(st.io_min_bytes))}" />
            <input id="agIoMaxBytes" class="set-in num" type="number" step="1024" placeholder="最大 B/s" value="${esc(String(st.io_max_bytes))}" />
            <input id="agIoMinOps" class="set-in num" type="number" min="0" step="1" placeholder="最小 ops/s" value="${esc(String(st.io_min_ops))}" />
          </div>
          <div class="set-form">
            <input id="agIoEnter" class="set-in num" type="number" min="1" max="30" placeholder="进入秒数" value="${esc(String(st.io_enter_secs))}" />
            <input id="agIoExit" class="set-in num" type="number" min="1" max="30" placeholder="退出秒数" value="${esc(String(st.io_exit_secs))}" />
          </div>
        </div>
        <div class="set-block-in">
          <div class="set-sub-h">窗口标题 / 监控路径</div>
          <div class="set-form">
            <input id="agTitleBusy" class="set-in grow" placeholder="标题含这些词 → 生成中" value="${esc(st.title_busy)}" />
            <input id="agTitleWait" class="set-in grow" placeholder="标题含这些词 → 等待" value="${esc(st.title_wait)}" />
          </div>
          <input id="agWatch" class="set-in full" placeholder="可选：监控日志/库路径（支持 %LOCALAPPDATA% 与 *）" value="${esc(st.watch)}" />
        </div>
        <div class="set-block-in">
          <div class="set-sub-h">归属与备注</div>
          <div class="set-form">
            <input id="agPkgFamily" class="set-in grow" placeholder="包家族名（如 Facebook.Muse_*，UWP/MSIX）" value="${esc(st.package_family)}" />
            <label class="set-check"><input type="checkbox" id="agUwpHost" ${st.uwp_host ? "checked" : ""} /> 顶层窗口是 ApplicationFrameHost（UWP）</label>
          </div>
          <input id="agNotes" class="set-in full" placeholder="一句话说明（展示在卡片副文案）" value="${esc(st.notes)}" />
        </div>`
      : "";

    /* 空闲 vs 生成差分嗅探向导：两份快照 + 后端建议规则一键回填 */
    const wizardHtml = `
      <div class="set-block-in">
        <div class="set-sub-h">空闲 vs 生成 · UIA 差分嗅探</div>
        <div class="dim">先让 Agent 停在空闲态采样一次；开始生成后再采样第二次。差分结果会把命中的按钮 / 控件规则自动填进上方表单。</div>
        <div class="chips">
          <button class="chip mini" data-act="agent-uia-idle">① 采样空闲态</button>
          <button class="chip mini" data-act="agent-uia-busy">② 采样生成态</button>
          <button class="chip mini on" data-act="agent-uia-diff">③ 差分并填表</button>
        </div>
        ${S.agentAdapters.uia.msg ? `<div class="set-hint">${esc(S.agentAdapters.uia.msg)}</div>` : ""}
      </div>`;

    const formHtml = S.agentAdapters.formOpen
      ? `
      <div class="set-card">
        <div class="set-h" style="display:flex;justify-content:space-between;align-items:center">
          <span>添加 / 编辑 Agent</span>
          <button class="chip" data-act="agent-adapter-toggle">关闭</button>
        </div>
        <div class="set-row" style="flex-direction:column;align-items:stretch;gap:8px;padding-top:8px">
          <div class="set-form">
            <select id="agPick" class="set-in grow" data-in="ag-pick">
              <option value="">从当前运行窗口快选…</option>
              ${runOpts}
            </select>
            <button class="chip" data-act="agent-hooks-refresh">刷新</button>
          </div>
          <div class="set-form">
            <input id="agApp" class="set-in grow" placeholder="显示名（如 豆包 / Kimi / 元宝）" value="${esc(st.app)}" />
            <input id="agProc" class="set-in grow" placeholder="进程名（不含 .exe）" value="${esc(st.process)}" />
          </div>
          <div class="set-form">
            <input id="agAliases" class="set-in grow" placeholder="别名进程名（逗号分隔，可选）" value="${esc(st.aliases)}" />
            <label class="set-check" title="品牌底色，缺省时后端按名字哈希生成">
              <input type="color" id="agBrandColor" value="${esc(st.brand_color || "#3B82F6")}" /> 品牌色
            </label>
          </div>
          <div class="set-form">
            <input id="agIconPath" class="set-in grow" placeholder="自定义图标本地路径（.png/.ico/.svg，支持 %VAR%）" value="${esc(st.icon_path)}" />
            <input id="agExe" class="set-in grow" placeholder="已知 exe 路径（抽图用，可选）" value="${esc(st.exe)}" />
          </div>
          <input id="agIconDataUrl" class="set-in full" placeholder="或粘贴 data:image/...;base64,... 图片数据" value="${esc(st.icon_data_url)}" />
          <div class="set-form" style="justify-content:space-between">
            <button class="chip" data-act="agent-adapter-adv">${advOpen ? "收起高级规则 ▴" : "高级探测规则 ▾"}</button>
            <span class="dim">保存为标准 JSON，热加载立即生效</span>
          </div>
          ${advHtml}
          ${wizardHtml}
          ${S.agentAdapters.testMsg ? `<div class="set-hint" style="color:var(--t2)">${esc(S.agentAdapters.testMsg)}</div>` : ""}
          <div class="set-form" style="justify-content:flex-end">
            <button class="chip" data-act="agent-adapter-test-form">实测</button>
            <button class="chip on" data-act="agent-adapter-save">保存</button>
          </div>
        </div>
      </div>`
      : "";

    /* 已添加列表：注册表条目为主，Hook 型旧条目补位 */
    const rows = mergedRows();
    const addedHtml = S.agentHooks.loading
      ? `<div class="set-row"><div class="set-l"><b>正在读取…</b></div></div>`
      : rows.length
      ? rows
          .map((r) => {
            const open = !!S.agentAdapters.diagOpen[r.key];
            const actions = r.hook
              ? `<button class="chip mini" data-act="agent-managed-test" data-id="${esc(r.id)}" data-app="${esc(r.app)}" data-kind="hook">测试</button>
                 <button class="chip mini danger" data-act="agent-managed-remove" data-id="${esc(r.id)}" data-app="${esc(r.app)}">移除</button>`
              : `<button class="chip mini" data-act="agent-diag-toggle" data-key="${esc(r.key)}">${open ? "收起诊断 ▴" : "诊断详情 ▾"}</button>
                 <button class="chip mini" data-act="agent-adapter-edit" data-key="${esc(r.key)}">编辑</button>
                 <button class="chip mini danger" data-act="agent-adapter-remove" data-key="${esc(r.key)}">移除</button>`;
            const note = r.spec
              ? r.spec.notes || (r.spec.process ? `进程：${r.spec.process}` : "")
              : r.note || "";
            const diagBody = r.hook
              ? ""
              : `<div class="ag-diag" id="agDiag-${esc(r.key)}" ${open ? "" : "hidden"}>${
                  S.agentAdapters.diagCache[r.key]
                    ? renderDiagBody(r, S.agentAdapters.diagCache[r.key])
                    : `<div class="set-hint">正在探测…</div>`
                }</div>`;
            return `<div class="ag-card">
              <div class="set-row ag-row">
                <span class="ag-row-badge">${r.spec ? badgePreview(r.spec) : ""}</span>
                <div class="set-l">
                  <b>${esc(r.app)}</b>
                  <span class="dim" style="display:block;margin-top:2px">${esc(note)}</span>
                </div>
                <div class="ag-row-actions">${actions}</div>
              </div>
              ${diagBody}
            </div>`;
          })
          .join("")
      : `
        <div class="set-row" style="flex-direction:column;align-items:flex-start;gap:8px;padding:12px 0">
          <b>还没有接入任何 Agent</b>
          <span class="dim">从下方「本机发现」一键添加，或点右上角「+ 添加 Agent」选择任意软件，也可以点「让 AI 帮我接」把标准提示词发给你的 AI 自己配。</span>
          <div class="chips" style="margin-top:2px">
            <button class="chip on" data-act="agent-adapter-toggle">+ 添加 Agent</button>
            <button class="chip" data-act="agent-copy-prompt">让 AI 帮我接</button>
          </div>
        </div>`;

    const discList = S.agentHooks.discovered || [];
    const discCard = discList.length
      ? `
        <div class="set-card">
          <div class="set-h">本机发现（可一键添加）</div>
          ${discList
            .map(
              (d) => `
            <div class="set-row">
              <div class="set-l">
                <b>${esc(d.app)} <span class="dim" style="margin-left:4px">${esc(d.mode_label)}</span></b>
                <span class="dim" style="display:block;margin-top:2px">${esc(d.note)}</span>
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
          <div class="ag-row-actions">
            <button class="chip" data-act="agent-copy-prompt" title="复制标准接口提示词，发给任意 Agent 即可自动接入">让 AI 帮我接</button>
            <button class="chip on" data-act="agent-adapter-toggle">+ 添加 Agent</button>
          </div>
        </div>
        <div class="set-hint" style="padding:0 2px">
          命令行闭环：① <code>atoll --inspect &lt;进程&gt;</code> 查看进程树 / 窗口 / 控件；② 在 <code>agents/&lt;id&gt;.json</code> 写接入规则；③ <code>atoll --test-agent &lt;id&gt;</code> 连续采样 3 秒验证命中。
        </div>
      </div>
      ${formHtml}
      <div class="set-card">
        <div class="set-h" style="display:flex;justify-content:space-between;align-items:center">
          <span>我的 Agent（${rows.length}）</span>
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

  f.renderers = Object.assign(f.renderers || {}, {
    pageHotkeys, pageAbout, pageAgents, buildAdapterSpecFromForm, formStateFromSpec, renderDiagBody, mergedRows,
  });
})(window.Atoll);
