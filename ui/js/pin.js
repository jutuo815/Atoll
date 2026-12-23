// 贴图窗口（clippin，pin.html）：无边框置顶小窗，显示一张截图
//   · 拖动：按鼠标位移移动窗口（比 data-tauri-drag-region 可控，缩放后也跟手）
//   · 滚轮：按初始尺寸 ±8% 缩放（Shift+滚轮 2% 细调，范围 25%~400%），保持光标位置不跑偏
//   · 双击 / 右键 / 右上角 × / Esc：关闭
//   · 坐标统一用物理像素：outerPosition / innerSize 返回 Physical*，
//     构造器在 __TAURI__.dpi 下（__TAURI__.window 上没有 LogicalSize/PhysicalPosition）。
(() => {
  const I = window.Atoll || {};
  const q = new URLSearchParams(location.search);
  const name = q.get("name") || "";
  const T = window.__TAURI__ && window.__TAURI__.core;
  const win = window.__TAURI__ && window.__TAURI__.window;
  const dpi = (window.__TAURI__ && window.__TAURI__.dpi) || {};
  const invoke = (cmd, args) => (T ? T.invoke(cmd, args || {}) : Promise.resolve(undefined));
  const appWin = win && win.getCurrentWindow ? win.getCurrentWindow() : null;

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

  const pin = document.getElementById("pin");
  const img = document.getElementById("img");
  const x = document.getElementById("x");

  const makePos = (x0, y0) => {
    const px = Math.round(x0);
    const py = Math.round(y0);
    return dpi.PhysicalPosition ? new dpi.PhysicalPosition(px, py) : { x: px, y: py };
  };
  const makeSize = (w0, h0) => {
    const pw = Math.round(w0);
    const ph = Math.round(h0);
    return dpi.PhysicalSize ? new dpi.PhysicalSize(pw, ph) : { width: pw, height: ph };
  };

  if (window.Atoll && window.Atoll.i18n) {
    try { window.Atoll.i18n.apply(document); } catch (_) {}
  }

  async function load() {
    if (!name) return;
    try {
      const p = await invoke("clip_shot_path", { name });
      img.src = T.convertFileSrc(p);
    } catch (e) {
      pin.title = String(e);
    }
  }

  async function closePin() {
    try {
      await invoke("clip_pin_close");
    } catch (_) {}
  }

  /* ── 拖动：mousedown 记锚点，window mousemove 按屏幕位移移动窗口，mouseup/blur 结束 ── */
  let mouseDown = false;
  let drag = null;
  let moveBusy = false;

  pin.addEventListener("mousedown", async (e) => {
    if (e.button !== 0 || e.target === x) return;
    if (!appWin || !appWin.setPosition) return;
    e.preventDefault();
    mouseDown = true;
    try {
      const px = await appWin.outerPosition();
      if (!mouseDown) return; // 查询期间鼠标已经松开，不进入拖动状态
      drag = {
        sx: e.screenX || 0,
        sy: e.screenY || 0,
        wx: px.x,
        wy: px.y,
        scale: window.devicePixelRatio || 1,
      };
    } catch (_) {
      drag = null;
    }
  });

  window.addEventListener("mousemove", (e) => {
    if (!drag || moveBusy) return;
    const nx = drag.wx + Math.round(((e.screenX || 0) - drag.sx) * drag.scale);
    const ny = drag.wy + Math.round(((e.screenY || 0) - drag.sy) * drag.scale);
    moveBusy = true;
    Promise.resolve(appWin.setPosition(makePos(nx, ny)))
      .catch(() => {})
      .finally(() => {
        moveBusy = false;
      });
  });

  const endDrag = () => {
    mouseDown = false;
    drag = null;
  };
  window.addEventListener("mouseup", endDrag);
  window.addEventListener("blur", endDrag);

  /* ── 滚轮缩放：相对初始尺寸 ±8%（Shift 2%），限制在 25%~400%，光标锚点不动 ── */
  let baseW = 0;
  let curW = 0;
  let zoomQueue = Promise.resolve();

  pin.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      if (!appWin || !appWin.setSize || !appWin.setPosition) return;
      const step = e.shiftKey ? 0.02 : 0.08;
      const factor = e.deltaY < 0 ? 1 + step : 1 - step;
      const cx = e.clientX || 0;
      const cy = e.clientY || 0;
      zoomQueue = zoomQueue
        .then(async () => {
          if (!curW) {
            const s0 = await appWin.innerSize();
            baseW = s0.width;
            curW = s0.width;
          }
          const size = await appWin.innerSize();
          const pos = await appWin.outerPosition();
          curW = size.width;
          const lo = Math.max(40, Math.round(baseW * 0.25));
          const hi = Math.round(baseW * 4);
          const next = Math.min(hi, Math.max(lo, Math.round(curW * factor)));
          if (next === curW) return;
          const ratio = next / curW;
          const dpr = window.devicePixelRatio || 1;
          const lx = cx * dpr; // 光标在窗口内的物理像素偏移
          const ly = cy * dpr;
          const nx = Math.round(pos.x - lx * (ratio - 1));
          const ny = Math.round(pos.y - ly * (ratio - 1));
          await appWin.setSize(makeSize(next, size.height * ratio));
          await appWin.setPosition(makePos(nx, ny));
          curW = next;
        })
        .catch(() => {});
    },
    { passive: false }
  );

  pin.addEventListener("dblclick", (e) => {
    if (e.target === x) return;
    closePin();
  });
  pin.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    closePin();
  });
  x.addEventListener("mousedown", (e) => e.stopPropagation());
  x.addEventListener("click", closePin);

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closePin();
  });

  load();
})();
