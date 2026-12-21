/* 框架底座：命名空间 + Tauri 桥 + 几个小工具
 *
 * 约定：所有前端模块只往 window.Atoll 挂东西，不污染全局。
 */
window.Atoll = window.Atoll || {};

(function (I) {
  const T = window.__TAURI__ || null;

  I.invoke = T && T.core && T.core.invoke ? T.core.invoke : async () => undefined;
  I.listen = T && T.event ? T.event.listen.bind(T.event) : null;

  /* 没有 devtools 时的排错出口：写到 C:\WorkXingYao\atoll-debug.log */
  I.log = (msg) => I.invoke("dbg_log", { msg: `${new Date().toISOString()} ${msg}` }).catch(() => {});

  I.esc = (s) =>
    String(s ?? "").replace(/[&<>"']/g, (c) => ({
      "&": "&amp;",
      "<": "&lt;",
      ">": "&gt;",
      '"': "&quot;",
      "'": "&#39;",
    })[c]);

  I.pad = (n) => String(n).padStart(2, "0");

  /* 后端给的 updated_at 是「本地时间按 UTC 记的毫秒」，所以这里直接取模，
     不要走 new Date()，否则会被时区再加一次偏移。 */
  I.hhmm = (ms) => {
    if (!ms) return "--:--";
    const mins = Math.floor(ms / 60000) % 1440;
    return `${I.pad(Math.floor(mins / 60))}:${I.pad(mins % 60)}`;
  };

  I.el = (id) => document.getElementById(id);
})(window.Atoll);
