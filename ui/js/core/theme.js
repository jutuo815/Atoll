/* 双主题（§10）：只切 <html data-theme>，组件里不许出现颜色字面量
 *
 * 优先级：显式传入 > 配置里的 theme > 上次用过的（localStorage）> 跟系统。
 * 配置是权威来源（跟着机器走）：配置读回来之后 theme = null 就明确表示「跟随系统」，
 * 不再让 localStorage 里的旧选择盖住它。
 */
(function (I) {
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  const KEY = "Atoll.theme";
  const system = () => (media.matches ? "ink" : "porcelain");

  function current() {
    return document.documentElement.dataset.theme || "ink";
  }

  function resolve(name) {
    if (name) return name;
    const loaded = !!(I.cfg && typeof I.cfg.isLoaded === "function" && I.cfg.isLoaded());
    if (loaded) {
      const saved = I.cfg.get().theme;
      return saved || system(); // null = 跟随系统
    }
    return localStorage.getItem(KEY) || system();
  }

  function apply(name) {
    const theme = resolve(name);
    document.documentElement.dataset.theme = theme;
    return theme;
  }

  /** 换主题并记住（写 localStorage + 配置）；传 null / "auto" = 跟随系统 */
  function set(name) {
    const pick = name === "auto" || name === "" ? null : name || null;
    if (pick) {
      localStorage.setItem(KEY, pick);
      document.documentElement.dataset.theme = pick;
    } else {
      // 先改 DOM 再落盘：此时 cfg 里还是旧主题，不能走 resolve()
      localStorage.removeItem(KEY);
      document.documentElement.dataset.theme = system();
    }
    if (I.cfg) I.cfg.save({ theme: pick });
    I.log(`theme → ${pick || "system"}`);
    return pick;
  }

  function toggle() {
    const order = ["ink", "aurora", "porcelain"];
    const next = order[(order.indexOf(current()) + 1) % order.length];
    return set(next);
  }

  media.addEventListener("change", () => {
    const loaded = !!(I.cfg && typeof I.cfg.isLoaded === "function" && I.cfg.isLoaded());
    if (loaded) {
      if (!I.cfg.get().theme) apply();
      return;
    }
    if (!localStorage.getItem(KEY)) apply();
  });

  // 后端托盘主题监听也会广播系统深浅色变化（WebView 自己的 media query 在个别机器上不刷新）
  if (I.listen) {
    I.listen("atoll://system-theme", () => {
      const loaded = !!(I.cfg && typeof I.cfg.isLoaded === "function" && I.cfg.isLoaded());
      if (!loaded || !I.cfg.get().theme) apply();
    });
  }

  I.theme = { apply, set, toggle, current, system };
})(window.Atoll);