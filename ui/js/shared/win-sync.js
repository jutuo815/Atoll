/* 独立窗共享：主题 + 语言同步（search / stash / clipbar / pin / onboarding）
 *
 * 背景：岛本体之外的五个独立窗口各自加载一份配置；设置窗 / 岛上改了主题或语言、
 * 或系统深浅色变化时，后端广播 atoll://cfg-changed，各窗必须跟着重拉配置并同步
 * <html data-theme> 与 i18n，避免出现「主条是深色、浮层是浅色」的割裂。
 *
 * 用法：在 ns.js / i18n.js 之后引入本脚本，启动时调用 AtollWinSync.boot()。
 * 配置读取优先走 I.cfg（已加载的窗口，如 onboarding），否则直接 invoke("get_config")。
 */
(function () {
  const T = window.__TAURI__ || null;
  const I = window.Atoll || {};
  const invoke =
    I.invoke || (T && T.core && T.core.invoke ? T.core.invoke : async () => undefined);
  const listen = I.listen || (T && T.event ? T.event.listen.bind(T.event) : null);

  const media =
    typeof window.matchMedia === "function"
      ? window.matchMedia("(prefers-color-scheme: dark)")
      : null;
  let cfgTheme = null;

  const systemTheme = () => (media && media.matches ? "ink" : "porcelain");

  /** 应用主题：显式配置优先，theme=null 跟随系统 */
  function applyTheme(theme) {
    cfgTheme = theme || null;
    document.documentElement.dataset.theme = cfgTheme || systemTheme();
  }

  /** 应用语言：按配置 lang 切换词典并重扫当前 DOM（zh / en / system 由 i18n 解析） */
  function applyLang(cfg) {
    if (!I.i18n) return;
    const lang = cfg && cfg.ui && cfg.ui.lang;
    I.i18n.set(lang);
    I.i18n.apply(document);
  }

  async function readConfig() {
    if (I.cfg && typeof I.cfg.load === "function") {
      await I.cfg.load();
      return I.cfg.get();
    }
    return await invoke("get_config");
  }

  /** 重拉配置并同步主题 / 语言；读不到时保留当前取值，不打断窗口 */
  async function syncFromConfig() {
    let cfg = null;
    try {
      cfg = await readConfig();
    } catch (_) {
      cfg = null;
    }
    applyTheme(cfg && cfg.theme);
    applyLang(cfg);
    return cfg;
  }

  /** 启动：先同步一次，再订阅配置变更与系统深浅色变化 */
  function boot() {
    void syncFromConfig();
    if (listen) {
      listen("atoll://cfg-changed", () => void syncFromConfig()).catch(() => {});
    }
    if (media) {
      media.addEventListener("change", () => {
        if (!cfgTheme) applyTheme(null);
      });
    }
  }

  window.AtollWinSync = { boot, applyTheme, applyLang, syncFromConfig };
})();
