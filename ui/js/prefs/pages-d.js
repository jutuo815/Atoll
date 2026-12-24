/* 设置窗 · 分组页渲染（热键 / 网络与更新 / 数据与隐私 / 关于） */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;

  const cfg = f.cfg, clips = f.clips, searchs = f.searchs, stashc = f.stashc, updatesCfg = f.updatesCfg,
    row = f.row, seg = f.seg, sw = f.sw, chip = f.chip, num = f.num,
    esc = f.esc, t = f.t, isEn = f.isEn;

  const HK_ACTIONS = ["clip", "search", "stash", "toggle_island", "toggle_pause", "open_prefs"];

  function legacyHotkey(action) {
    if (action === "clip") return clips().hotkey;
    if (action === "search") return searchs().hotkey;
    if (action === "stash") return stashc().hotkey;
    return "";
  }

  /* ── 热键页 ──────────────────────────────────────────────────── */
  function pageHotkeys() {
    const hk = f.hotkeysCfg();
    const hkItems = (S.hotkeys && S.hotkeys.items) || [];
    const badge = (id) => {
      const h = hkItems.find((x) => x.id === id);
      if (!h) return "";
      // 空串 = 未绑定（新动作默认如此），不是注册失败，别标红
      if (!h.configured && !h.key) return `<span class="dim">${esc(isEn() ? "Unbound" : "未绑定")}</span>`;
      if (!h.ok) return `<span class="dim" style="color:var(--st-err)">${esc(h.error || "未注册")}</span>`;
      if (h.fallback_from) return `<span class="dim" style="color:var(--st-warn)">${esc(h.fallback_from)} → ${esc(h.key)}</span>`;
      return `<span class="dim" style="color:var(--st-run)">✓</span>`;
    };
    const rows = HK_ACTIONS.map((action) => {
      const val = hk[action] || legacyHotkey(action) || "";
      const recording = S.recording === action;
      const draft = S.hotkeyDraft[action] != null ? S.hotkeyDraft[action] : val;
      const control = `<span class="set-val hk-row">
        <code class="hk-key ${recording ? "recording" : ""}">${draft ? esc(draft) : esc(t("set.hk.empty"))}</code>
        <button class="chip mini ${recording ? "on" : ""}" data-act="hk-record" data-id="${action}">${
          recording ? esc(t("set.hk.recording")) : esc(t("set.hk.record"))
        }</button>
        <button class="chip mini" data-act="hk-clear" data-id="${action}">${esc(t("set.hk.clear"))}</button>
      </span>`;
      return row(
        t("set.hk.action." + action),
        badge(action),
        control,
        { k: "hotkeys." + action, kw: "hotkey 热键 快捷键 shortcut " + action }
      );
    }).join("");

    const manual = HK_ACTIONS.map((action) => {
      const val = hk[action] || legacyHotkey(action) || "";
      return `<div class="set-form">
        <label class="dim" style="flex:0 0 110px">${esc(t("set.hk.action." + action))}</label>
        <input class="set-in grow" data-change="hk-input" data-id="${action}" value="${esc(val)}" placeholder="Ctrl+Alt+P" />
      </div>`;
    }).join("");

    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.hotkeys"))}</div>
      <div class="set-hint">${esc(isEn() ? "Press Record, then press the combo. Esc cancels recording." : "点击录制后按下组合键；Esc 取消录制。")}</div>
      <div class="set-card">
        ${rows}
        <div class="set-form" style="justify-content:flex-end">
          <button class="chip on" data-act="hotkeys-apply">${esc(t("btn.apply_hk"))}</button>
        </div>
      </div>
      <details class="set-card">
        <summary class="set-h" style="cursor:pointer">${esc(t("set.hk.advanced"))}</summary>
        <div class="set-form" style="flex-direction:column;gap:8px;padding-top:8px">${manual}</div>
      </details>
    </div>`;
  }

  /* ── 网络与更新页 ─────────────────────────────────────────────── */
  function pageNetwork() {
    const u = updatesCfg();
    const upd = S.updateState;
    const res = upd.res || {};
    const hasUpdate = !!res.has_update;
    const proxy = f.cfg().proxy_url || "";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.network"))}</div>
      <div class="set-card">
        ${f.ctlRow(
          { k: "proxy_url", title: t("set.proxy"), desc: "", kw: "proxy 代理 网络 端口 7890" },
          t("set.proxy"), "",
          `<div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="proxyUrl" data-change="proxy-url" value="${esc(proxy)}" placeholder="http://127.0.0.1:7890" />
            <button class="chip" data-act="net-probe">${esc(t("set.probe"))}</button>
          </div>`
        )}
        <div class="set-sub" id="netProbeOut">${esc(S.netProbe && S.netProbe.text ? String(S.netProbe.text) : (S.quotaProviders.proxy ? String(S.quotaProviders.proxy) : ""))}</div>
      </div>
      <div class="set-card">
        <div class="set-h">${esc(isEn() ? "Updates" : "更新")}</div>
        ${row(t("set.net.auto_check"), t("set.net.auto_check.desc"), sw("updates-auto-check", !!u.auto_check), {
          k: "auto_check", kw: "update 更新 自动检查 check auto",
        })}
        ${f.ctlRow(
          { k: "manifest_url", title: t("set.net.manifest"), desc: t("set.net.manifest.desc"), kw: "manifest 清单 更新地址 url update" },
          t("set.net.manifest"), t("set.net.manifest.desc"),
          `<div class="set-form" style="flex-basis:100%">
            <input class="set-in grow" id="updateManifestUrl" data-change="update-url" value="${esc(u.manifest_url || "")}" placeholder="https://…/releases/latest" />
          </div>`
        )}
        ${row(
          t("set.net.check"), "",
          `<span class="set-val">
            <button class="chip" data-act="update-check" ${upd.busy ? "disabled" : ""}>${esc(upd.busy ? t("set.net.checking") : t("set.net.check"))}</button>
            <button class="chip on" data-act="update-apply" ${hasUpdate ? "" : "disabled"}>${esc(t("set.net.apply"))}</button>
            <button class="chip" data-act="open-releases">${esc(t("set.net.releases"))}</button>
          </span>`,
          { k: "update_check", kw: "update 检查 更新 安装 apply releases 下载" }
        )}
        ${upd.text ? `<div class="set-sub">${esc(upd.text)}</div>` : ""}
        <div class="set-sub" style="color:var(--t3)">${esc(t("set.net.auto_download_off"))}</div>
      </div>
    </div>`;
  }

  /* ── 数据与隐私页 ──────────────────────────────────────────────── */
  function pageData() {
    const paths = S.dataPaths || {};
    const logLevel = cfg().log_level || "info";
    const logPreview = S.logsPreview
      ? `<pre class="set-log">${esc(S.logsPreview)}</pre>`
      : `<div class="set-sub">${esc(t("set.data.log_preview"))}</div>`;
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.data"))}</div>
      <div class="set-card">
        ${f.ctlRow(
          { k: "data_dir", title: t("set.data.dir"), desc: "", kw: "data dir 配置 目录 path" },
          t("set.data.dir"), "",
          `<div class="set-form">
            <span class="dim" style="flex:1">${esc(paths.data_dir || "—")}</span>
            <button class="chip" data-act="open-data-dir" data-sub="data_dir">${esc(t("set.data.open"))}</button>
          </div>`
        )}
        ${row(
          t("set.data.log_level"),
          "",
          seg("log-level", logLevel, [
            { v: "error", label: t("set.data.log_level.error") },
            { v: "info", label: t("set.data.log_level.info") },
            { v: "debug", label: t("set.data.log_level.debug") },
          ]),
          { k: "log_level", kw: "log level 日志 级别 error info debug" }
        )}
        ${row(t("set.data.export"), "", `<button class="chip" data-act="config-export">${esc(t("set.data.export"))}</button>`, { k: "config_export", kw: "export 导出 配置 凭据 config" })}
        ${row(t("set.data.backup"), "", `<button class="chip" data-act="config-backup">${esc(t("set.data.backup"))}</button>`, { k: "config_backup", kw: "backup 备份 配置 config" })}
        ${f.ctlRow(
          { k: "config_import", title: t("set.data.import"), desc: t("set.data.import_path"), kw: "import 导入 配置 备份 restore" },
          t("set.data.import"), t("set.data.import_path"),
          `<div class="set-form">
            <input class="set-in grow" id="configImportPath" placeholder="…" />
            <button class="chip danger" data-act="config-import">${esc(t("set.data.import"))}</button>
          </div>`
        )}
        ${f.ctlRow(
          { k: "config_restore", title: t("set.data.restore"), desc: t("set.data.import_path"), kw: "restore 恢复 备份 配置 backup" },
          t("set.data.restore"), t("set.data.import_path"),
          `<div class="set-form">
            <input class="set-in grow" id="configRestorePath" placeholder="…" />
            <button class="chip danger" data-act="config-restore">${esc(t("set.data.restore"))}</button>
          </div>`
        )}
        ${row(t("set.data.diag"), "", `<button class="chip" data-act="diagnostics-export">${esc(t("set.data.diag"))}</button>`, { k: "diagnostics_export", kw: "diagnostics 诊断 导出 包 export" })}
      </div>
      <div class="set-card">
        <div class="set-h">${esc(t("set.data.log_preview"))}</div>
        ${logPreview}
        ${row(
          t("set.data.copy_log"), "",
          `<span class="set-val">
            <button class="chip" data-act="log-copy">${esc(t("set.data.copy_log"))}</button>
            <button class="chip" data-act="log-open">${esc(t("set.data.open_log"))}</button>
          </span>`,
          { k: "logs", kw: "log 日志 查看 复制 打开 logs tail" }
        )}
      </div>
      <div class="set-card">
        <div class="set-h">${esc(t("set.data.cleanup"))}</div>
        ${row(t("set.data.clear_stash"), "", `<button class="chip danger" data-act="stash-clear">${esc(t("set.data.clear_stash"))}</button>`, { k: "stash_clear", kw: "clipboard 剪贴板 中转站 清空 历史 clear" })}
        ${row(t("set.data.clear_shots"), "", `<button class="chip danger" data-act="shots-clear">${esc(t("set.data.clear_shots"))}</button>`, { k: "shots_clear", kw: "screenshot 截图 清空 目录 shots" })}
        ${row(t("set.data.clear_quota"), "", `<button class="chip danger" data-act="quota-cache-clear">${esc(t("set.data.clear_quota"))}</button>`, { k: "quota_refresh", kw: "quota 额度 缓存 清空 刷新 cache" })}
        ${row(t("set.search.rebuild"), t("set.search.index_status"), `<button class="chip danger" data-act="search-rebuild">${esc(t("set.search.rebuild"))}</button>`, { k: "search_rebuild", kw: "search 搜索 索引 重建 rebuild index" })}
        ${row(t("set.data.reset_all"), "", `<button class="chip danger" data-act="config-reset-all">${esc(t("set.data.reset_all"))}</button>`, { k: "config_reset_all", kw: "reset 重置 全部 设置 出厂 default" })}
      </div>
    </div>`;
  }

  /* ── 关于页 ────────────────────────────────────────────────────── */
  function pageAbout() {
    const upd = S.updateState;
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
        ${row(t("set.about.version"), "", `<span class="set-val">${esc(S.appVersion ? "v" + S.appVersion : "—")}</span>`, {
          k: "version", kw: "version 版本 about",
        })}
        ${row(t("set.about.config"), "", `<span class="set-val">${esc(S.cfgPath || "—")}</span>`, {
          k: "config_path", kw: "config 配置 文件 路径 path",
        })}
        ${row(t("set.about.onboarding"), "", `<button class="chip" data-act="onboarding-open">${esc(t("set.about.onboarding.open"))}</button>`, { k: "onboarding", kw: "guide 引导 教程 欢迎 onboarding" })}
        ${row(
          t("set.about.update_status"), "",
          `<span class="set-val">
            <span class="dim">${esc(upd.text || t("set.about.updates.manual"))}</span>
            <button class="chip" data-act="goto-page" data-id="network">${esc(t("set.about.goto_network"))}</button>
          </span>`,
          { k: "update_status", kw: "update 更新 版本 状态 network 检查" }
        )}
      </div>
      <div class="set-card">
        ${row(t("set.about.license"), "", `<button class="chip" data-act="open-url" data-url="https://github.com/jutuo815/Atoll/blob/main/LICENSE">${esc(t("set.about.license"))}</button>`, { k: "license", kw: "license 许可 开源 协议" })}
        ${row(t("set.about.repo"), "", `<button class="chip" data-act="open-url" data-url="https://github.com/jutuo815/Atoll">${esc(t("set.about.repo"))}</button>`, { k: "repo", kw: "repo 仓库 github 源码 source" })}
        ${row(t("set.about.issues"), "", `<button class="chip" data-act="open-url" data-url="https://github.com/jutuo815/Atoll/issues">${esc(t("set.about.issues"))}</button>`, { k: "issues", kw: "issues 反馈 问题 报错 bug" })}
      </div>
    </div>`;
  }

  f.renderers = Object.assign(f.renderers || {}, {
    pageHotkeys, pageNetwork, pageData, pageAbout,
  });
})(window.Atoll);
