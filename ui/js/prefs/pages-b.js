/* 设置窗 · 分组页渲染（热键 / 关于 / Agent 接入） */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;

  const cfg = f.cfg, agentsCfg = f.agentsCfg, quotaCfg = f.quotaCfg,
    row = f.row, seg = f.seg, sw = f.sw, chip = f.chip, num = f.num, select = f.select,
    esc = f.esc, t = f.t, isEn = f.isEn, readVal = f.readVal;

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

  /** 徽章内层：优先 data URL 图标，否则首字 + 校验后的 hex brand_color 底色 */
  function badgePreview(sp) {
    sp = sp || {};
    const rawBrand = String(sp.brand_color || "").trim();
    const brand = /^#[0-9a-fA-F]{6}$/.test(rawBrand) ? rawBrand : "";
    const dataUrl = sp.icon && sp.icon.data_url;
    const letter = esc(sp.letter || (sp.app || "?").slice(0, 1).toUpperCase());
    const style = brand ? ` style="background:${brand}"` : "";
    const inner = dataUrl
      ? `<img class="agp-img" src="${I.attrUrl(dataUrl)}" alt="" draggable="false">`
      : `<span class="agp-ch"${style}>${letter}</span>`;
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
            <select id="agPick" class="set-in grow" data-change="ag-pick">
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
                <b>${esc(d.app)}<span class="ag-mode-tag">${esc(d.mode_label)}</span></b>
                <span class="dim">${esc(d.note)}</span>
              </div>
              <button class="chip on" data-act="agent-add-discovered" data-id="${esc(d.id)}">+ 添加</button>
            </div>`
            )
            .join("")}
        </div>`
      : "";

    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.agents"))}</div>
      <div class="set-card">
        <div class="set-row" style="padding:10px 0 8px">
          <div class="set-l" style="display:flex;align-items:center;gap:8px">
            <i style="width:7px;height:7px;border-radius:50%;background:${dotColor};display:inline-block"></i>
            <span style="font-size:12.5px;color:var(--t2)">${esc(statusText)}</span>
          </div>
          <div class="ag-row-actions">
            <button class="chip" data-act="agent-copy-prompt" title="复制标准接口提示词，发给任意 Agent 即可自动接入">让 AI 帮我接</button>
            <button class="chip on" data-act="agent-adapter-toggle">+ 添加 Agent</button>
          </div>
        </div>
        <div class="set-hint" style="padding:0 0 10px">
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
        <div class="set-h">${esc(isEn() ? "Bridge & Notifications" : "桥接与通知")}</div>
        ${row(t("set.agent.inline_approval"), t("set.agent.inline_approval.desc"), sw("agent-inline-approval", !!a.inline_approval), {
          k: "inline_approval", kw: "inline approval 审批 allow deny",
        })}
        ${row(t("set.agent.sound_notify"), t("set.agent.sound_notify.desc"), sw("agent-sound-notify", !!a.sound_notify), {
          k: "sound_notify", kw: "sound 提示音 通知 notify",
        })}
        ${f.ctlRow(
          { k: "bridge_port", title: t("set.agents.bridge_port"), desc: t("set.agents.bridge_port.desc"), kw: "bridge port 端口 桥接" },
          t("set.agents.bridge_port"),
          t("set.agents.bridge_port.desc"),
          `<div class="set-form">${num("agentBridgePort", a.bridge_port || 17850, 1024, 65535, 1, 'data-change="bridge-port"')}
            <button class="chip" data-act="bridge-port-save">${esc(t("btn.save"))}</button></div>`
        )}
        ${f.ctlRow(
          { k: "sound_min_secs", title: t("set.agents.sound_min"), desc: t("set.agents.sound_min.desc"), kw: "sound 时长 秒 min" },
          t("set.agents.sound_min"),
          t("set.agents.sound_min.desc"),
          `<div class="set-form">${num("agentSoundMin", a.sound_min_secs || 30, 5, 600, 1, 'data-change="agent-sound-min"')}<span class="dim">s</span></div>`
        )}
        ${f.ctlRow(
          { k: "notify_events", title: t("set.agents.notify_events"), desc: t("set.agents.notify_events.desc"), kw: "notify event 事件 done wait error low_quota" },
          t("set.agents.notify_events"),
          t("set.agents.notify_events.desc"),
          `<div class="chips">${["done", "wait", "error", "low_quota"].map((v) =>
            `<label class="set-check"><input type="checkbox" data-change="notify-event" data-v="${v}" ${
              (a.notify_events || []).includes(v) ? "checked" : ""
            }/> ${esc(t("set.notify." + v))}</label>`).join("")}</div>`
        )}
        ${row(t("set.agents.quiet"), t("set.agents.quiet.desc"), sw("agent-quiet-hours", !!a.quiet_hours), {
          k: "quiet_hours", kw: "quiet hours 静默 勿扰 dnd",
        })}
        ${f.ctlRow(
          { k: "quiet_times", title: t("set.agents.quiet_start") + " — " + t("set.agents.quiet_end"), desc: t("set.agents.quiet.desc"), kw: "quiet start end 时段 time" },
          t("set.agents.quiet_start") + " — " + t("set.agents.quiet_end"),
          "",
          `<div class="set-form">
            <input class="set-in" type="time" data-change="quiet-start" value="${esc(a.quiet_start || "22:00")}" />
            <input class="set-in" type="time" data-change="quiet-end" value="${esc(a.quiet_end || "08:00")}" />
          </div>`
        )}
      </div>
    </div>`;
  }

  /* ── 天气页 ──────────────────────────────────────────────────── */
  /* ── 额度页 ──────────────────────────────────────────────────── */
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
        ${configured ? `<button class="chip plain" data-act="quota-disconnect" data-provider="${id}">${esc(t("set.quota.disconnect"))}</button>` : ""}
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
    const q = quotaCfg();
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
    const alertPercent = Number(q.alert_percent) || 20;
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.quota"))}</div>
      <div class="set-hint">${esc(t("set.quota.desc"))}</div>
      <div class="set-card">
        ${row(
          isEn() ? "Show all configured Agents" : "显示所有已配置 / 已绑定的 Agent",
          isEn()
            ? "Off = only running Agents. On = keep showing remaining quota after closing the IDE."
            : "关闭后仅显示正在运行的 Agent；开启后关掉 IDE 也能看到剩余积分与重置倒计时（运行中的排前面并亮标）",
          sw("quota-show-all", showAll),
          { k: "quota_show_all", kw: "agent 显示 全部" }
        )}
        ${row(
          t("set.quota.refresh"),
          t("set.quota.refresh.desc"),
          seg("quota-refresh", Number(q.refresh_secs) || 30, [
            { v: 30, label: "30 s" },
            { v: 60, label: "1 min" },
            { v: 300, label: "5 min" },
            { v: 900, label: "15 min" },
          ]),
          { k: "refresh_secs", kw: "refresh 刷新 频率 interval 秒" }
        )}
        ${row(
          t("set.quota.display_mode"),
          t("set.quota.display_mode.desc"),
          seg("quota-display-mode", q.display_mode || "remaining", [
            { v: "remaining", label: t("set.quota.display_mode.remaining") },
            { v: "used", label: t("set.quota.display_mode.used") },
          ]),
          { k: "display_mode", kw: "remaining 剩余 used 已用 口径" }
        )}
        ${row(t("set.quota.alert"), t("set.quota.alert.desc"), sw("quota-alert", !!q.alert_enabled), {
          k: "alert_enabled", kw: "alert 预警 阈值 threshold 配额 quota",
        })}
        ${f.ctlRow(
          { k: "alert_percent", title: t("set.quota.alert_percent"), desc: "", kw: "alert 阈值 percent 百分比" },
          t("set.quota.alert_percent"),
          "",
          `<div class="set-form">${select("quotaAlertPercent", [10, 20, 30, 50].map((n) => ({ v: n, label: n + " %" })), alertPercent, 'data-change="alert-percent"')}</div>`
        )}
        ${row(t("set.quota.forecast"), t("set.quota.forecast.desc"), sw("quota-forecast", !!q.forecast_warn), {
          k: "forecast_warn", kw: "forecast 预测 耗尽 burn",
        })}
        ${S.quotaProviders.proxy ? `<div class="set-sub">${esc(isEn() ? "Current network: " : "当前网络：")}${esc(S.quotaProviders.proxy)}</div>` : ""}
      </div>
      ${loading}${err}${cards}
    </div>`;
  }

  f.renderers = Object.assign(f.renderers || {}, {
    pageQuota, pageAgents, buildAdapterSpecFromForm, formStateFromSpec, renderDiagBody, mergedRows,
  });
})(window.Atoll);
