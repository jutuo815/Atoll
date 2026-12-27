/* 设置窗 · 额度 / 网络动作（从 control.js 拆出，保持单文件 ≤ 700 行） */
(function (I) {
  const B = I.__prefs;

  /**
   * 处理额度接入 / 展示策略 / 网络代理相关动作。
   * 命中返回 true（并自行完成渲染与提示），未命中返回 false。
   */
  async function tryQuotaAct(name, d, ctx) {
    const { toast, t, isEn, readVal, savePatch, renderPage, quotaSync, agentsCfg, cfg } = ctx;
    if (name === "quota-key-save") {
      const key = readVal(`qk-${d.provider}`);
      if (!key) return toast(t("set.quota.key_empty")), true;
      await I.invoke("quota_set_key", { provider: d.provider, key });
      toast(t("set.quota.key_saved"));
      await quotaSync();
      return true;
    }
    if (name === "quota-key-clear") {
      await I.invoke("quota_set_key", { provider: d.provider, key: "" });
      toast(t("set.quota.key_cleared"));
      await quotaSync();
      return true;
    }
    if (name === "quota-connect") {
      await I.invoke("quota_connect", { app: d.app });
      toast(t("set.quota.opened"));
      await quotaSync();
      return true;
    }
    if (name === "quota-finish") {
      await I.invoke("quota_finish_connect", { app: d.app });
      toast(t("set.quota.connected_done"));
      await quotaSync();
      return true;
    }
    if (name === "quota-disconnect") {
      await I.invoke("quota_disconnect", { provider: d.provider });
      toast(t("set.quota.disconnected"));
      await quotaSync();
      return true;
    }
    if (name === "quota-test-key") {
      const draft = readVal(`qk-${d.provider}`) || "";
      const r = await I.invoke("quota_test_key", { provider: d.provider, key: draft || null });
      B.state.quotaProviders.test = Object.assign({}, B.state.quotaProviders.test || {}, {
        [d.provider]: r || { ok: false, message: "无响应" },
      });
      renderPage();
      toast(r && r.ok ? (isEn() ? "Connected" : "连接成功") : isEn() ? "Test failed, see card" : "测试失败，详见卡片提示");
      return true;
    }
    if (name === "quota-refresh-now") {
      try {
        await I.invoke("quota_refresh");
      } catch (_) {}
      await quotaSync();
      toast(isEn() ? "Quota refreshed" : "已刷新额度");
      return true;
    }
    if (name === "quota-show-all") {
      const ag = agentsCfg();
      const cur = ag.quota_show_all !== false;
      await savePatch({ agents: { ...ag, quota_show_all: !cur } });
      I.invoke("refresh_module", { id: "quota" }).catch(() => {});
      renderPage();
      return true;
    }
    if (name === "net-probe") {
      const url = readVal("proxyUrl");
      const c0 = cfg();
      if (String(url || "").trim() !== String(c0.proxy_url || "").trim()) {
        await savePatch({ proxy_url: String(url || "").trim() });
      }
      const r = (await I.invoke("quota_network_probe", { url: "https://api.openai.com/" })) || {};
      B.state.netProbe = {
        ok: !!r.ok,
        text: `${r.ok ? "可达" : "不可达"} · ${r.detail || ""} · ${r.ms || 0}ms · 代理：${r.proxy || "直连"}（${r.proxy_source || "direct"}）`,
      };
      I.invoke("refresh_module", { id: "quota" }).catch(() => {});
      renderPage();
      return true;
    }
    return false;
  }

  B.quotaActs = { try: tryQuotaAct };
})(window.Atoll);