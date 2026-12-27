/* 设置窗 · Agent 接入管理动作 + 实时探测仪轮询（从 control.js 拆出，保持单文件 ≤ 700 行） */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;
  const RND = f.renderers;
  const loadAgentRegistry = f.loadAgentRegistry;
  const readVal = f.readVal;

  /* UIA 差分回填允许合并的字段白名单：其余表单项（id/app/process/brand_color/图标/IO/标题等）一律不动 */
  const UIA_MERGE_KEYS = [
    "busy", "wait", "busy_match", "wait_match", "busy_ids", "wait_ids", "control_types",
    "region", "wake_chromium", "uwp_corewindow", "busy_when_disabled", "scan_limit",
  ];

  /* ── 实时探测仪轮询：展开才轮询，收起 / 切页 / 重渲染立即停止 ── */
  function stopDiagPoll(key) {
    const t = S.agentAdapters.timers[key];
    if (t) {
      clearInterval(t);
      delete S.agentAdapters.timers[key];
    }
  }
  function stopAllDiagPolls() {
    Object.keys(S.agentAdapters.timers).forEach(stopDiagPoll);
  }

  function findRow(key) {
    return (RND.mergedRows() || []).find((x) => x.key === key) || null;
  }

  async function refreshDiag(key) {
    const A = S.agentAdapters;
    const entry = findRow(key);
    if (!entry) return;
    try {
      const diag = await I.invoke("agent_diagnostics", { app: entry.app });
      A.diagCache[key] = diag || { error: "后端返回空诊断" };
    } catch (e) {
      // 后端命令尚未注册 / 探针抛错：降级为友好提示，不打断页面
      A.diagCache[key] = { error: "当前后端版本暂不支持实时探测（agent_diagnostics 不可用）" };
    }
    const box = document.getElementById("agDiag-" + key);
    if (box) {
      // 回填前先保住图标输入框里尚未提交的内容，避免轮询刷新时被清掉
      const saved = {};
      box.querySelectorAll("input").forEach((el) => { saved[el.id] = el.value; });
      box.innerHTML = RND.renderDiagBody(entry, A.diagCache[key]);
      Object.keys(saved).forEach((id) => {
        const el = document.getElementById(id);
        if (el) el.value = saved[id];
      });
    }
  }

  function startDiagPoll(key) {
    stopDiagPoll(key);
    void refreshDiag(key);
    S.agentAdapters.timers[key] = setInterval(() => void refreshDiag(key), 2500);
  }

  function restartOpenDiagPolls() {
    Object.keys(S.agentAdapters.diagOpen).forEach((k) => {
      if (S.agentAdapters.diagOpen[k]) startDiagPoll(k);
    });
  }

  /** 保存成功后表单复位：字段口径与 bridge.js 里的默认 form 保持一致 */
  function blankForm() {
    return {
      id: "", app: "", process: "", aliases: "",
      busy: "停止,停止生成,停止回答,Stop,取消生成", wait: "继续生成,确认,允许", watch: "",
      brand_color: "", icon_path: "", icon_data_url: "", exe: "", package_family: "", uwp_host: false, notes: "",
      busy_match: "", wait_match: "", busy_ids: "", wait_ids: "", control_types: "", region: "bottom",
      wake_chromium: false, uwp_corewindow: false, busy_when_disabled: false, scan_limit: 400,
      io_enabled: false, io_include_child: true, io_min_bytes: 256, io_max_bytes: 600000, io_min_ops: 4,
      io_enter_secs: 2, io_exit_secs: 3, title_busy: "", title_wait: "",
    };
  }

  /** 把表单当前输入回填到状态（折叠高级区 / 切换前先存住，避免丢字段） */
  function persistFormInputs() {
    const f = S.agentAdapters.form;
    const read = (id) => {
      const el = document.getElementById(id);
      return el ? el.value : null;
    };
    const pairs = [
      ["agApp", "app"], ["agProc", "process"], ["agAliases", "aliases"], ["agBrandColor", "brand_color"],
      ["agIconPath", "icon_path"], ["agIconDataUrl", "icon_data_url"], ["agExe", "exe"],
      ["agBusy", "busy"], ["agWait", "wait"], ["agWatch", "watch"],
      ["agBusyMatch", "busy_match"], ["agWaitMatch", "wait_match"], ["agBusyIds", "busy_ids"], ["agWaitIds", "wait_ids"],
      ["agControlTypes", "control_types"], ["agTitleBusy", "title_busy"], ["agTitleWait", "title_wait"],
      ["agPkgFamily", "package_family"], ["agNotes", "notes"],
    ];
    pairs.forEach(([id, k]) => {
      const v = read(id);
      if (v != null) f[k] = v;
    });
    [
      ["agWakeChromium", "wake_chromium"], ["agUwpCorewindow", "uwp_corewindow"], ["agBusyWhenDisabled", "busy_when_disabled"],
      ["agIoEnabled", "io_enabled"], ["agIoIncludeChild", "io_include_child"], ["agUwpHost", "uwp_host"],
    ].forEach(([id, k]) => {
      const el = document.getElementById(id);
      if (el) f[k] = el.checked;
    });
    [
      ["agScanLimit", "scan_limit"], ["agIoMinBytes", "io_min_bytes"], ["agIoMaxBytes", "io_max_bytes"],
      ["agIoMinOps", "io_min_ops"], ["agIoEnter", "io_enter_secs"], ["agIoExit", "io_exit_secs"],
    ].forEach(([id, k]) => {
      const el = document.getElementById(id);
      if (el && el.value) f[k] = el.value;
    });
    const region = read("agRegion");
    if (region) f.region = region;
  }

  /* 注册表化移除：先 agent_adapter_delete 真删 agents/<id>.json，
   * 再用 agent_remove 同步清掉旧兼容配置 cfg.agents.added，避免刷新后残留冒出。
   * 两条命令都做容错：任一不可用不阻断另一条。 */
  async function removeAgent(entry, ctx) {
    const { toast, loadAgentHooks, loadQuotaProviders } = ctx;
    try {
      try {
        await I.invoke("agent_adapter_delete", { app: entry.app });
      } catch (_) {}
      try {
        await I.invoke("agent_remove", { id: entry.id || "", app: entry.app });
      } catch (_) {}
      toast("已移除");
    } catch (e) {
      toast(`移除失败：${e && e.message ? e.message : e}`);
    }
    await loadAgentHooks();
    await loadQuotaProviders();
  }

  /**
   * 处理 Agent 接入管理 / 实时探测仪 / UIA 差分向导相关动作。
   * 命中返回 true（并自行完成渲染与提示），未命中返回 false。
   */
  async function tryAgentAct(name, d, ctx) {
    const { toast, agentsCfg, savePatch, loadAgentHooks, loadQuotaProviders, render, renderPage } = ctx;

    /* ── Agent 接入管理 ── */
    if (name === "agent-hooks-refresh") {
      await loadAgentHooks();
      renderPage();
      return true;
    }
    if (name === "agent-inline-approval") {
      const a = agentsCfg();
      await savePatch({ agents: { ...a, inline_approval: !a.inline_approval } });
      I.invoke("refresh_module", { id: "agents" }).catch(() => {});
      toast(!a.inline_approval ? "已开启岛内直接审批" : "已关闭岛内直接审批（回退终端确认）");
      renderPage();
      return true;
    }
    if (name === "agent-sound-notify") {
      const a = agentsCfg();
      await savePatch({ agents: { ...a, sound_notify: !a.sound_notify } });
      I.invoke("refresh_module", { id: "agents" }).catch(() => {});
      toast(!a.sound_notify ? "已开启语音播报与提示音" : "已关闭语音播报与提示音");
      renderPage();
      return true;
    }
    if (name === "agent-hook-install") {
      const msg = await I.invoke("agent_hook_install", { id: d.id });
      toast(String(msg || "接入成功"));
      await loadAgentHooks();
      renderPage();
      return true;
    }
    if (name === "agent-hook-uninstall") {
      const msg = await I.invoke("agent_hook_uninstall", { id: d.id });
      toast(String(msg || "已卸载"));
      await loadAgentHooks();
      renderPage();
      return true;
    }
    if (name === "agent-hook-test") {
      const msg = await I.invoke("agent_hook_test", { app: d.app || "Claude Code" });
      toast(String(msg || "已发送测试信号"));
      return true;
    }
    if (name === "agent-copy-prompt") {
      const prompt = await I.invoke("agent_integration_prompt");
      try {
        await I.invoke("clip_set_text", { text: String(prompt || "") });
      } catch (_) {
        if (navigator.clipboard) await navigator.clipboard.writeText(String(prompt || ""));
      }
      toast("已复制标准接入提示词，直接发给你的 Agent 即可");
      return true;
    }
    if (name === "agent-adapter-toggle") {
      S.agentAdapters.formOpen = !S.agentAdapters.formOpen;
      if (S.agentAdapters.formOpen) {
        try {
          S.agentAdapters.running = (await I.invoke("agent_running_apps")) || [];
        } catch (_) {}
      } else {
        S.agentAdapters.advOpen = false;
        S.agentAdapters.testMsg = "";
      }
      renderPage();
      return true;
    }
    if (name === "agent-adapter-adv") {
      persistFormInputs();
      S.agentAdapters.advOpen = !S.agentAdapters.advOpen;
      renderPage();
      return true;
    }
    if (name === "goto-agents-page") {
      S.page = "agents";
      await loadAgentHooks();
      render();
      return true;
    }
    if (name === "agent-add-discovered") {
      const msg = await I.invoke("agent_add_discovered", { id: d.id });
      toast(String(msg || "已添加"));
      await loadAgentHooks();
      await loadQuotaProviders();
      renderPage();
      return true;
    }
    if (name === "agent-managed-remove") {
      await removeAgent({ id: d.id || "", app: d.app || "" }, ctx);
      renderPage();
      return true;
    }
    if (name === "agent-adapter-remove") {
      const entry = findRow(d.key);
      if (!entry) return true;
      await removeAgent(entry, ctx);
      renderPage();
      return true;
    }
    if (name === "agent-managed-edit") {
      const found = (S.agentHooks.added || []).find((x) => x.app === d.app && x.spec);
      if (found && found.spec) {
        S.agentAdapters.form = { ...blankForm(), ...RND.formStateFromSpec(found.spec) };
        S.agentAdapters.formOpen = true;
        S.agentAdapters.advOpen = true;
        S.agentAdapters.testMsg = "";
        renderPage();
      }
      return true;
    }
    if (name === "agent-adapter-edit") {
      const entry = findRow(d.key);
      if (!entry || !entry.spec) return true;
      S.agentAdapters.form = { ...blankForm(), ...RND.formStateFromSpec(entry.spec) };
      S.agentAdapters.formOpen = true;
      S.agentAdapters.advOpen = true;
      S.agentAdapters.testMsg = "";
      renderPage();
      return true;
    }
    if (name === "agent-managed-test") {
      const entry = findRow(d.app) || (S.agentHooks.added || []).find((x) => x.app === d.app);
      if (entry && entry.spec) {
        try {
          const res = await I.invoke("agent_adapter_test", { spec: entry.spec });
          toast(`${d.app}：${res}`);
        } catch (e) {
          toast(`实测失败：${e && e.message ? e.message : e}`);
        }
        return true;
      }
      const msg = await I.invoke("agent_hook_test", { app: d.app || "Claude Code" });
      toast(String(msg || "已发送测试信号"));
      return true;
    }
    if (name === "agent-adapter-test-form") {
      const spec = RND.buildAdapterSpecFromForm();
      persistFormInputs();
      try {
        S.agentAdapters.testMsg = String(await I.invoke("agent_adapter_test", { spec }));
      } catch (e) {
        S.agentAdapters.testMsg = "实测失败：命令不可用或后端报错（详见日志）";
      }
      renderPage();
      return true;
    }
    if (name === "agent-adapter-save") {
      const spec = RND.buildAdapterSpecFromForm();
      if (!spec.app || !spec.process) {
        toast("显示名和进程名不能为空");
        return true;
      }
      try {
        const msg = await I.invoke("agent_adapter_save", { spec });
        toast(String(msg || "已保存"));
        S.agentAdapters.formOpen = false;
        S.agentAdapters.advOpen = false;
        S.agentAdapters.testMsg = "";
        S.agentAdapters.form = blankForm();
        await loadAgentHooks();
        renderPage();
      } catch (e) {
        S.agentAdapters.testMsg = `保存失败：${e && e.message ? e.message : e}`;
        renderPage();
      }
      return true;
    }

    /* ── 实时探测仪：展开 / 收起诊断详情 ── */
    if (name === "agent-diag-toggle") {
      const open = !S.agentAdapters.diagOpen[d.key];
      S.agentAdapters.diagOpen[d.key] = open;
      if (!open) stopDiagPoll(d.key);
      renderPage(); // renderPage 会为仍展开的条目重启轮询
      return true;
    }
    if (name === "agent-icon-refresh") {
      const entry = findRow(d.key);
      if (!entry) return true;
      try {
        const msg = await I.invoke("agent_icon_refresh", { app: entry.app });
        toast(String(msg || "已重新抽图"));
        await loadAgentRegistry();
        await refreshDiag(d.key);
      } catch (e) {
        toast("重新抽图失败：当前后端版本可能不支持 agent_icon_refresh");
      }
      return true;
    }
    if (name === "agent-icon-set") {
      const entry = findRow(d.key);
      if (!entry) return true;
      const pathEl = document.getElementById("agIconPath-" + d.key);
      const dataEl = document.getElementById("agIconDataUrl-" + d.key);
      const path = pathEl ? pathEl.value.trim() : "";
      const dataUrl = dataEl ? dataEl.value.trim() : "";
      try {
        // 参数名与 Rust 命令签名对齐（契约 §2.5：data_url）
        const msg = await I.invoke("agent_icon_set", { app: entry.app, path: path || null, data_url: dataUrl || null });
        toast(String(msg || "图标已更新"));
        await loadAgentRegistry();
        await refreshDiag(d.key);
      } catch (e) {
        toast("更换图标失败：当前后端版本可能不支持 agent_icon_set");
      }
      return true;
    }

    /* ── 空闲 vs 生成 · UIA 差分嗅探向导 ── */
    if (name === "agent-uia-idle" || name === "agent-uia-busy") {
      persistFormInputs();
      const app = (readVal("agApp") || S.agentAdapters.form.app || "").trim();
      if (!app) {
        toast("先填显示名或进程名");
        return true;
      }
      try {
        const snap = await I.invoke("agent_uia_sample", { app });
        if (!snap) {
          S.agentAdapters.uia.msg = "没抓到窗口控件（窗口未打开？）";
        } else {
          S.agentAdapters.uia[name === "agent-uia-idle" ? "idle" : "busy"] = snap;
          S.agentAdapters.uia.msg = `${name === "agent-uia-idle" ? "已采样空闲态" : "已采样生成态"}（${(snap.controls || []).length} 个控件）`;
        }
      } catch (e) {
        S.agentAdapters.uia.msg = "采样失败：当前后端版本可能不支持 agent_uia_sample";
      }
      renderPage();
      return true;
    }
    if (name === "agent-uia-diff") {
      const app = (readVal("agApp") || S.agentAdapters.form.app || "").trim();
      if (!app) {
        toast("先填显示名或进程名");
        return true;
      }
      if (!S.agentAdapters.uia.idle || !S.agentAdapters.uia.busy) {
        S.agentAdapters.uia.msg = "请先分别采样「空闲态」和「生成态」两份快照";
        renderPage();
        return true;
      }
      /* 差分前先把当前表单输入存回状态，避免采样 / 异步期间填的内容丢失 */
      persistFormInputs();
      try {
        const diff = await I.invoke("agent_uia_diff", {
          app,
          idle: S.agentAdapters.uia.idle,
          busy: S.agentAdapters.uia.busy,
        });
        S.agentAdapters.uia.suggestion = (diff && diff.suggestion) || null;
        if (diff && diff.suggestion) {
          /* 建议规则一键回填：只合并 UIA 相关字段，不覆盖 id/app/process/brand_color 等用户已填项 */
          const suggested = RND.formStateFromSpec({ uia: diff.suggestion, probes: { uia: diff.suggestion } });
          const uiaPatch = {};
          UIA_MERGE_KEYS.forEach((k) => {
            uiaPatch[k] = suggested[k];
          });
          S.agentAdapters.form = { ...S.agentAdapters.form, ...uiaPatch };
        }
        const added = ((diff && diff.added) || []).length;
        const removed = ((diff && diff.removed) || []).length;
        S.agentAdapters.uia.msg = `差分完成：生成态新增 ${added} 个控件、消失 ${removed} 个；建议规则已填入表单，可点「实测」验证。`;
      } catch (e) {
        S.agentAdapters.uia.msg = "差分失败：当前后端版本可能不支持 agent_uia_diff";
      }
      renderPage();
      return true;
    }
    return false;
  }

  B.agentActs = { try: tryAgentAct, stopAllDiagPolls, restartOpenDiagPolls, blankForm, persistFormInputs };
})(window.Atoll);