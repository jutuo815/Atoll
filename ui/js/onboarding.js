// 首次启动引导：扫描 Agent（可勾选）→ 搜索选城市 → 选停靠边 / 开机自启 → 热键自检 → 完成
(() => {
  const I = window.Atoll || {};
  const invoke = (cmd, args) =>
    I.invoke ? I.invoke(cmd, args || {}) : Promise.resolve(undefined);
  const $ = (s) => document.querySelector(s);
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
      if (I.cfg && I.cfg.load) await I.cfg.load();
      applyTheme(I.cfg && I.cfg.get ? I.cfg.get().theme : null);
    } catch (_) {
      applyTheme(null);
    }
    if (I.listen) {
      I.listen("atoll://cfg-changed", async () => {
        try {
          if (I.cfg && I.cfg.load) await I.cfg.load();
          applyTheme(I.cfg.get().theme);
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

  // 默认城市改为中性城市（北京）；其余城市通过顶部搜索框实时检索
  const DEFAULTS = [
    { name: "北京", admin: "北京", lat: 39.9042, lon: 116.4074 },
  ];

  let edge = "top";
  let city = DEFAULTS[0];
  let scanRows = [];
  const picked = new Set();

  // ── 城市搜索 ────────────────────────────────────────────────
  const listEl = $("#obCityList");
  const searchEl = $("#obCitySearch");
  const msgEl = $("#obCityMsg");
  let searchTimer = 0;

  function renderCityList(items) {
    if (!items.length) {
      listEl.innerHTML = `<span class="ob-city-empty">没有匹配的城市，换个关键词试试</span>`;
      return;
    }
    listEl.innerHTML = items
      .map(
        (c, i) =>
          `<button class="ob-city${c.name === city.name && Math.abs((c.lat || 0) - (city.lat || 0)) < 0.05 ? " on" : ""}" data-i="${i}">${esc(
            c.name
          )}${c.admin && c.admin !== c.name ? `<small>${esc(c.admin)}</small>` : ""}</button>`
      )
      .join("");
    listEl.querySelectorAll(".ob-city").forEach((b) => {
      b.addEventListener("click", () => {
        city = items[Number(b.dataset.i)];
        msgEl.textContent = `已选：${city.name}`;
        renderCityList(items);
      });
    });
  }

  function showDefault() {
    msgEl.textContent = `已选：${city.name}`;
    renderCityList(DEFAULTS);
  }

  searchEl.addEventListener("input", () => {
    clearTimeout(searchTimer);
    const q = searchEl.value.trim();
    if (!q) return showDefault();
    searchTimer = setTimeout(async () => {
      try {
        const rows = (await invoke("onboarding_city_search", { q })) || [];
        if (rows.length) renderCityList(rows);
        else listEl.innerHTML = `<span class="ob-city-empty">没有匹配的城市，换个关键词试试</span>`;
      } catch (e) {
        listEl.innerHTML = `<span class="ob-city-empty">搜索失败：${esc(e)}</span>`;
      }
    }, 260);
  });
  showDefault();

  // ── 停靠边 ──────────────────────────────────────────────────
  function pickEdge(e) {
    edge = e;
    document.querySelectorAll(".ob-edge").forEach((b) => b.classList.toggle("on", b.dataset.edge === e));
  }
  document.querySelectorAll(".ob-edge").forEach((b) => {
    b.addEventListener("click", () => pickEdge(b.dataset.edge));
  });
  pickEdge("top");

  // ── 扫描 Agent（可勾选，完成时写回 agents.added）───────────
  async function scan() {
    const box = $("#obAgents");
    try {
      const rows = (await invoke("onboarding_scan")) || [];
      scanRows = rows.filter((r) => r.found);
      $("#obScanSub").textContent = scanRows.length
        ? `检测到 ${scanRows.length} 个 Agent（取消勾选不想上岛的即可）`
        : "未检测到 Agent，可稍后在设置里添加";
      if (!scanRows.length) {
        box.innerHTML = "";
        return;
      }
      picked.clear();
      scanRows.forEach((r) => picked.add(r.app));
      box.innerHTML = scanRows
        .map(
          (r, i) =>
            `<label class="ob-ag found" title="${esc(r.path || r.app)}"><input type="checkbox" data-i="${i}" checked><i>${esc(
              r.letter || "?"
            )}</i>${esc(r.app)}${r.running ? "<em>运行中</em>" : ""}</label>`
        )
        .join("");
      box.querySelectorAll("input[type=checkbox]").forEach((cb) => {
        cb.addEventListener("change", () => {
          const app = scanRows[Number(cb.dataset.i)].app;
          if (cb.checked) picked.add(app);
          else picked.delete(app);
        });
      });
    } catch (e) {
      $("#obScanSub").textContent = `扫描失败：${e}`;
      box.innerHTML = "";
    }
  }

  // ── 热键自检预览 ────────────────────────────────────────────
  async function showHotkeys() {
    const box = $("#obHotkeys");
    try {
      const r = (await invoke("hotkeys_status")) || {};
      const items = r.items || [];
      if (!items.length) return;
      box.innerHTML = items
        .map((h) => {
          const ok = h.ok !== false;
          const extra = !ok
            ? `<small class="ob-hk-bad" title="${esc(h.error || "")}">被占用 / 注册失败，可在设置里改键</small>`
            : h.fallback_from
            ? `<small class="ob-hk-warn">${esc(h.configured)} 被占用，临时用 ${esc(h.key)}</small>`
            : "";
          return `<span class="ob-hk ${ok ? "ok" : "bad"}"><b>${esc(h.label)}</b><kbd>${esc(h.key)}</kbd>${extra}</span>`;
        })
        .join("");
    } catch (_) {}
  }

  // 稍后：不标记完成，下次启动再提示
  $("#obLater").addEventListener("click", async () => {
    try {
      await invoke("onboarding_close");
    } catch (_) {}
  });

  // 完成
  const doneBtn = $("#obDone");
  doneBtn.addEventListener("click", async () => {
    if (!city || !city.name) {
      $("#obErr").textContent = "请先选择一个城市";
      return;
    }
    const autostart = !!$("#obAuto").checked;
    $("#obErr").textContent = "";
    doneBtn.disabled = true;
    doneBtn.textContent = "正在应用…";
    try {
      await invoke("onboarding_finish", {
        city: city.name,
        lat: Number(city.lat),
        lon: Number(city.lon),
        edge,
        autostart,
        apps: Array.from(picked),
      });
    } catch (e) {
      $("#obErr").textContent = `保存失败：${e}`;
      doneBtn.disabled = false;
      doneBtn.textContent = "完成";
    }
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") $("#obLater").click();
    if (e.key === "Enter" && !doneBtn.disabled && document.activeElement !== searchEl) doneBtn.click();
  });

  scan();
  showHotkeys();
})();