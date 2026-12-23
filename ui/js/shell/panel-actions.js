/* Atoll 壳 · 面板内按钮统一接（data-clip / data-go / data-cal-* / retry / more …） */
(function (I) {
  const B = I.__shell;
  const f = B.f;
  const R = B.refs;
  const { pbody } = R;

  pbody.addEventListener("click", async (e) => {
    const openSearch = e.target.closest("[data-open-search]");
    if (openSearch) {
      e.stopPropagation();
      I.invoke("search_open", { q: "" }).catch((err) => I.log(`开搜索窗失败：${err}`));
      return;
    }
    const clipSearch = e.target.closest("[data-search-clip]");
    if (clipSearch) {
      e.stopPropagation();
      try {
        const text = await I.invoke("clip_text");
        await I.invoke("search_open", { q: String(text || "").trim().slice(0, 120) });
      } catch (err) {
        I.log(`搜剪贴板失败：${err}`);
        clipSearch.textContent = "剪贴板里没文字";
        setTimeout(() => (clipSearch.textContent = "搜剪贴板"), 1600);
      }
      return;
    }

    const calShift = e.target.closest("[data-cal-shift]");
    if (calShift) {
      e.stopPropagation();
      try {
        await I.invoke("calendar_shift", { delta: Number(calShift.dataset.calShift) || 0 });
        I.store.refresh("calendar");
      } catch (err) {
        I.log(`日历翻月失败：${err}`);
      }
      return;
    }
    const calReset = e.target.closest("[data-cal-reset]");
    if (calReset) {
      e.stopPropagation();
      try {
        await I.invoke("calendar_reset");
        I.store.refresh("calendar");
      } catch (err) {
        I.log(`日历回今天失败：${err}`);
      }
      return;
    }

    const tmrBtn = e.target.closest("[data-tmr]");
    if (tmrBtn) {
      e.stopPropagation();
      if (!tmrBtn.disabled) {
        if (I.timer && I.timer.act) I.timer.act(tmrBtn.dataset.tmr, tmrBtn.dataset.kind);
      }
      return;
    }

    const modMore = e.target.closest("[data-mod-more]");
    if (modMore) {
      e.stopPropagation();
      f.openModMenu(modMore.dataset.modMore, modMore);
      return;
    }

    const more = e.target.closest("[data-row-more]");
    if (more) {
      e.stopPropagation();
      f.openRowMenu(more.dataset.rowMore, more.closest(".row"));
      return;
    }

    const go = e.target.closest("[data-go]");
    if (go) {
      e.stopPropagation();
      const app = go.dataset.go;
      const need = go.dataset.need || "";
      go.disabled = true;
      if (need.startsWith("mod:")) {
        f.gotoModule(need.slice(4));
        go.disabled = false;
        return;
      }
      go.textContent = "叫窗口…";
      try {
        const msg = await I.invoke("ack_agent", { app, needId: go.dataset.need });
        I.log(`去处理 ${app}：${msg}`);
        go.className = "ok";
        go.textContent = "已切过去";
      } catch (err) {
        I.log(`去处理失败 ${app}：${err}`);
        go.disabled = false;
        go.textContent = "去处理";
      }
      I.store.refresh("agents");
      return;
    }

    const hd = e.target.closest(".hdot[data-health]");
    if (hd) {
      e.stopPropagation();
      f.gotoModule(hd.dataset.health);
      return;
    }

    const appr = e.target.closest("[data-appr-act]");
    if (appr) {
      e.stopPropagation();
      const decision = appr.dataset.apprAct || "fallback";
      if (appr.dataset.apprArmed !== "1") {
        // 二次确认：首次点击只进入待确认态，3 秒内再点一次才真正裁决
        const card0 = appr.closest(".agent-appr-card");
        if (card0) {
          card0.querySelectorAll("[data-appr-act]").forEach((b) => {
            delete b.dataset.apprArmed;
            b.classList.remove("armed");
            if (b.dataset.apprOld) {
              b.textContent = b.dataset.apprOld;
              delete b.dataset.apprOld;
            }
          });
        }
        appr.dataset.apprArmed = "1";
        appr.dataset.apprOld = appr.textContent;
        appr.classList.add("armed");
        appr.textContent =
          decision === "allow" ? "再点一次确认允许" : decision === "deny" ? "再点一次确认拒绝" : "再点一次确认交还";
        appr.title = "二次确认：3 秒内再点一次才生效";
        setTimeout(() => {
          if (appr.isConnected && appr.dataset.apprArmed === "1") {
            delete appr.dataset.apprArmed;
            appr.classList.remove("armed");
            if (appr.dataset.apprOld) {
              appr.textContent = appr.dataset.apprOld;
              delete appr.dataset.apprOld;
            }
          }
        }, 3000);
        return;
      }
      const approvalId = appr.dataset.apprId || "";
      const app = appr.dataset.app || "";
      const pid = appr.dataset.pid ? Number(appr.dataset.pid) : null;
      const project = appr.dataset.project || null;
      const card = appr.closest(".agent-appr-card");
      if (card) card.querySelectorAll("button").forEach((b) => (b.disabled = true));
      try {
        const msg = await I.invoke("resolve_agent_approval", {
          approvalId,
          decision,
          reason: null,
          app,
          pid,
          project,
        });
        I.log(`岛内审批：${msg}`);
      } catch (err) {
        I.log(`岛内审批失败：${err}`);
        if (card) card.querySelectorAll("button").forEach((b) => (b.disabled = false));
      }
      return;
    }

    const openAgentPrefs = e.target.closest("[data-open-agent-prefs]");
    if (openAgentPrefs) {
      e.stopPropagation();
      I.invoke("prefs_open", { page: "agents" }).catch((err) => I.log(`打开 Agent 设置失败：${err}`));
      return;
    }

    const openQuotaPrefs = e.target.closest("[data-open-quota-prefs]");
    if (openQuotaPrefs) {
      e.stopPropagation();
      I.invoke("prefs_open", { page: "quota" }).catch((err) => I.log(`打开额度设置失败：${err}`));
      return;
    }

    const qExport = e.target.closest("[data-quota-export]");
    if (qExport) {
      e.stopPropagation();
      qExport.disabled = true;
      try {
        const r = await I.invoke("quota_export_diagnostics");
        const msg = `诊断已导出（已脱敏）：${(r && r.path) || "本地 diagnostics 目录"}`;
        if (I.toast) I.toast(msg);
        I.log(msg);
      } catch (err) {
        const msg = `导出诊断失败：${err}`;
        if (I.toast) I.toast(msg);
        I.log(msg);
      } finally {
        qExport.disabled = false;
      }
      return;
    }

    const fpBtn = e.target.closest("[data-fp-app]");
    if (fpBtn) {
      e.stopPropagation();
      const app = fpBtn.dataset.fpApp || "";
      const st = fpBtn.dataset.fpState || "";
      const text = fpBtn.dataset.fpText || "";
      fpBtn.disabled = true;
      try {
        await I.invoke("quota_mark_false_positive", { app, state: st, text });
        const msg = `已记录误报：${app}${st ? " · " + st : ""}`;
        if (I.toast) I.toast(msg);
        I.log(msg);
      } catch (err) {
        I.log(`记录误报失败：${err}`);
        fpBtn.disabled = false;
      }
      return;
    }

    const qRefresh = e.target.closest("[data-quota-refresh]");
    if (qRefresh) {
      e.stopPropagation();
      qRefresh.disabled = true;
      qRefresh.textContent = "刷新中…";
      I.invoke("quota_refresh")
        .catch((err) => I.log(`刷新额度失败：${err}`))
        .finally(() => {
          qRefresh.disabled = false;
          qRefresh.textContent = "刷新";
        });
      return;
    }

    const histBtn = e.target.closest("[data-agent-hist-toggle]");
    if (histBtn) {
      e.stopPropagation();
      if (I.toggleAgentHistory) I.toggleAgentHistory();
      I.invoke("refresh_module", { id: "agents" }).catch(() => {});
      return;
    }

    const subRow = e.target.closest(".agent-sub-row");
    if (subRow) {
      e.stopPropagation();
      const app = subRow.dataset.app || "";
      const pid = subRow.dataset.pid ? Number(subRow.dataset.pid) : null;
      const project = subRow.dataset.project || null;
      if (app) {
        I.invoke("focus_agent_session", { app, pid, project })
          .then((msg) => I.log(`精准跳窗：${msg}`))
          .catch((err) => I.log(`精准跳窗失败 ${app}：${err}`));
      }
      return;
    }

    const row = e.target.closest(".agent-row");
    if (row && !e.target.closest("[data-row-act]")) {
      e.stopPropagation();
      if (row.dataset.app) {
        const proj = row.dataset.project || null;
        if (proj) {
          I.invoke("focus_agent_session", { app: row.dataset.app, pid: null, project: proj })
            .then((msg) => I.log(`focus：${msg}`))
            .catch(() => f.focusApp(row.dataset.app));
        } else {
          f.focusApp(row.dataset.app);
        }
      }
      return;
    }

    const retry = e.target.closest("[data-act='retry']");
    if (retry) {
      e.stopPropagation();
      I.store.refresh(retry.dataset.id);
    }
  });
})(window.Atoll);
