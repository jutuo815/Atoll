/* Atoll 搜索小窗（ui/search.html）
 *
 * 为什么单独一页、单独一份脚本：岛本体是 WS_EX_NOACTIVATE，点它不成为前台窗口，
 * 所以**永远收不到键盘**（方案 §3.5）。要「能打字搜」只能另开一个正常的可激活窗口。
 *
 * 这一页只做几件事：输入 → 让 Rust 去索引里找 → 列出（加载态）→ 回车打开 /
 * Ctrl+C 或点按钮复制路径。索引和打开文件都在 Rust 侧（modules/search.rs），这里不碰文件系统。
 */
(function () {
  const T = window.__TAURI__ || null;
  const invoke = T && T.core && T.core.invoke ? T.core.invoke : async () => undefined;
  const listen = T && T.event ? T.event.listen.bind(T.event) : null;

  const qEl = document.getElementById("q");
  const listEl = document.getElementById("list");
  const countEl = document.getElementById("count");
  const closeBtn = document.getElementById("close");
  const clipBtn = document.getElementById("fromClip");

  let items = [];
  let sel = 0;
  let debounce = 0;
  let seq = 0;
  let loading = false;
  let flashTimer = 0;

  const esc = (s) =>
    String(s ?? "").replace(/[&<>"']/g, (c) => ({
      "&": "&amp;",
      "<": "&lt;",
      ">": "&gt;",
      '"': "&quot;",
      "'": "&#39;",
    })[c]);

  /** 命中段加粗：只标第一处，标多了反而花 */
  function mark(name, q) {
    const s = String(name ?? "");
    const i = s.toLowerCase().indexOf(String(q || "").toLowerCase());
    if (!q || i < 0) return esc(s);
    return `${esc(s.slice(0, i))}<b>${esc(s.slice(i, i + q.length))}</b>${esc(s.slice(i + q.length))}`;
  }

  function size(n) {
    if (!n) return "";
    if (n < 1024) return `${n} B`;
    if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
    if (n < 1024 * 1024 * 1024) return `${(n / 1048576).toFixed(1)} MB`;
    return `${(n / 1073741824).toFixed(1)} GB`;
  }

  function ago(ms) {
    if (!ms) return "";
    const d = Date.now() - ms;
    if (d < 60e3) return "刚刚";
    if (d < 3600e3) return `${Math.floor(d / 60e3)} 分钟前`;
    if (d < 86400e3) return `${Math.floor(d / 3600e3)} 小时前`;
    if (d < 30 * 86400e3) return `${Math.floor(d / 86400e3)} 天前`;
    const t = new Date(ms);
    return `${t.getFullYear()}/${t.getMonth() + 1}/${t.getDate()}`;
  }

  /** 徽章里放扩展名；没有扩展名的（README、Makefile 这类）放一个小文件图形 */
  const FILE_GLYPH = `<svg viewBox="0 0 24 24"><path d="M7 3.6h6.2L18.6 9v11.4H7z"/><path d="M13 3.8V9.4h5.4"/></svg>`;

  function extOf(name) {
    const i = String(name).lastIndexOf(".");
    return i > 0 ? String(name).slice(i + 1, i + 4) : "";
  }

  function rowHtml(it, i, q) {
    const kind = it.kind || "file";
    const isFile = kind === "file";
    const ext = isFile ? extOf(it.name) : "";
    const glyph = kind === "app" ? "应用" : kind === "clip" ? "中转" : kind === "shot" ? "截图" : ext || FILE_GLYPH;
    const hasTextGlyph = kind !== "file" || !!ext;
    const meta =
      kind === "app"
        ? "应用"
        : [size(it.size), ago(it.mtime)].filter(Boolean).join(" · ");
    const copyLabel = kind === "clip" ? "复制内容" : isFile || kind === "app" ? "复制路径" : "复制";
    const tip = kind === "clip" || kind === "shot" ? `${it.dir} · ${it.name}` : it.path;
    return `<div class="s-row${i === sel ? " on" : ""}" data-i="${i}" title="${esc(tip)}">
      <span class="s-ext${hasTextGlyph ? "" : " doc"}${kind !== "file" ? ` k-${esc(kind)}` : ""}">${
        hasTextGlyph ? esc(glyph) : FILE_GLYPH
      }</span>
      <span class="s-main">
        <span class="s-name">${mark(it.name, q)}</span>
        <span class="s-dir">${esc(it.dir)}</span>
      </span>
      <button class="s-copy" data-copy="${i}" title="Ctrl+C">${copyLabel}</button>
      <span class="s-meta">${esc(meta)}</span>
    </div>`;
  }

  function flash(msg) {
    clearTimeout(flashTimer);
    countEl.textContent = msg;
    flashTimer = setTimeout(() => {
      if (loading) return;
      countEl.textContent = items.length ? `${items.length} 条` : "";
    }, 1200);
  }

  function paint() {
    const q = qEl.value.trim();
    if (loading && !items.length) {
      listEl.innerHTML = `<div class="s-empty"><b>搜索中…</b>正在读索引，稍等一下</div>`;
      countEl.textContent = "搜索中…";
      return;
    }
    if (!items.length) {
      listEl.innerHTML = q
        ? `<div class="s-empty"><b>没找到带「${esc(q)}」的结果</b>能搜：应用名、文件名称 / 拼音首字母（hyjy → 会议纪要）、剪贴板历史、截图里认出的文字 · 索引可能还在建（面板「本地搜索」能看进度）</div>`
        : `<div class="s-empty"><b>打个名字试试</b>应用、文件名、拼音首字母都能搜 · 也能搜剪贴板历史和截图里的文字 · 点「搜剪贴板」把刚复制的字填进来</div>`;
      countEl.textContent = "";
      return;
    }
    listEl.innerHTML = items.map((it, i) => rowHtml(it, i, q)).join("");
    countEl.textContent = `${items.length} 条`;
  }

  /** 键盘切换只改两条 DOM 的 .on 类，不重建整列 innerHTML（P2-3） */
  function setSel(next, scroll) {
    if (!items.length) return;
    const n = items.length;
    const ni = ((next % n) + n) % n;
    if (ni !== sel) {
      const old = listEl.querySelector(".s-row.on");
      if (old) old.classList.remove("on");
    }
    sel = ni;
    const row = listEl.querySelector(`.s-row[data-i="${sel}"]`);
    if (row) {
      row.classList.add("on");
      if (scroll !== false) row.scrollIntoView({ block: "nearest" });
    }
  }

  async function run() {
    const q = qEl.value.trim();
    if (!q) {
      items = [];
      sel = 0;
      loading = false;
      paint();
      return;
    }
    const mine = ++seq;
    loading = true;
    if (items.length) countEl.textContent = "搜索中…";
    else paint();
    try {
      const got = await invoke("search_query", { q, limit: 80 });
      if (mine !== seq) return; // 打得太快：只认最后一次
      loading = false;
      items = got || [];
      sel = 0;
      paint();
    } catch (e) {
      if (mine !== seq) return;
      loading = false;
      const msg = String(e && e.message ? e.message : e);
      if (/superseded/i.test(msg)) return; // 被更新的查询取代：静默，不闪错误
      items = [];
      countEl.textContent = "";
      listEl.innerHTML = `<div class="s-empty"><b>搜索失败</b>${esc(msg)}</div>`;
    }
  }

  function schedule() {
    clearTimeout(debounce);
    debounce = setTimeout(run, 110);
  }

  async function copyPath(i) {
    const it = items[i];
    if (!it) return;
    try {
      await invoke("search_copy_path", { path: it.path });
      flash(it.kind === "clip" ? "已复制回剪贴板" : it.kind === "shot" ? "已复制文件名" : "已复制路径");
    } catch (e) {
      flash("复制失败");
    }
  }

  async function act(i, reveal) {
    const it = items[i];
    if (!it) return;
    try {
      const msg = await invoke("search_hit", { path: it.path, reveal: !!reveal });
      console.log(msg);
      if (!reveal) invoke("search_close");
    } catch (e) {
      listEl.insertAdjacentHTML(
        "afterbegin",
        `<div class="s-empty" style="padding:6px 10px;text-align:left"><b>没打开</b>${esc(String(e))}</div>`
      );
    }
  }

  qEl.addEventListener("input", schedule);

  listEl.addEventListener("click", (e) => {
    const copy = e.target.closest("[data-copy]");
    if (copy) {
      e.stopPropagation();
      copyPath(Number(copy.dataset.copy));
      return;
    }
    const row = e.target.closest(".s-row");
    if (row) act(Number(row.dataset.i), false);
  });

  listEl.addEventListener("contextmenu", (e) => {
    const row = e.target.closest(".s-row");
    if (row) {
      e.preventDefault();
      act(Number(row.dataset.i), true);
    }
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      invoke("search_close");
      return;
    }
    if (e.altKey && (e.key === "b" || e.key === "B")) {
      e.preventDefault();
      fromClip();
      return;
    }
    // Ctrl+C：输入框里选中了文字就正常复制文字；否则复制当前选中结果的完整路径
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && (e.key === "c" || e.key === "C")) {
      const hasSel = qEl.selectionStart !== qEl.selectionEnd;
      if (document.activeElement === qEl && hasSel) return;
      if (items.length) {
        e.preventDefault();
        copyPath(sel);
      }
      return;
    }
    if (e.ctrlKey && e.shiftKey && (e.key === "c" || e.key === "C")) {
      if (items.length) {
        e.preventDefault();
        copyPath(sel);
      }
      return;
    }
    if (e.key === "ArrowDown" || (e.key === "n" && e.ctrlKey)) {
      e.preventDefault();
      if (items.length) setSel(sel + 1);
      return;
    }
    if (e.key === "ArrowUp" || (e.key === "p" && e.ctrlKey)) {
      e.preventDefault();
      if (items.length) setSel(sel - 1);
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      act(sel, e.ctrlKey);
    }
  });

  closeBtn.addEventListener("click", () => invoke("search_close"));

  async function fromClip() {
    try {
      const t = await invoke("clip_text");
      qEl.value = String(t || "").trim().slice(0, 120);
      qEl.focus();
      run();
    } catch (e) {
      listEl.innerHTML = `<div class="s-empty"><b>剪贴板里没有能搜的文字</b>${esc(String(e))}</div>`;
    }
  }

  clipBtn.addEventListener("click", fromClip);

  /** 窗口已经开着、又被热键叫一次：换成新的词继续搜 */
  if (listen) {
    listen("atoll://search-fill", (ev) => {
      const q = typeof ev.payload === "string" ? ev.payload : "";
      if (q) {
        qEl.value = q;
        run();
      }
      qEl.focus();
      qEl.select();
    });

    // 设置窗/岛上改了主题或配置 → 后端广播 → 搜索窗主题跟着换
    listen("atoll://cfg-changed", async () => {
      try {
        const cfg = await invoke("get_config");
        applyTheme(cfg && cfg.theme);
      } catch (e) {
        /* 读不到就保持当前主题 */
      }
    });
  }

  // 主题跟配置走；配置 theme=null 时跟随系统（同一套口径：ink/porcelain）
  let cfgTheme = null;
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  function applyTheme(theme) {
    cfgTheme = theme || null;
    document.documentElement.dataset.theme = cfgTheme || (media.matches ? "ink" : "porcelain");
  }
  media.addEventListener("change", () => {
    if (!cfgTheme) applyTheme(null);
  });

  (async () => {
    try {
      const cfg = await invoke("get_config");
      applyTheme(cfg && cfg.theme);
    } catch (e) {
      applyTheme(null);
    }
    try {
      const seed = await invoke("search_seed");
      if (seed) {
        qEl.value = seed;
        run();
      }
    } catch (e) {
      /* 没有种子就空着 */
    }
    qEl.focus();
    paint();
  })();
})();