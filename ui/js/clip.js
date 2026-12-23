/* 框选覆盖层（不是岛的一部分，是另一个窗口）
 *
 * 这个文件只跑在 clip.html 里：铺满虚拟屏幕、从鼠标按下拖到松手，
 * 松手就把「CSS 像素矩形 + devicePixelRatio」丢给 Rust 去抓。
 * 抓图前 Rust 会先把这个窗口藏起来（不然把自己截进去），所以这里不用管隐藏。
 */
(function () {
  const I = window.Atoll || {};
  const api = window.__TAURI__ && window.__TAURI__.core;
  const invoke = api ? api.invoke : async () => {};
  const event = window.__TAURI__ && window.__TAURI__.event;
  const esc = (s) => window.AtollUtil.esc(s);

  // ── 主题：配置优先，theme=null 跟随系统；无 Tauri 环境静默兜底 ──
  const media =
    typeof window.matchMedia === "function" ? window.matchMedia("(prefers-color-scheme: dark)") : null;
  let cfgTheme = null;
  function applyTheme(theme) {
    cfgTheme = theme || null;
    const root = document.documentElement;
    if (root) root.dataset.theme = cfgTheme || (media && media.matches ? "ink" : "porcelain");
  }
  (async () => {
    try {
      const cfg = await invoke("get_config");
      applyTheme(cfg && cfg.theme);
    } catch (_) {
      applyTheme(null);
    }
    if (I.listen) {
      I.listen("atoll://cfg-changed", async () => {
        try {
          const cfg = await invoke("get_config");
          applyTheme(cfg && cfg.theme);
        } catch (_) {
          applyTheme(null);
        }
      });
    }
    if (media) {
      media.addEventListener("change", () => {
        if (!cfgTheme) applyTheme(null);
      });
    }
  })();

  const veil = document.getElementById("veil");
  const sel = document.getElementById("sel");
  const size = document.getElementById("size");
  const hint = document.getElementById("hint");
  const body = document.body;

  let dragging = false;
  let closing = false;
  let sx = 0;
  let sy = 0;
  let rect = null;

  /** 从起点和当前点算出规范化的矩形（支持往左上拖） */
  function norm(x0, y0, x1, y1) {
    return {
      x: Math.min(x0, x1),
      y: Math.min(y0, y1),
      w: Math.abs(x1 - x0),
      h: Math.abs(y1 - y0),
    };
  }

  function paint(r) {
    if (!r) {
      sel.classList.remove("on");
      size.classList.remove("on");
      veil.style.background = "rgba(8,10,14,.34)";
      return;
    }
    sel.classList.add("on");
    sel.style.left = `${r.x}px`;
    sel.style.top = `${r.y}px`;
    sel.style.width = `${r.w}px`;
    sel.style.height = `${r.h}px`;
    // 选区里要"透"，所以把整层压暗关掉，只留 box-shadow 那一圈
    veil.style.background = "transparent";

    size.classList.add("on");
    size.textContent = `${Math.round(r.w)} × ${Math.round(r.h)}`;
    // 标签跟着鼠标走，但要躲开边缘
    const lx = Math.min(Math.max(r.x + r.w, 8), window.innerWidth - 90);
    const ly = r.y + r.h + 8 + 22 > window.innerHeight ? r.y - 26 : r.y + r.h + 8;
    size.style.left = `${lx}px`;
    size.style.top = `${ly}px`;
  }

  function reset() {
    dragging = false;
    closing = false;
    rect = null;
    paint(null);
    body.classList.remove("done");
    hint.style.opacity = "";
  }

  window.addEventListener("mousedown", (e) => {
    if (e.button !== 0 || closing) return;
    dragging = true;
    sx = e.clientX;
    sy = e.clientY;
    rect = { x: sx, y: sy, w: 0, h: 0 };
    paint(null);
  });

  window.addEventListener("mousemove", (e) => {
    if (!dragging) {
      return;
    }
    rect = norm(sx, sy, e.clientX, e.clientY);
    paint(rect);
  });

  window.addEventListener("mouseup", async (e) => {
    if (!dragging) return;
    dragging = false;
    const r = norm(sx, sy, e.clientX, e.clientY);
    if (r.w < 4 || r.h < 4) {
      // 点一下不算截：退回等待，别抓一个 1×1 的像素点
      paint(null);
      return;
    }
    body.classList.add("done");
    try {
      await invoke("clip_grab", {
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
        scale: window.devicePixelRatio || 1,
      });
    } catch (err) {
      // 失败提示后自动关掉覆盖层（P2-3），别把用户卡在一层灰幕里
      closing = true;
      hint.innerHTML = `截失败：<b>${esc(String(err).slice(0, 60))}</b>`;
      hint.style.opacity = "1";
      setTimeout(() => {
        invoke("clip_cancel").catch(() => {});
      }, 1300);
      return;
    }
    reset();
  });

  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      invoke("clip_cancel");
      reset();
    }
  });

  // 右键也取消：截图工具的习惯
  window.addEventListener("contextmenu", (e) => {
    // 框选时右键取消（macOS 习惯）
    e.preventDefault();
    invoke("clip_cancel");
    reset();
  });

  // 滚轮：不支持，但不让它触发页面缩放/滚动
  window.addEventListener("wheel", (e) => e.preventDefault(), { passive: false });

  // 主进程复用这个窗口时会发 reset，把上一次的框清掉
  if (event && event.listen) {
    event.listen("atoll://clip-reset", () => reset());
  }
  window.addEventListener("focus", () => (hint.style.opacity = ""));
  reset();
})();
