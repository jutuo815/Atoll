// 截图选区下方工具条：复制 / 本地 OCR 提字 / 翻译 / 贴图置顶 / 保存
(() => {
  const I = window.Atoll || {};
  const q = new URLSearchParams(location.search);
  const name = q.get("name") || "";
  const w = q.get("w") || "";
  const h = q.get("h") || "";
  const invoke = (cmd, args) => (I.invoke ? I.invoke(cmd, args || {}) : Promise.resolve(undefined));
  const $ = (s) => document.querySelector(s);
  const out = $("#out");
  const res = $("#res");
  const toastEl = $("#toast");
  let toastTimer = 0;
  let lastText = "";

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

  $("#sz").textContent = w && h ? `${w}×${h}` : "";

  function toast(msg, ok) {
    toastEl.textContent = msg;
    toastEl.classList.toggle("ok", ok !== false);
    toastEl.classList.toggle("bad", ok === false);
    toastEl.style.display = "block";
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastEl.style.display = "none";
    }, 2200);
  }
  function showText(title, text) {
    lastText = text || "";
    $("#resT").textContent = title;
    out.value = lastText;
    res.classList.add("show");
  }
  async function closeBar() {
    try {
      await invoke("clipbar_close");
    } catch (_) {}
  }
  async function act(btn) {
    const a = btn.dataset.act;
    if (a === "close") return closeBar();
    if (a === "copyText") {
      if (!lastText) return;
      try {
        await invoke("clip_set_text", { text: lastText });
        toast("文字已复制");
      } catch (e) {
        toast(`复制失败：${e}`, false);
      }
      return;
    }
    if (!name) return;
    const label = btn.querySelector("span");
    const old = label ? label.textContent : "";
    if (a === "copy") {
      btn.disabled = true;
      try {
        await invoke("clip_copy_shot", { name });
        toast("已复制到剪贴板");
        setTimeout(closeBar, 450);
      } catch (e) {
        toast(`复制失败：${e}`, false);
        btn.disabled = false;
      }
      return;
    }
    if (a === "save") {
      btn.disabled = true;
      try {
        const p = await invoke("clip_save_shot", { name });
        toast(`已保存：${p}`);
        setTimeout(closeBar, 700);
      } catch (e) {
        toast(`保存失败：${e}`, false);
        btn.disabled = false;
        return;
      }
      return;
    }
    if (a === "pin") {
      btn.disabled = true;
      try {
        await invoke("clip_pin", { name });
        await closeBar();
      } catch (e) {
        toast(`置顶失败：${e}`, false);
        btn.disabled = false;
      }
      return;
    }
    if (a === "ocr") {
      btn.disabled = true;
      if (label) label.textContent = "识别中…";
      try {
        const text = await invoke("clip_ocr", { name });
        showText("本地 OCR 结果", text);
        toast(text ? "已提取文字，可点「复制文字」" : "图里没认出文字");
      } catch (e) {
        toast(`OCR 失败：${e}`, false);
      } finally {
        btn.disabled = false;
        if (label) label.textContent = old;
      }
      return;
    }
    if (a === "trans") {
      btn.disabled = true;
      if (label) label.textContent = "翻译中…";
      try {
        const r = await invoke("clip_translate", { name });
        const text = (r && r.text) || "";
        showText(`译文（${(r && r.channel) || "在线"}）`, text);
        if (text) {
          try {
            await invoke("clip_set_text", { text });
            toast("译文已进剪贴板");
          } catch (_) {
            toast("译文已生成");
          }
        } else {
          toast("没有返回译文", false);
        }
      } catch (e) {
        toast(`翻译失败：${e}`, false);
      } finally {
        btn.disabled = false;
        if (label) label.textContent = old;
      }
    }
  }
  document.addEventListener("click", (e) => {
    const b = e.target.closest("button[data-act]");
    if (b && !b.disabled) act(b);
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeBar();
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      act($('[data-act="copy"]'));
    }
  });
})();