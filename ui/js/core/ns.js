/* 框架底座：命名空间 + Tauri 桥 + 几个小工具
 *
 * 约定：所有前端模块只往 window.Atoll 挂东西，不污染全局。
 */
window.Atoll = window.Atoll || {};

(function (I) {
  const T = window.__TAURI__ || null;

  I.invoke = T && T.core && T.core.invoke ? T.core.invoke : async () => undefined;
  I.listen = T && T.event ? T.event.listen.bind(T.event) : null;

  /* 没有 devtools 时的排错出口：写到 %APPDATA%\atoll\atoll-debug.log
     发布版后端会按 ATOLL_DEBUG 门控，前端不用判断。 */
  I.log = (msg) => I.invoke("dbg_log", { msg: `${new Date().toISOString()} ${msg}` }).catch(() => {});

  I.esc = (s) =>
    String(s ?? "").replace(/[&<>"']/g, (c) => ({
      "&": "&amp;",
      "<": "&lt;",
      ">": "&gt;",
      '"': "&quot;",
      "'": "&#39;",
    })[c]);

  /** 进 HTML 属性的 URL 兜底：剥空白、剔控制字符、拒掉 javascript:/vbscript: 与危险 data:（仅放行位图 data:image/…），再做属性转义。
   *  注意：Agent 徽章 logo 由 Rust 端 icon.rs 以 `data:image/png;base64,…` 下发，必须放行。 */
  const SAFE_DATA_IMG = /^data:image\/(png|jpe?g|gif|webp);base64,[a-z0-9+/=\s]+$/i;
  const CTRL_RE = /[\u0000-\u001f\u007f]/g;
  I.safeRawUrl = (u) => {
    const raw = String(u ?? "").trim().replace(CTRL_RE, "");
    if (/^(javascript|vbscript)\s*:/i.test(raw)) return "";
    if (/^data\s*:/i.test(raw) && !SAFE_DATA_IMG.test(raw)) return "";
    return raw;
  };
  I.attrUrl = (u) => {
    const raw = I.safeRawUrl(u);
    return raw === "" ? "" : I.esc(raw);
  };
  /** 直接赋给 DOM 属性（如 img.src = …）：只做协议 / 控制字符兜底，不做实体转义，避免 &amp; 破坏 URL */
  I.safeUrl = (u) => I.safeRawUrl(u);

  I.pad = (n) => String(n).padStart(2, "0");

  /* updated_at / at 统一是真实 UTC Unix 毫秒，直接用 Date 按本地时区取时分 */
  I.hhmm = (ms) => {
    if (!ms) return "--:--";
    const d = new Date(Number(ms));
    if (Number.isNaN(d.getTime())) return "--:--";
    return `${I.pad(d.getHours())}:${I.pad(d.getMinutes())}`;
  };

  I.el = (id) => document.getElementById(id);

  /* 轻提示：岛面板里很多操作没有输入框/弹窗可依托，给一句话反馈。
     固定一个节点复用，重复调用只换文字并续命，不会叠出一串。 */
  let toastEl = null;
  let toastTimer = 0;
  I.toast = (msg, ms) => {
    if (!document.body) return;
    if (!toastEl) {
      toastEl = document.createElement("div");
      toastEl.className = "toast";
      toastEl.setAttribute("role", "status");
      document.body.appendChild(toastEl);
    }
    toastEl.textContent = String(msg ?? "");
    toastEl.classList.add("on");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      if (toastEl) toastEl.classList.remove("on");
    }, ms || 1600);
  };
})(window.Atoll);