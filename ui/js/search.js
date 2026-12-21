/* Atoll 搜索小窗（ui/search.html）
 *
 * 为什么单独一页、单独一份脚本：岛本体是 WS_EX_NOACTIVATE，点它不成为前台窗口，
 * 所以**永远收不到键盘**（方案 §3.5）。要「能打字搜」只能另开一个正常的可激活窗口。
 *
 * 这一页只做四件事：输入 → 让 Rust 去索引里找 → 列出 → 回车打开。
 * 索引和打开文件都在 Rust 侧（modules/search.rs），这里不碰文件系统。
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

  function paint() {
    if (!items.length) {
      const q = qEl.value.trim();
      listEl.innerHTML = q
        ? `<div class="s-empty"><b>没找到文件名带「${esc(q)}」的</b>只搜名称与路径，不读文件内容 · 索引可能还在建（面板「本地搜索」能看进度）</div>`
        : `<div class="s-empty"><b>打个文件名试试</b>全盘只索引了名称与路径 · 点「搜剪贴板」可以把刚复制的文字填进来</div>`;
      countEl.textContent = "";
      return;
    }
    listEl.innerHTML = items
      .map(
        (it, i) => `<div class="s-row${i === sel ? " on" : ""}" data-i="${i}" title="${esc(it.path)}">
        <span class="s-ext${extOf(it.name) ? "" : " doc"}">${extOf(it.name) ? esc(extOf(it.name)) : FILE_GLYPH}</span>
        <span class="s-main">
          <span class="s-name">${mark(it.name, qEl.value.trim())}</span>
          <span class="s-dir">${esc(it.dir)}</span>
        </span>
        <span class="s-meta">${esc(size(it.size))} · ${esc(ago(it.mtime))}</span>
      </div>`
      )
      .join("");
    countEl.textContent = `${items.length} 条`;
  }

  function scrollToSel() {
    const row = listEl.querySelector(`.s-row[data-i="${sel}"]`);
    if (row) row.scrollIntoView({ block: "nearest" });
  }

  async function run() {
    const q = qEl.value.trim();
    if (!q) {
      items = [];
      sel = 0;
      paint();
      return;
    }
    const mine = ++seq;
    try {
      const got = await invoke("search_query", { q, limit: 80 });
      if (mine !== seq) return; // 打得太快：只认最后一次
      items = got || [];
      sel = 0;
      paint();
    } catch (e) {
      listEl.innerHTML = `<div class="s-empty"><b>搜索失败</b>${esc(String(e))}</div>`;
    }
  }

  function schedule() {
    clearTimeout(debounce);
    debounce = setTimeout(run, 110);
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
        `<div class="s-empty" style="padding:6px 10px;text-align:left"><b>没打开</b>${esc(
          String(e)
        )}</div>`
      );
    }
  }

  qEl.addEventListener("input", schedule);

  listEl.addEventListener("click", (e) => {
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
    if (e.altKey && (e.key === "v" || e.key === "V")) {
      e.preventDefault();
      fromClip();
      return;
    }
    if (e.key === "ArrowDown" || (e.key === "n" && e.ctrlKey)) {
      e.preventDefault();
      if (items.length) {
        sel = (sel + 1) % items.length;
        paint();
        scrollToSel();
      }
      return;
    }
    if (e.key === "ArrowUp" || (e.key === "p" && e.ctrlKey)) {
      e.preventDefault();
      if (items.length) {
        sel = (sel - 1 + items.length) % items.length;
        paint();
        scrollToSel();
      }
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
  }

  // 主题跟岛走（同一个 config，不改这里就各亮各的）
  (async () => {
    try {
      const cfg = await invoke("get_config");
      document.documentElement.dataset.theme = (cfg && cfg.theme) || "ink";
    } catch (e) {
      /* 读不到就用 ink */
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
