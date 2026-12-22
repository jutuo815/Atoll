// 贴图窗口（clippin，pin.html）：无边框置顶小窗，显示一张截图
//   · 拖动：按鼠标位移移动窗口（比 data-tauri-drag-region 可控，缩放后也跟手）
//   · 滚轮：按比例缩放窗口（保持光标位置不跑偏），Shift+滚轮 = 细调
//   · 双击 / 右键 / 右上角 ×：关闭
//   · 不上任务栏、不抢焦点：窗口的扩展样式由 Rust 侧统一设成 TOOLWINDOW | NOACTIVATE
(() => {
  const q = new URLSearchParams(location.search);
  const name = q.get("name") || "";
  const T = window.__TAURI__ && window.__TAURI__.core;
  const win = window.__TAURI__ && window.__TAURI__.window;
  const invoke = (cmd, args) => T.invoke(cmd, args || {});
  const appWin = win && win.getCurrentWindow ? win.getCurrentWindow() : null;

  const pin = document.getElementById("pin");
  const img = document.getElementById("img");
  const x = document.getElementById("x");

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

  /* ── 拖动：自己跟鼠标，不用 Tauri 的 data-tauri-drag-region（缩放后坐标会错位）── */
  let drag = null;
  pin.addEventListener("mousedown", async (e) => {
    if (e.button !== 0 || e.target === x) return;
    if (!appWin) return;
    try {
      const [px, py] = await Promise.all([appWin.outerPosition(), Promise.resolve(1)]);
      drag = {
        sx: e.screenX,
        sy: e.screenY,
        wx: px.x,
        wy: px.y,
        scale: window.devicePixelRatio || 1,
      };
    } catch (_) {
      drag = null;
    }
    e.preventDefault();
  });
  window.addEventListener("blur", () => (drag = null));

  /* ── 滚轮缩放：每次 ±8%，范围 25% ~ 400%；保持光标下的点不动 ── */
  let zooming = false;
  pin.addEventListener(
    "wheel",
    async (e) => {
      e.preventDefault();
      if (!appWin || zooming) return;
      zooming = true;
      try {
        const step = e.shiftKey ? 0.02 : 0.08;
        const factor = e.deltaY < 0 ? 1 + step : 1 - step;
        const [size, pos] = await Promise.all([appWin.innerSize(), appWin.outerPosition()]);
        const cur = size.width;
        const next = Math.round(Math.min(400, Math.max(25, cur * factor)));
        if (next === cur || next <= 40) return;
        const ratio = next / cur;
        const dpr = window.devicePixelRatio || 1;
        const lx = e.clientX;
        const ly = e.clientY;
        const nx = Math.round(pos.x - lx * dpr * (ratio - 1));
        const ny = Math.round(pos.y - ly * dpr * (ratio - 1));
        await appWin.setSize(new win.LogicalSize(next, Math.round(size.height * ratio)));
        await appWin.setPosition(new win.PhysicalPosition(nx, ny));
      } catch (_) {
      } finally {
        zooming = false;
      }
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
