/* 独立窗共享小工具（无 window.Atoll 依赖，岛内核与独立窗都可加载）
 *
 * 岛内核经 ns.js 已有等价物（I.esc / I.hhmm）；独立窗（search / stash / clip /
 * clipbar / pin / onboarding）不加载 ns.js，统一从这里取，避免每页各抄一份口径漂移。
 * 挂在 window.AtollUtil 上，不污染全局命名空间。
 */
(function () {
  const ESC_MAP = {
    "&": "&amp;",
    "<": "&lt;",
    ">": "&gt;",
    '"': "&quot;",
    "'": "&#39;",
  };

  /** HTML 转义：& < > " ' */
  function esc(s) {
    return String(s ?? "").replace(/[&<>"']/g, (c) => ESC_MAP[c]);
  }

  const pad = (n) => String(n).padStart(2, "0");

  /** UTC 毫秒 → 本地 HH:MM，非法返回 --:-- */
  function hhmm(ms) {
    if (!ms) return "--:--";
    const d = new Date(Number(ms));
    if (Number.isNaN(d.getTime())) return "--:--";
    return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  /** 相对时间：刚刚 / n 分钟前 / n 小时前 / n 天前 / 日期；ms 缺失返回空串 */
  function relTime(ms) {
    if (!ms) return "";
    const d = Date.now() - Number(ms);
    if (!Number.isFinite(d) || d < 0) return "";
    if (d < 60e3) return "刚刚";
    if (d < 3600e3) return `${Math.floor(d / 60e3)} 分钟前`;
    if (d < 86400e3) return `${Math.floor(d / 3600e3)} 小时前`;
    if (d < 30 * 86400e3) return `${Math.floor(d / 86400e3)} 天前`;
    const t = new Date(Number(ms));
    return `${t.getFullYear()}/${t.getMonth() + 1}/${t.getDate()}`;
  }

  /** 文件名 / 路径 / URL 进 HTML 属性前的安全兜底：先转义，再剥掉 javascript: 等危险协议。
   *  位图 data:image/…;base64 放行（Agent 徽章 logo 由 Rust icon.rs 以 data URL 下发）。 */
  const SAFE_DATA_IMG = /^data:image\/(png|jpe?g|gif|webp);base64,[a-z0-9+/=\s]+$/i;
  function attrUrl(u) {
    const raw = String(u ?? "").trim();
    if (/^(javascript|vbscript)\s*:/i.test(raw)) return "";
    if (/^data\s*:/i.test(raw) && !SAFE_DATA_IMG.test(raw)) return "";
    return esc(raw);
  }

  window.AtollUtil = { esc, hhmm, relTime, attrUrl, pad };
})();
