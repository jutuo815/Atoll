/* 设置窗 · 新增动作（常规 / dock / 日历 / 剪贴板 / 搜索 / 截图 / 网络 / 数据 / 热键）
 * 命中返回 true（并自行完成渲染与提示），未命中返回 false。 */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;

  const DEF_STASH = B.DEF_STASH;
  const HK_ACTIONS = ["assistant", "clip", "search", "stash", "toggle_island", "toggle_pause", "open_prefs"];

  const clamp = (n, lo, hi) => Math.min(hi, Math.max(lo, Number(n) || lo));

  async function gotoPage(id, ctx) {
    if (!B.isKnownPage(id)) return;
    S.page = id;
    if (id === "agents") await ctx.loadAgentHooks?.();
    if (id === "quota") await ctx.loadQuotaProviders?.();
    ctx.render();
  }

  async function tryExtraAct(name, d, ctx) {
    const { toast, t, isEn, readVal, savePatch, render, renderPage, cfg, ui, wx, clips, searchs, stashc, agentsCfg } = ctx;

    /* ── 导航 ── */
    if (name === "goto-page") return await gotoPage(d.id, ctx), true;
    if (name === "goto-agents-page") return await gotoPage("agents", ctx), true;

    /* ── 常规 ── */
    if (name === "ui-paused") return await savePatch({ ui: { paused: !ui().paused } }), renderPage(), true;
    if (name === "fullscreen-mode") return await savePatch({ ui: { fullscreen_avoid: d.val } }), renderPage(), true;
    if (name === "remember-page") return await savePatch({ ui: { remember_last_page: !ui().remember_last_page } }), renderPage(), true;
    if (name === "wheel-speed") return await savePatch({ ui: { wheel_speed: d.val } }), renderPage(), true;

    /* ── 天气 ── */
    if (name === "wx-unit") return await savePatch({ weather: { unit: d.val } }), renderPage(), true;
    if (name === "wx-alert") return await savePatch({ weather: { alert_notify: !wx().alert_notify } }), renderPage(), true;
    if (name === "wx-refresh-interval") return await savePatch({ weather: { refresh_min: Number(d.val) || 60 } }), renderPage(), true;

    /* ── 日历 ── */
    if (name === "cal-week-start") return await savePatch({ calendar: { week_start: d.val } }), renderPage(), true;
    if (name === "cal-lunar") return await savePatch({ calendar: { show_lunar: !f.calCfg().show_lunar } }), renderPage(), true;
    if (name === "cal-terms") return await savePatch({ calendar: { show_terms: !f.calCfg().show_terms } }), renderPage(), true;
    if (name === "cal-holidays") return await savePatch({ calendar: { show_holidays: !f.calCfg().show_holidays } }), renderPage(), true;
    if (name === "cal-view") return await savePatch({ calendar: { view: d.val } }), renderPage(), true;

    /* ── 剪贴板 ── */
    if (name === "stash-clear") {
      await I.invoke("stash_clear", { keepPinned: false });
      toast(isEn() ? "Clipboard history cleared" : "剪贴板历史已清空");
      renderPage();
      return true;
    }
    if (name === "open-data-dir") {
      // 后端只认 config/shots/stash/exports/logs/空；"data_dir" 表示根数据目录（空串）
      const sub = !d.sub || d.sub === "data_dir" ? "" : d.sub;
      await I.invoke("open_data_dir", { sub });
      return true;
    }

    /* ── 搜索 ── */
    if (name === "search-app-action") return await savePatch({ search: { ...searchs(), app_action: d.val } }), renderPage(), true;
    if (name === "search-rebuild") {
      try {
        await I.invoke("search_rebuild");
        S.searchIndexStatus = (await I.invoke("search_index_status")) || null;
        toast(isEn() ? "Index rebuilt" : "索引已重建");
      } catch (e) {
        toast(String(e && e.message ? e.message : e));
      }
      renderPage();
      return true;
    }

    /* ── 截图 ── */
    if (name === "clip-format") return await savePatch({ clip: { ...clips(), format: d.val } }), renderPage(), true;
    if (name === "clip-auto-save") return await savePatch({ clip: { ...clips(), auto_save: !clips().auto_save } }), renderPage(), true;
    if (name === "clip-open-dir") {
      await I.invoke("clip_open_dir").catch(() => {});
      return true;
    }

    /* ── Agent 接入与提醒 ── */
    if (name === "bridge-port-save") {
      const port = clamp(readVal("agentBridgePort"), 1024, 65535);
      await savePatch({ agents: { ...agentsCfg(), bridge_port: port } });
      toast(isEn() ? "Port saved; restart Atoll to take effect" : "端口已保存，重启 Atoll 后生效");
      renderPage();
      return true;
    }
    if (name === "agent-sound-min-save") {
      const secs = clamp(readVal("agentSoundMin"), 5, 600);
      await savePatch({ agents: { ...agentsCfg(), sound_min_secs: secs } });
      toast(savedMsg2(isEn));
      renderPage();
      return true;
    }
    if (name === "agent-quiet-hours") return await savePatch({ agents: { ...agentsCfg(), quiet_hours: !agentsCfg().quiet_hours } }), renderPage(), true;
    if (name === "ast-open") {
      I.invoke("assistant_open", { seed: "" }).catch(() => {});
      return true;
    }
    if (name === "ast-voice") {
      const a = f.assistantCfg ? f.assistantCfg() : (f.cfg().assistant || {});
      await savePatch({ assistant: { ...a, voice_remind: a.voice_remind === false } });
      renderPage();
      return true;
    }
    if (name === "ast-save") {
      const a = f.assistantCfg ? f.assistantCfg() : (f.cfg().assistant || {});
      const provider = readVal("astProvider") || a.provider || "magpie";
      const base_url = readVal("astBaseUrl") || a.base_url || "";
      const model = readVal("astModel");
      const rawKey = readVal("astApiKey");
      const api_key = rawKey || a.api_key || "";
      await savePatch({ assistant: { ...a, provider, base_url, model, api_key } });
      toast(savedMsg2(isEn));
      renderPage();
      return true;
    }
    if (name === "ast-clear-key") {
      const a = f.assistantCfg ? f.assistantCfg() : (f.cfg().assistant || {});
      await savePatch({ assistant: { ...a, api_key: "" } });
      const el = document.getElementById("astApiKey");
      if (el) el.value = "";
      toast(isEn() ? "API key cleared" : "已清除 API Key");
      renderPage();
      return true;
    }
    if (name === "agent-sound-mode") return await savePatch({ agents: { ...agentsCfg(), sound_mode: d.val === "chime" ? "chime" : "tts" } }), renderPage(), true;
    if (name === "agent-tts-rate") return await savePatch({ agents: { ...agentsCfg(), tts_rate: clamp(d.val, -50, 50) } }), renderPage(), true;
    if (name === "agent-tts-preview") {
      const a = agentsCfg();
      const v = readVal("agentTtsVoice") || a.tts_voice || "zh-CN-XiaoxiaoNeural";
      const r = Number(a.tts_rate) || 0;
      toast(isEn() ? "Playing Microsoft voice…" : "正在试听微软在线语音…");
      if (I.notifySound && I.notifySound.preview) {
        I.notifySound.preview(v, r).then((ok) => {
          if (!ok) toast(isEn() ? "Online voice unavailable, fell back to local" : "微软在线语音暂不可用，已回退本地语音");
        });
      }
      return true;
    }

    /* ── 额度 ── */
    if (name === "quota-refresh") return await savePatch({ quota: { ...f.quotaCfg(), refresh_secs: Number(d.val) || 30 } }), renderPage(), true;
    if (name === "quota-display-mode") return await savePatch({ quota: { ...f.quotaCfg(), display_mode: d.val } }), renderPage(), true;
    if (name === "quota-alert") return await savePatch({ quota: { ...f.quotaCfg(), alert_enabled: !f.quotaCfg().alert_enabled } }), renderPage(), true;
    if (name === "quota-forecast") return await savePatch({ quota: { ...f.quotaCfg(), forecast_warn: !f.quotaCfg().forecast_warn } }), renderPage(), true;
    if (name === "quota-export-diag") {
      try {
        const r = await I.invoke("quota_export_diagnostics");
        S.quotaExportPath = (r && r.path) || String(r || "");
        toast(S.quotaExportPath || (isEn() ? "Diagnostics exported" : "诊断包已导出"));
      } catch (e) {
        toast(String(e && e.message ? e.message : e));
      }
      renderPage();
      return true;
    }
    /* 清理区：清额度缓存 */
    if (name === "quota-cache-clear") {
      await I.invoke("quota_refresh");
      toast(isEn() ? "Quota cache cleared" : "额度缓存已清空");
      renderPage();
      return true;
    }

    /* ── 网络与更新 ── */
    if (name === "updates-auto-check") return await savePatch({ updates: { ...cfg().updates, auto_check: !f.updatesCfg().auto_check } }), renderPage(), true;
    if (name === "update-check") {
      S.updateState = { busy: true, text: t("set.net.checking"), ok: null, res: null };
      renderPage();
      try {
        const r = await I.invoke("update_check", { url: readVal("updateManifestUrl") || null });
        S.updateState = {
          busy: false, ok: true, res: r,
          text: r.has_update
            ? `发现新版本 v${r.latest}（当前 v${r.current}）`
            : `已是最新版本 v${r.current}（清单版本 v${r.latest}）`,
        };
      } catch (e) {
        S.updateState = { busy: false, ok: false, res: null, text: String(e && e.message ? e.message : e) };
      }
      renderPage();
      return true;
    }
    if (name === "update-apply") {
      if (!(S.updateState.res && S.updateState.res.has_update)) return toast(isEn() ? "Check for updates first" : "先点「检查更新」");
      S.updateState = { ...S.updateState, busy: true, text: "正在下载并校验安装包…" };
      renderPage();
      try {
        const msg = await I.invoke("update_apply", { url: readVal("updateManifestUrl") || null });
        S.updateState = { busy: false, ok: true, text: String(msg || "已开始更新"), res: S.updateState.res };
        toast(String(msg || "已开始更新"));
      } catch (e) {
        S.updateState = { busy: false, ok: false, res: S.updateState.res, text: String(e && e.message ? e.message : e) };
      }
      renderPage();
      return true;
    }
    if (name === "open-releases") {
      await I.invoke("open_url", { url: "https://github.com/jutuo815/Atoll/releases" });
      return true;
    }
    if (name === "open-url") {
      await I.invoke("open_url", { url: d.url });
      return true;
    }

    /* ── 数据与隐私 ── */
    if (name === "log-level") return await savePatch({ log_level: d.val }), renderPage(), true;
    if (name === "config-export") {
      const r = await I.invoke("config_export", { includeSecrets: false });
      toast((r && r.path) || String(r || (isEn() ? "Config exported" : "配置已导出")));
      return true;
    }
    if (name === "config-backup") {
      const r = await I.invoke("config_backup");
      toast((r && r.path) || String(r || (isEn() ? "Backup created" : "备份已创建")));
      return true;
    }
    if (name === "config-import") {
      const path = readVal("configImportPath") || null;
      await I.invoke("config_import", { path });
      await I.cfg.load();
      toast(isEn() ? "Config imported" : "配置已导入");
      render();
      return true;
    }
    if (name === "config-restore") {
      const path = readVal("configRestorePath") || null;
      await I.invoke("config_restore", { path });
      await I.cfg.load();
      toast(isEn() ? "Restored from backup" : "已从备份恢复");
      render();
      return true;
    }
    if (name === "diagnostics-export") {
      const r = await I.invoke("diagnostics_export");
      toast((r && r.path) || String(r || (isEn() ? "Diagnostics exported" : "诊断包已导出")));
      return true;
    }
    if (name === "log-copy") {
      const lines = await I.invoke("logs_tail", { lines: 200 });
      S.logsPreview = Array.isArray(lines) ? lines.join("\n") : String(lines || "");
      if (S.logsPreview) await I.invoke("clip_set_text", { text: S.logsPreview });
      toast(t("msg.copied"));
      renderPage();
      return true;
    }
    if (name === "log-open") {
      await I.invoke("log_open");
      return true;
    }
    if (name === "shots-clear") {
      await I.invoke("shots_clear");
      toast(isEn() ? "Screenshots cleared" : "截图已清空");
      renderPage();
      return true;
    }
    if (name === "config-reset-all") {
      await I.invoke("config_reset_all");
      await I.cfg.load();
      toast(isEn() ? "All settings reset" : "全部设置已重置");
      render();
      return true;
    }

    /* ── 热键 ── */
    if (name === "hk-record") {
      S.recording = d.id;
      renderPage();
      return true;
    }
    if (name === "hk-clear") {
      S.hotkeyDraft[d.id] = "";
      return tryExtraAct("hotkeys-apply", {}, ctx);
    }
    if (name === "hotkeys-apply") {
      const HK = f.hotkeysCfg();
      const next = {};
      for (const a of HK_ACTIONS) {
        const v = (S.hotkeyDraft[a] != null ? S.hotkeyDraft[a] : HK[a]) || "";
        if (v && !f.validHotkey(v)) {
          toast(`${isEn() ? "Bad hotkey: " : "热键写法不对："}${v}`);
          return true;
        }
        next[a] = v;
      }
      await savePatch({
        hotkeys: next,
        clip: { ...clips(), hotkey: next.clip },
        search: { ...searchs(), hotkey: next.search },
        stash: { ...DEF_STASH, ...stashc(), hotkey: next.stash },
      });
      S.hotkeyDraft = {};
      try {
        const r = await I.invoke("hotkeys_reapply");
        S.hotkeys.items = (r && r.items) || [];
      } catch (_) {}
      const bad = (S.hotkeys.items || []).filter((x) => x.configured && !x.ok);
      if (bad.length) {
        toast(`热键冲突：${bad.map((x) => `${x.label}(${x.configured})`).join("、")}`);
      } else {
        toast(isEn() ? "Hotkeys applied" : "热键已生效");
      }
      renderPage();
      return true;
    }
    if (name === "hotkeys-reset") {
      const sub = await I.invoke("config_page_defaults", { page: "hotkeys" });
      if (sub && typeof sub === "object") await I.cfg.save(sub);
      await I.cfg.load();
      S.hotkeyDraft = {};
      S.recording = null;
      try {
        const r = await I.invoke("hotkeys_status");
        if (r && r.items) S.hotkeys = r;
      } catch (_) {}
      toast(t("msg.defaults_restored"));
      render();
      return true;
    }

    /* ── 恢复本页默认值 ── */
    if (name === "page-defaults") {
      const sub = await I.invoke("config_page_defaults", { page: d.page });
      if (sub && typeof sub === "object") await I.cfg.save(sub);
      await I.cfg.load();
      if (d.page === "hotkeys") {
        S.hotkeyDraft = {};
        S.recording = null;
        try {
          const r = await I.invoke("hotkeys_status");
          if (r && r.items) S.hotkeys = r;
        } catch (_) {}
      }
      toast(t("msg.defaults_restored"));
      render();
      return true;
    }

    return false;
  }

  function savedMsg2(isEn) {
    return isEn() ? "Saved" : "已保存";
  }

  /** change 落盘：命中返回 true */
  async function tryExtraChanged(key, val, el, ctx) {
    const { savePatch, readVal, cfg, clips, searchs, stashc, agentsCfg } = ctx;

    if (key === "monitor") {
      await savePatch({ window: { monitor: String(val || "") || null } });
      return true;
    }
    if (key === "hover-expand") {
      const ms = clamp(val, 60, 600);
      await savePatch({ ui: { hover_expand_ms: ms } });
      return true;
    }
    if (key === "hover-switch") {
      const ms = clamp(val, 0, 300);
      await savePatch({ ui: { hover_switch_ms: ms } });
      return true;
    }
    if (key === "bridge-port") {
      const port = clamp(val, 1024, 65535);
      await savePatch({ agents: { ...agentsCfg(), bridge_port: port } });
      ctx.toast && ctx.toast(ctx.isEn && ctx.isEn() ? "Port saved; restart Atoll to take effect" : "端口已保存，重启 Atoll 后生效");
      return true;
    }
    if (key === "agent-sound-min") {
      const secs = clamp(val, 5, 600);
      await savePatch({ agents: { ...agentsCfg(), sound_min_secs: secs } });
      return true;
    }
    if (key === "notify-event") {
      const list = new Set(agentsCfg().notify_events || []);
      el.checked ? list.add(d0(el)) : list.delete(d0(el));
      await savePatch({ agents: { ...agentsCfg(), notify_events: [...list] } });
      return true;
    }
    if (key === "quiet-start" || key === "quiet-end") {
      const field = key === "quiet-start" ? "quiet_start" : "quiet_end";
      await savePatch({ agents: { ...agentsCfg(), [field]: String(val || "") } });
      return true;
    }
    if (key === "tts-voice") {
      await savePatch({ agents: { ...agentsCfg(), tts_voice: String(val || "zh-CN-XiaoxiaoNeural") } });
      return true;
    }
    if (key === "ast-provider") {
      const a = f.assistantCfg ? f.assistantCfg() : (f.cfg().assistant || {});
      const p = (f.AST_PROVIDERS || []).find((x) => x.v === val);
      const nextBase = val === "magpie"
        ? (clips().gw_base || (p && p.base) || "http://127.0.0.1:3425/v1")
        : (p && p.base) || a.base_url || "";
      const nextModel = val === "magpie"
        ? (clips().gw_model || "")
        : (p && p.model != null ? p.model : a.model || "");
      await savePatch({ assistant: { ...a, provider: String(val || "magpie"), base_url: nextBase, model: nextModel } });
      ctx.renderPage && ctx.renderPage();
      return true;
    }
    if (key === "alert-percent") {
      await savePatch({ quota: { ...f.quotaCfg(), alert_percent: clamp(val, 1, 100) } });
      return true;
    }
    if (key === "stash-max-text") {
      await savePatch({ stash: { ...DEF_STASH, ...stashc(), max_text_mb: Number(val) || 4 } });
      return true;
    }
    if (key === "stash-max-image") {
      await savePatch({ stash: { ...DEF_STASH, ...stashc(), max_image_mb: Number(val) || 10 } });
      return true;
    }
    if (key === "stash-max-storage") {
      await savePatch({ stash: { ...DEF_STASH, ...stashc(), max_storage_gb: Number(val) || 2 } });
      return true;
    }
    if (key === "stash-capture-type") {
      const list = new Set(stashc().capture_types || ["text", "image", "file"]);
      el.checked ? list.add(d0(el)) : list.delete(d0(el));
      await savePatch({ stash: { ...DEF_STASH, ...stashc(), capture_types: [...list] } });
      return true;
    }
    if (key === "search-scope") {
      const list = new Set(searchs().scope || ["files", "apps", "stash", "ocr"]);
      el.checked ? list.add(d0(el)) : list.delete(d0(el));
      await savePatch({ search: { ...searchs(), scope: [...list] } });
      return true;
    }
    if (key === "search-max-results") {
      await savePatch({ search: { ...searchs(), max_results: clamp(val, 5, 50) } });
      return true;
    }
    if (key === "clip-save-dir") {
      await savePatch({ clip: { ...clips(), save_dir: String(val || "").trim() } });
      return true;
    }
    if (key === "clip-keep-count") {
      await savePatch({ clip: { ...clips(), keep_count: clamp(val, 5, 500) } });
      return true;
    }
    if (key === "clip-ocr-lang") {
      await savePatch({ clip: { ...clips(), ocr_lang: String(val || "zh-en") } });
      return true;
    }
    if (key === "hk-input") {
      S.hotkeyDraft[el.dataset.id] = String(val || "");
      return true;
    }
    if (key === "search-exclude") {
      const dirs = String(val || "").split(/\n/).map((s) => s.trim()).filter(Boolean);
      await savePatch({ search: { ...searchs(), exclude_dirs: dirs } });
      return true;
    }
    if (key === "update-url") {
      const u = String(val || "").trim();
      if (u && !/^https?:\/\/.+/i.test(u)) return true;
      await savePatch({ updates: { ...(cfg().updates || {}), manifest_url: u } });
      return true;
    }
    return false;
  }

  function d0(el) {
    return el.dataset.v || "";
  }

  B.extraActs = { try: tryExtraAct };
  B.extraChanged = { try: tryExtraChanged };
})(window.Atoll);
