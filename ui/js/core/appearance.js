/* 全局外观（V3）：字体 / 字号 / 缩放 / 圆角 —— 改完实时生效，不用重启
 *
 * 实现：
 *   · 字体、字号、圆角 → 写到 <html> 的 CSS 变量 / data-radius，两份窗口同一套 CSS 立即变；
 *   · 缩放 → 调后端 set_window_zoom（页面级 zoom），窗口尺寸由壳按 zoom 倍数换算；
 *   · 任何窗口收到 atoll://cfg-changed 都会重新 apply()。
 */
(function (I) {
  const FONTS = {
    system:
      '"Segoe UI Variable Text", "HarmonyOS Sans SC", "Microsoft YaHei UI", "PingFang SC", "Noto Sans SC", sans-serif',
    harmony:
      '"HarmonyOS Sans SC", "HarmonyOS Sans", "Segoe UI Variable Text", "Microsoft YaHei UI", sans-serif',
    sourcehan:
      '"Source Han Sans SC", "Noto Sans SC", "思源黑体 CN", "Microsoft YaHei UI", sans-serif',
    yahei: '"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI Variable Text", sans-serif',
    mono: '"JetBrains Mono", "Cascadia Code", "Consolas", "HarmonyOS Sans SC", ui-monospace, monospace',
  };

  let zoom = 1;

  function clamp(n, lo, hi) {
    return Math.min(hi, Math.max(lo, n));
  }

  function familyOf(key) {
    const k = String(key || "system").trim();
    if (FONTS[k]) return FONTS[k];
    if (!k) return FONTS.system;
    // 自定义字体名：加引号并接系统兜底
    return `"${k.replace(/"/g, "")}", ${FONTS.system}`;
  }

  function apply() {
    const cfg = (I.cfg && I.cfg.get && I.cfg.get()) || {};
    const ap = cfg.appearance || {};
    const root = document.documentElement;
    root.style.setProperty("--app-font", familyOf(ap.font));
    const fs = clamp(Number(ap.font_size) || 14, 11, 18);
    root.style.setProperty("--app-font-size", `${fs}px`);
    zoom = clamp(Number(ap.scale) || 1, 0.8, 1.3);
    root.style.setProperty("--app-scale", String(zoom));
    root.dataset.radius = ap.radius === "square" ? "square" : "round";
    if (I.invoke) {
      I.invoke("set_window_zoom", { scale: zoom }).catch(() => {});
    }
    return { font: ap.font || "system", fontSize: fs, zoom, radius: root.dataset.radius };
  }

  I.appearance = {
    apply,
    zoom: () => zoom,
    fonts: FONTS,
  };
})(window.Atoll);