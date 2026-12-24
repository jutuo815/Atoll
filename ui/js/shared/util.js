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
  /* ASCII 控制字符（含 \u007f DEL）：协议检查前先剔除，防 \u0000 等截断 / 绕过白名单 */
  const CTRL_RE = /[\u0000-\u001f\u007f]/g;

  /** 剥控制字符并做危险协议判定；安全返回原始 URL（不做 HTML 实体转义），危险返回 "" */
  function safeRawUrl(u) {
    const raw = String(u ?? "").trim().replace(CTRL_RE, "");
    if (/^(javascript|vbscript)\s*:/i.test(raw)) return "";
    if (/^data\s*:/i.test(raw) && !SAFE_DATA_IMG.test(raw)) return "";
    return raw;
  }

  /** 进 HTML 字符串属性：安全兜底 + HTML 实体转义（供 innerHTML 模板里的 src/href 用） */
  function attrUrl(u) {
    const raw = safeRawUrl(u);
    return raw === "" ? "" : esc(raw);
  }

  /** 直接赋给 DOM 属性（如 img.src = …）：只做协议 / 控制字符兜底，不做实体转义，避免 &amp; 破坏 URL */
  function safeUrl(u) {
    return safeRawUrl(u);
  }

  window.AtollUtil = { esc, hhmm, relTime, attrUrl, safeUrl, pad };
})();
