/* 设置窗 · 分组页渲染（日历 / 剪贴板与中转站 / 搜索 / 截图与翻译） */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;

  const cfg = f.cfg, wx = f.wx, calCfg = f.calCfg, clips = f.clips, searchs = f.searchs, stashc = f.stashc,
    row = f.row, seg = f.seg, sw = f.sw, chip = f.chip, num = f.num, select = f.select,
    esc = f.esc, t = f.t, isEn = f.isEn;
  const DEF_STASH = B.DEF_STASH;

  /** 热键只读行：优先 cfg.hotkeys.*，回退旧 legacy 字段；附跳转热键页按钮 */
  function hkReadOnly(action, labelKey) {
    const hk = f.hotkeysCfg();
    const legacy = { clip: clips().hotkey, search: searchs().hotkey, stash: stashc().hotkey }[action];
    const val = hk[action] || legacy || "";
    return f.row(
      t(labelKey),
      "",
      `<span class="set-val"><code>${val ? esc(val) : "—"}</code> <button class="chip mini" data-act="goto-page" data-id="hotkeys">${esc(
        t("set.stash.hotkey_jump")
      )}</button></span>`,
      { k: "hotkey." + action, kw: "hotkey 热键 快捷键 shortcut" }
    );
  }

  /* ── 天气页 ──────────────────────────────────────────────────── */
  function pageWeather() {
    const w = wx();
    const q = f.qw();
    const srcCur = w.source === "open-meteo" ? "open-meteo" : "qweather";
    const locs = S.searchState.items.length
      ? `<div class="set-loc">${S.searchState.items
          .map((it, i) => {
            const label = it.label || [it.adm1, it.name].filter(Boolean).join(" · ") || it.name || "?";
            return `<button data-act="place-pick" data-i="${i}"><span>${esc(label)}</span><small>${Number(
              it.lat
            ).toFixed(2)}, ${Number(it.lon).toFixed(2)}</small></button>`;
          })
          .join("")}</div>`
      : "";
    const searchErr = S.searchState.err
      ? `<div class="set-out bad"><span class="k">!</span><span>${esc(S.searchState.err)}</span></div>`
      : "";
    const testCls = S.testState.busy ? "" : S.testState.ok === true ? "ok" : S.testState.ok === false ? "bad" : "";
    const quotaCount = Number(S.wxQuota.count) || 0;
    const quotaLimit = Number(S.wxQuota.limit) || 1000;
    const quotaRow = `<div class="set-row" id="wxQuotaRow">
      <div class="set-l"><b>${esc(isEn() ? "QWeather calls today" : "今日和风调用")}</b></div>
      <div class="set-val" style="font-variant-numeric:tabular-nums"><b>${quotaCount} / ${quotaLimit}</b></div>
    </div>`;
    const testHtml = S.testState.busy
      ? `<div class="set-out"><span class="k">…</span><span>${esc(t("set.qw_test.running"))}</span></div>`
      : S.testState.text
      ? `<div class="set-out ${testCls}"><span class="k">${
          S.testState.ok ? "✓ " + esc(t("set.qw_test.ok")) : "✕ " + esc(t("set.qw_test.fail"))
        }</span><span>${esc(S.testState.text)}</span></div>`
      : `<div class="set-out" id="qwTestOut"></div>`;

    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.weather"))}</div>
      <div class="set-card">
        ${row(
          t("set.wx.unit"),
          t("set.wx.unit.desc"),
          seg("wx-unit", w.unit || "c", [
            { v: "c", label: t("set.wx.unit.c") },
            { v: "f", label: t("set.wx.unit.f") },
          ]),
          { k: "unit", kw: "temperature 温标 ℃ ℉ c f" }
        )}
        ${row(t("set.wx.alert"), t("set.wx.alert.desc"), sw("wx-alert", w.alert_notify !== false), {
          k: "alert_notify", kw: "alert 预警 提醒 weather warn",
        })}
        ${row(
          t("set.wx.refresh"),
          t("set.wx.refresh.desc"),
          seg("wx-refresh-interval", Number(w.refresh_min) || 60, [
            { v: 30, label: "30 min" },
            { v: 60, label: "1 h" },
            { v: 180, label: "3 h" },
          ]),
          { k: "refresh_min", kw: "refresh 刷新 频率 interval" }
        )}
      </div>
      <div class="set-card">
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.place"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="wxPlaceInput" data-change="place-input" placeholder="${esc(
              t("set.place.ph")
            )}" value="${esc(S.searchState.q || w.place || "")}" />
            <button class="chip" data-act="place-search" ${S.searchState.busy ? "disabled" : ""}>${
          S.searchState.busy ? esc(t("set.place.searching")) : esc(t("set.place.search"))
        }</button>
          </div>
          ${locs}
          ${searchErr}
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.latlon"))}</b></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in num" id="wxLatInput" data-change="lat-input" value="${esc(String(w.lat ?? ""))}" placeholder="lat" />
            <input class="set-in num" id="wxLonInput" data-change="lon-input" value="${esc(String(w.lon ?? ""))}" placeholder="lon" />
            <button class="chip" data-act="latlon-save">${esc(t("btn.save"))}</button>
          </div>
        </div>
        ${row(
          t("set.source"),
          t("set.source.desc"),
          seg("wx-source", srcCur, [
            { v: "qweather", label: t("set.source.qweather") },
            { v: "open-meteo", label: t("set.source.open") },
          ]),
          { k: "source", kw: "source 数据源 qweather open-meteo" }
        )}
      </div>
      <div class="set-card">
        ${quotaRow}
        ${row(t("set.qw_enabled"), t("set.qw_enabled.desc"), sw("qw-enabled", q.enabled !== false), {
          k: "qweather.enabled", kw: "qweather 和风 启用",
        })}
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
          <input class="set-in full" id="qwHost" data-change="qw-host" value="${esc(q.host || "")}" placeholder="${esc(t("set.qw_host_ph"))}" />
        </div>
        <div class="set-row">
          <div class="set-l"><b>${esc(t("set.qw_key"))}</b></div>
          <div class="set-val"><span class="set-dot ${S.keyStatus.exists ? "ok" : "bad"}"></span>${
          S.keyStatus.exists ? esc(t("set.qw_key.found")) : esc(t("set.qw_key.missing"))
        }<br />${esc(S.keyStatus.path || "")}</div>
        </div>
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(t("set.qw_test"))}</b></div>
          <div class="chips">
            ${chip(S.testState.busy ? t("set.qw_test.running") : t("set.qw_test.btn"), `data-act="qw-test" ${
              S.testState.busy ? "disabled" : ""
            }`)}
            ${chip(t("set.qw_refresh"), `data-act="wx-refresh"`)}
          </div>
          <div style="flex-basis:100%">${testHtml}</div>
        </div>
      </div>
    </div>`;
  }

  /* ── 日历页 ──────────────────────────────────────────────────── */
  function pageCalendar() {
    const c = calCfg();
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.calendar"))}</div>
      <div class="set-card">
        ${row(
          t("set.cal.week_start"),
          "",
          seg("cal-week-start", c.week_start || "mon", [
            { v: "mon", label: t("set.cal.week_start.mon") },
            { v: "sun", label: t("set.cal.week_start.sun") },
          ]),
          { k: "week_start", kw: "week 周 起始 mon sun 周一 周日" }
        )}
        ${row(t("set.cal.lunar"), "", sw("cal-lunar", !!c.show_lunar), { k: "show_lunar", kw: "lunar 农历 阴历" })}
        ${row(t("set.cal.terms"), "", sw("cal-terms", !!c.show_terms), { k: "show_terms", kw: "terms 节气 solar" })}
        ${row(t("set.cal.holidays"), "", sw("cal-holidays", !!c.show_holidays), { k: "show_holidays", kw: "holidays 节假日 调休 假日" })}
        ${row(
          t("set.cal.view"),
          "",
          seg("cal-view", c.view || "month", [
            { v: "month", label: t("set.cal.view.month") },
            { v: "list", label: t("set.cal.view.list") },
          ]),
          { k: "view", kw: "view 视图 month list 月历 倒计时" }
        )}
      </div>
    </div>`;
  }

  /* ── 剪贴板与中转站页 ──────────────────────────────────────────── */
  function pageClipboard() {
    const st = { ...DEF_STASH, ...stashc() };
    const types = st.capture_types || ["text", "image", "file"];
    const dataPath = (S.dataPaths && S.dataPaths.stash) || "";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.clipboard"))}</div>
      <div class="set-card">
        ${row(
          t("set.stash_auto"),
          t("set.stash_auto.desc"),
          seg("stash-auto", st.auto_capture ? "1" : "0", [
            { v: "1", label: t("set.stash_auto.on") },
            { v: "0", label: t("set.stash_auto.off") },
          ]),
          { k: "auto_capture", kw: "auto 收录 自动 capture" }
        )}
        ${f.ctlRow(
          { k: "capture_types", title: t("set.stash.type"), desc: "", kw: "type 收录 文本 图片 文件 text image file" },
          t("set.stash.type"),
          "",
          `<div class="chips">${["text", "image", "file"].map((v) =>
            `<label class="set-check"><input type="checkbox" data-change="stash-capture-type" data-v="${v}" ${
              types.includes(v) ? "checked" : ""
            }/> ${esc(t("set.stash.type." + v))}</label>`).join("")}</div>`
        )}
        ${f.ctlRow(
          { k: "max_text_mb", title: t("set.stash.max_text"), desc: "", kw: "text 文本 上限 mb" },
          t("set.stash.max_text"), "",
          `<div class="set-form">${select("stashMaxTextMb", [1, 4, 16, 64].map((n) => ({ v: n, label: n + " MB" })), Number(st.max_text_mb) || 4, 'data-change="stash-max-text"')}</div>`
        )}
        ${f.ctlRow(
          { k: "max_image_mb", title: t("set.stash.max_image"), desc: "", kw: "image 图片 上限 mb" },
          t("set.stash.max_image"), "",
          `<div class="set-form">${select("stashMaxImageMb", [5, 10, 25, 50].map((n) => ({ v: n, label: n + " MB" })), Number(st.max_image_mb) || 10, 'data-change="stash-max-image"')}</div>`
        )}
        ${f.ctlRow(
          { k: "max_storage_gb", title: t("set.stash.max_storage"), desc: "", kw: "storage 总存储 上限 gb" },
          t("set.stash.max_storage"), "",
          `<div class="set-form">${select("stashMaxStorageGb", [1, 2, 4, 8, 16].map((n) => ({ v: n, label: n + " GB" })), Number(st.max_storage_gb) || 2, 'data-change="stash-max-storage"')}</div>`
        )}
        ${f.ctlRow(
          { k: "max_items", title: t("set.stash_max_items"), desc: "", kw: "items 条数 保留 数量 历史" },
          t("set.stash_max_items"), "",
          `<div class="set-form">
            <input class="set-in" id="stashMaxItems" type="number" min="10" max="2000" step="10" value="${esc(String(st.max_items || 200))}" style="width:100px" />
          </div>`
        )}
        ${f.ctlRow(
          { k: "max_days", title: t("set.stash_max_days"), desc: "", kw: "days 天数 保留 时间 历史" },
          t("set.stash_max_days"), "",
          `<div class="set-form">
            <input class="set-in" id="stashMaxDays" type="number" min="1" max="365" step="1" value="${esc(String(st.max_days || 30))}" style="width:100px" />
          </div>`
        )}
        <div class="set-ctl-row" style="align-items:flex-start">
          <div class="set-l"><b>${esc(t("set.stash_blacklist"))}</b></div>
          <div class="set-form" style="flex-direction:column;align-items:stretch;gap:6px">
            <textarea class="set-in" id="stashBlacklist" rows="4" spellcheck="false" style="resize:vertical">${esc(
              (st.blacklist || []).join("\n")
            )}</textarea>
            <button class="chip" data-act="stash-save" style="align-self:flex-end">${esc(t("set.stash_save"))}</button>
          </div>
        </div>
        ${hkReadOnly("stash", "set.stash_hotkey")}
        ${f.ctlRow(
          { k: "data_dir", title: t("set.stash.data_dir"), desc: "", kw: "data dir 数据位置 目录 path" },
          t("set.stash.data_dir"), "",
          `<div class="set-form">
            <span class="dim" style="flex:1">${esc(dataPath || "—")}</span>
            <button class="chip" data-act="open-data-dir" data-sub="stash">${esc(t("set.open_dir"))}</button>
          </div>`
        )}
      </div>
    </div>`;
  }

  /* ── 搜索页 ──────────────────────────────────────────────────── */
  function pageSearch() {
    const s = searchs();
    const scope = s.scope || ["files", "apps", "stash", "ocr"];
    const st = S.searchIndexStatus;
    const statusLine = st
      ? `<div class="set-sub">${esc(isEn() ? "Index" : "索引")}：${esc(String(st.building ? "building" : "ready"))} · ${esc(
          String(st.total || 0)
        )}${st.since ? " · " + esc(String(st.since)) : ""}${st.index_dir ? " · " + esc(String(st.index_dir)) : ""}</div>`
      : "";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.search"))}</div>
      <div class="set-card">
        ${f.ctlRow(
          { k: "scope", title: t("set.search.scope"), desc: "", kw: "scope 索引 范围 files apps stash ocr 文件 应用 剪贴板 截图" },
          t("set.search.scope"), "",
          `<div class="chips">${["files", "apps", "stash", "ocr"].map((v) =>
            `<label class="set-check"><input type="checkbox" data-change="search-scope" data-v="${v}" ${
              scope.includes(v) ? "checked" : ""
            }/> ${esc(t("set.search.scope." + v))}</label>`).join("")}</div>`
        )}
        ${f.ctlRow(
          { k: "exclude_dirs", title: t("set.search.exclude"), desc: t("set.search.exclude.desc"), kw: "exclude 排除 目录 路径 文件夹 dirs" },
          t("set.search.exclude"), t("set.search.exclude.desc"),
          `<div class="set-form" style="flex-direction:column;align-items:stretch;gap:6px">
            <textarea class="set-in" id="searchExcludeDirs" data-change="search-exclude" rows="3" spellcheck="false" style="resize:vertical">${esc((s.exclude_dirs || []).join("\n"))}</textarea>
          </div>`
        )}
        ${f.ctlRow(
          { k: "max_results", title: t("set.search.max_results"), desc: "", kw: "max results 最大结果 数量" },
          t("set.search.max_results"), "",
          `<div class="set-form">${num("searchMaxResults", Number(s.max_results) || 20, 5, 50, 1, 'data-change="search-max-results"')}</div>`
        )}
        ${row(
          t("set.search.app_action"),
          "",
          seg("search-app-action", s.app_action || "focus", [
            { v: "focus", label: t("set.search.app_action.focus") },
            { v: "new", label: t("set.search.app_action.new") },
          ]),
          { k: "app_action", kw: "app action 打开 方式 focus new 窗口" }
        )}
        ${hkReadOnly("search", "set.search_hotkey")}
        ${statusLine}
      </div>
    </div>`;
  }

  /* ── 截图与翻译页 ─────────────────────────────────────────────── */
  function pageClip() {
    const c = clips();
    const route = ["off", "compat", "zen", "magpie"].includes(c.route) ? c.route : "off";
    const to = String(c.to || "中文").toLowerCase() === "english" || c.to === "en" ? "en" : "zh";
    const gwOptions = (S.trRoutes.items || [])
      .map((it) => `<option value="${esc(it.id)}" ${it.id === c.gw_model ? "selected" : ""}>${esc(it.name || it.id)}</option>`)
      .join("");
    const hasGw = (S.trRoutes.items || []).some((it) => it.id === c.gw_model);
    const dirPath = (S.dataPaths && S.dataPaths.shots) || "";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.clip"))}</div>
      <div class="set-card">
        ${f.ctlRow(
          { k: "save_dir", title: t("set.clip.save_dir"), desc: t("set.clip.save_dir.desc"), kw: "save dir 目录 截图 保存" },
          t("set.clip.save_dir"), t("set.clip.save_dir.desc"),
          `<div class="set-form">
            <input class="set-in grow" id="clipSaveDir" data-change="clip-save-dir" value="${esc(c.save_dir || "")}" placeholder="…" />
            <button class="chip" data-act="clip-open-dir">${esc(t("set.clip.open_dir"))}</button>
          </div>`
        )}
        ${row(
          t("set.clip.format"),
          "",
          seg("clip-format", c.format || "png", [
            { v: "png", label: "PNG" },
            { v: "jpeg", label: "JPEG" },
          ]),
          { k: "format", kw: "format 格式 png jpeg 截图" }
        )}
        ${row(t("set.clip.auto_save"), "", sw("clip-auto-save", c.auto_save !== false), { k: "auto_save", kw: "auto 自动 保存" })}
        ${f.ctlRow(
          { k: "keep_count", title: t("set.clip.keep_count"), desc: "", kw: "keep count 保留 数量 截图" },
          t("set.clip.keep_count"), "",
          `<div class="set-form">${num("clipKeepCount", Number(c.keep_count) || 60, 5, 500, 5, 'data-change="clip-keep-count"')}</div>`
        )}
        ${f.ctlRow(
          { k: "ocr_lang", title: t("set.clip.ocr_lang"), desc: "", kw: "ocr 语言 识别 zh-en en ja" },
          t("set.clip.ocr_lang"), "",
          `<div class="set-form">${select("clipOcrLang", [
            { v: "zh-en", label: "中文 + English" },
            { v: "en", label: "English" },
            { v: "ja", label: "日本語" },
          ], c.ocr_lang || "zh-en", 'data-change="clip-ocr-lang"')}</div>`
        )}
        ${hkReadOnly("clip", "set.clip_hotkey")}
        ${dirPath ? `<div class="set-sub">${esc(t("set.stash.data_dir"))}：${esc(dirPath)}</div>` : ""}
      </div>

      <div class="set-card">
        <div class="set-h">${esc(isEn() ? "Translation" : "翻译通道")}</div>
        ${row(
          t("set.tr_route"),
          t("set.tr_route.desc"),
          seg("tr-route", route, [
            { v: "off", label: t("set.tr_route.off") },
            { v: "compat", label: t("set.tr_route.compat") },
            { v: "zen", label: t("set.tr_route.zen") },
            { v: "magpie", label: t("set.tr_route.magpie") },
          ]),
          { k: "route", kw: "route 翻译 通道 网关 zen magpie" }
        )}
        ${row(
          t("set.tr_to"),
          t("set.tr_to.desc"),
          seg("tr-to", to, [
            { v: "zh", label: t("set.tr_to.zh") },
            { v: "en", label: t("set.tr_to.en") },
          ]),
          { k: "to", kw: "target 目标 语言 翻译" }
        )}
        ${f.ctlRow(
          { k: "gw_base", title: t("set.gw_base"), desc: "", kw: "gateway 网关 地址 base url 翻译" },
          t("set.gw_base"), "",
          `<div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="gwBase" value="${esc(c.gw_base || "")}" placeholder="https://api.openai.com/v1" />
            <button class="chip" data-act="gw-base-save">${esc(t("btn.save"))}</button>
          </div>`
        )}
        ${f.ctlRow(
          { k: "api_key", title: t("set.api_key"), desc: "", kw: "api key 密钥 凭证 翻译 gateway" },
          t("set.api_key"), "",
          `<div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="clipApiKey" type="password" autocomplete="off" placeholder="${esc(c.api_key ? t("set.zen_key.saved_ph") : "sk-…")}" />
            <button class="chip" data-act="compat-key-save">${esc(t("btn.save"))}</button>
          </div>`
        )}
        ${f.ctlRow(
          { k: "gw_model", title: t("set.gw_model"), desc: "", kw: "model 模型 网关 翻译" },
          t("set.gw_model"), "",
          `<div class="set-form" style="flex-basis:100%">
            <select class="set-sel" id="gwModel" data-change="gw-model" style="flex:1 1 150px">
              ${!hasGw && c.gw_model ? `<option value="${esc(c.gw_model)}" selected>${esc(c.gw_model)}</option>` : ""}
              ${gwOptions || `<option value="">—</option>`}
            </select>
          </div>`
        )}
        ${f.ctlRow(
          { k: "zen_key", title: t("set.zen_key"), desc: "", kw: "zen key 密钥 凭证 翻译" },
          t("set.zen_key"), "",
          `<div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="zenKey" type="password" autocomplete="off" placeholder="${esc(c.zen_key ? t("set.zen_key.saved_ph") : t("set.zen_key.ph"))}" />
            <button class="chip" data-act="zen-key-save">${esc(t("btn.save"))}</button>
          </div>`
        )}
        ${f.ctlRow(
          { k: "zen_model", title: t("set.zen_model"), desc: "", kw: "zen model 模型 翻译" },
          t("set.zen_model"), "",
          `<div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="zenModel" data-change="zen-model" value="${esc(c.zen_model || "")}" placeholder="gpt-5-mini" />
          </div>`
        )}
      </div>
    </div>`;
  }

  f.renderers = Object.assign(f.renderers || {}, {
    pageWeather, pageCalendar, pageClipboard, pageSearch, pageClip,
  });
})(window.Atoll);
