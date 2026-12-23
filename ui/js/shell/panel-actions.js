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
