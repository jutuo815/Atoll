/* 双主题（§10）：只切 <html data-theme>，组件里不许出现颜色字面量
 *
 * 优先级：显式传入 > 配置里的 theme > 上次用过的（localStorage）> 跟系统。
 * 配置是权威来源（跟着机器走），localStorage 只是"配置还没读回来之前"的兜底。
 */
(function (I) {
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  const KEY = "Atoll.theme";

  function current() {
    return document.documentElement.dataset.theme || "ink";
  }

  function apply(name) {
    const saved = I.cfg && I.cfg.get().theme;
    const theme = name || saved || localStorage.getItem(KEY) || (media.matches ? "ink" : "porcelain");
    document.documentElement.dataset.theme = theme;
    return theme;
  }

  /** 换主题并记住（写 localStorage + 配置） */
  function set(name) {
    localStorage.setItem(KEY, name);
    apply(name);
    if (I.cfg) I.cfg.save({ theme: name });
    I.log(`theme → ${name}`);
    return name;
  }

  function toggle() {
    return set(current() === "ink" ? "porcelain" : "ink");
  }

  media.addEventListener("change", () => {
    if (!localStorage.getItem(KEY) && !(I.cfg && I.cfg.get().theme)) apply();
  });

  I.theme = { apply, set, toggle, current };
})(window.Atoll);
