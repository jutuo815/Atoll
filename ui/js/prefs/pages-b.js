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
    const route = c.route === "zen" ? "zen" : "magpie";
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
        ${row(t("set.about.version"), "", `<span class="set-val">v0.3.0 · Release</span>`)}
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

  function buildAdapterSpecFromForm() {
    const app = (readVal("agApp") || S.agentAdapters.form.app || "").trim();
    const process = (readVal("agProc") || S.agentAdapters.form.process || "").trim();
    const busyRaw = readVal("agBusy") || S.agentAdapters.form.busy || "";
    const waitRaw = readVal("agWait") || S.agentAdapters.form.wait || "";
    const watchRaw = (readVal("agWatch") || S.agentAdapters.form.watch || "").trim();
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

    const advHtml = S.agentAdapters.advOpen
      ? `
        <input id="agBusy" class="set-in" placeholder="干活时出现的按钮词（逗号分隔）" value="${esc(S.agentAdapters.form.busy)}" />
        <input id="agWait" class="set-in" placeholder="等你确认的按钮词（逗号分隔）" value="${esc(S.agentAdapters.form.wait)}" />
        <input id="agWatch" class="set-in" placeholder="可选：监控日志/库路径（支持 %LOCALAPPDATA% 与 *）" value="${esc(S.agentAdapters.form.watch)}" />`
      : "";

    const formHtml = S.agentAdapters.formOpen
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
            <input id="agApp" class="set-in" style="flex:1" placeholder="显示名（如 豆包 / Kimi / 元宝）" value="${esc(S.agentAdapters.form.app)}" />
            <input id="agProc" class="set-in" style="flex:1" placeholder="进程名（不含 .exe）" value="${esc(S.agentAdapters.form.process)}" />
          </div>
          <div style="display:flex;align-items:center;justify-content:space-between">
            <button class="chip" data-act="agent-adapter-adv">${S.agentAdapters.advOpen ? "收起高级规则 ▴" : "高级探测规则（已预填通用词）▾"}</button>
            <span style="font-size:11px;color:var(--t3)">保存为标准 JSON，热加载立即生效</span>
          </div>
          ${advHtml}
          ${S.agentAdapters.testMsg ? `<div style="font-size:11.5px;color:var(--t2)">${esc(S.agentAdapters.testMsg)}</div>` : ""}
          <div style="display:flex;gap:8px;justify-content:flex-end">
            <button class="chip" data-act="agent-adapter-test-form">实测</button>
            <button class="chip on" data-act="agent-adapter-save">保存</button>
          </div>
        </div>
      </div>`
      : "";

    const addedList = S.agentHooks.added || [];
    const addedHtml = S.agentHooks.loading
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

  f.renderers = Object.assign(f.renderers || {}, {
    pageHotkeys, pageAbout, pageAgents, buildAdapterSpecFromForm,
  });
})(window.Atoll);
