/* 设置窗 · 分组页渲染（通用 / 外观 / 停靠 / 模块 / 天气 / 额度） */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;

  const cfg = f.cfg, ui = f.ui, ap = f.ap, wx = f.wx, qw = f.qw,
    clips = f.clips, searchs = f.searchs, stashc = f.stashc, barCfg = f.barCfg,
    agentsCfg = f.agentsCfg, seg = f.seg, sw = f.sw, row = f.row, chip = f.chip, esc = f.esc, t = f.t,
    isEnabled = f.isEnabled, isEn = f.isEn;
  const PRESET_FONTS = f.PRESET_FONTS;

  function pageGeneral() {
    const c = cfg();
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
          seg("theme", c.theme || "auto", [
            { v: "ink", label: t("set.theme.ink") },
            { v: "porcelain", label: t("set.theme.porcelain") },
            { v: "aurora", label: t("set.theme.aurora") },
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
      <div class="set-card">
        <div class="set-ctl-row">
          <div class="set-l" style="flex-basis:100%"><b>${esc(isEn() ? "Network proxy" : "网络代理")}</b>
            <span style="font-size:11.5px;color:var(--t3)">${esc(
              isEn()
                ? "Leave empty to follow HTTPS_PROXY / Windows system proxy automatically"
                : "留空自动跟随环境变量与 Windows 系统代理（Clash / v2rayN 等）"
            )}</span></div>
          <div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="proxyUrl" data-change="proxy-url" value="${esc(c.proxy_url || "")}" placeholder="http://127.0.0.1:7890" />
            <button class="chip" data-act="net-probe">${esc(isEn() ? "Test" : "连通性测试")}</button>
          </div>
          ${S.netProbe && S.netProbe.text ? `<div class="set-out ${S.netProbe.ok ? "ok" : "bad"}" style="flex-basis:100%"><span class="k">${S.netProbe.ok ? "✓" : "✕"}</span><span>${esc(S.netProbe.text)}</span></div>` : ""}
        </div>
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
            ${PRESET_FONTS.map((fn) => chip(t("set.font." + fn), `data-act="font" data-val="${fn}"`, font === fn)).join("")}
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
          seg("font-size", fs, [12, 13, 14, 15, 16].map((n) => ({ v: n, label: String(n) + " px" })))
        )}
        ${row(
          t("set.scale"),
          t("set.scale.desc"),
          seg("scale", sc, [0.9, 1.0, 1.1, 1.2].map((n) => ({ v: n, label: Math.round(n * 100) + "%" })))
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
    const rows = S.catalog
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

  function methodHtml(a, m) {
    const app = esc(a.app || "");
    const id = esc(m.id || "");
    const label = esc(m.label || m.id || "");
    const placeholder = m.placeholder ? esc(m.placeholder) : "";
    const hint = m.hint ? esc(m.hint) : "";
    const configured = !!m.configured;

    if (m.type === "key" || m.type === "relay") {
      const ph = configured ? esc(t("set.quota.saved")) : placeholder || hint || label;
      const tr = S.quotaProviders.test || {};
      const testRes = tr[m.id];
      const testOut = testRes
        ? `<div class="set-out ${testRes.ok ? "ok" : "bad"}"><span class="k">${testRes.ok ? "✓" : "✕"}</span><span>${esc(
            testRes.ok ? String(testRes.detail || "连接成功") : `${testRes.hint || "测试失败"}：${testRes.message || ""}`
          )}</span></div>`
        : "";
      const baseRow =
        m.type === "relay"
          ? `<div class="set-ctl-row">
              <div class="set-l" style="flex-basis:100%"><b>${esc(isEn() ? "Relay Base URL" : "中转站 Base URL")}</b></div>
              <div class="set-form" style="flex-basis:100%">
                <input class="set-in grow" id="relayBase" data-change="relay-base" value="${esc(
                  m.base_url || S.quotaProviders.relay_base || ""
                )}" placeholder="https://your-relay.example.com" />
              </div>
            </div>`
          : "";
      return `<div class="q-method">
        ${baseRow}
        <div class="q-method-head"><b>${label}</b>${
          configured
            ? `<span class="q-tag ok">${esc(t("set.quota.configured"))}</span>`
            : `<span class="q-tag">${esc(t("set.quota.unconfigured"))}</span>`
        }</div>
        <div class="set-form">
          <input class="set-in grow" id="qk-${id}" type="password" autocomplete="off" placeholder="${ph}" />
          <button class="chip" data-act="quota-key-save" data-provider="${id}" data-app="${app}">${esc(t("btn.save"))}</button>
          <button class="chip" data-act="quota-test-key" data-provider="${id}" data-app="${app}">${esc(isEn() ? "Test" : "测试连接")}</button>
          ${configured ? `<button class="chip plain" data-act="quota-key-clear" data-provider="${id}" data-app="${app}">${esc(t("set.quota.clear"))}</button>` : ""}
        </div>
        ${testOut}
        ${hint && !configured ? `<div class="set-sub">${hint}</div>` : ""}
      </div>`;
    }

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
    const agents = S.quotaProviders.agents || [];
    const loading = S.quotaProviders.loading
      ? `<div class="set-out"><span class="k">…</span><span>${esc(t("set.quota.loading"))}</span></div>`
      : "";
    const err = S.quotaProviders.error
      ? `<div class="set-out bad"><span class="k">!</span><span>${esc(S.quotaProviders.error)}</span></div>`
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
    const showAll = agentsCfg().quota_show_all !== false;
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.quota"))}</div>
      <div class="set-hint">${esc(t("set.quota.desc"))}</div>
      <div class="set-card">
        ${row(
          isEn() ? "Show all configured Agents" : "显示所有已配置 / 已绑定的 Agent",
          isEn()
            ? "Off = only running Agents. On = keep showing remaining quota after closing the IDE."
            : "关闭后仅显示正在运行的 Agent；开启后关掉 IDE 也能看到剩余积分与重置倒计时（运行中的排前面并亮标）",
          sw("quota-show-all", showAll)
        )}
        ${S.quotaProviders.proxy ? `<div class="set-sub">${esc(isEn() ? "Current network: " : "当前网络：")}${esc(S.quotaProviders.proxy)}</div>` : ""}
      </div>
      ${S.quotaProviders.error ? "" : ""}${loading}${err}${cards}
    </div>`;
  }

  f.renderers = Object.assign(f.renderers || {}, {
    pageGeneral, pageAppearance, pageDock, pageModules, pageWeather, pageQuota,
  });
})(window.Atoll);
