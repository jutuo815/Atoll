/* Atoll 中转站浮层（ui/stash.html，中转站热键叫出；热键见 cfg.hotkeys.stash）
 *
 * 左边是剪贴板历史（前 9 条带数字标），右边是当前条目的预览。
 * 留空时按 1–9 直接取对应条目；打字是搜索；回车复制当前选中并关闭；Esc 关。
 * 数据都在 Rust 侧（modules/stash.rs），这里只调命令、画界面。
 */
(function () {
  const T = window.__TAURI__ || null;
  const invoke = T && T.core && T.core.invoke ? T.core.invoke : async () => undefined;
  const listen = T && T.event ? T.event.listen.bind(T.event) : null;

  const qEl = document.getElementById("q");
  const listEl = document.getElementById("list");
  const sideEl = document.getElementById("side");
  const countEl = document.getElementById("count");
  const closeBtn = document.getElementById("close");

  const KIND = { text: "文本", files: "文件", image: "图片" };
  const THUMB_CACHE_MAX = 64;
  const thumbs = new Map();
  let items = [];
  let sel = 0;
  let debounce = 0;
  let reqSeq = 0;
  let sideSeq = 0;

  /* 共享小工具：转义 / 相对时间口径统一走 shared/util.js */
  const esc = (s) => window.AtollUtil.esc(s);

  function kb(n) {
    if (!n) return "";
    return n >= 1048576 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`;
  }

  function ago(ms) {
    return window.AtollUtil.relTime(ms);
  }

  /** 粗判代码 / 等宽文本：含常见代码符号或关键字行，预览走等宽字体 */
  function looksCode(s) {
    const v = String(s || "");
    if (!v) return false;
    if (/[{};]|=>|->|\/\//.test(v)) return true;
    const lines = v.split(/\n+/).filter((l) => l.trim());
    return (
      lines.length >= 2 &&
      /^\s*(const|let|var|function|def|import|export|if|for|while|class|#|SELECT)/i.test(lines[0])
    );
  }

  function metaOf(it) {
    const bits = [];
    if (it.source) bits.push(it.source);
    bits.push(ago(it.at));
    if (it.kind === "text") bits.push(`${it.chars} 字`);
    if (it.kind === "image" && it.image) bits.push(`${it.image.w}×${it.image.h}`);
    if (it.kind === "files") bits.push(`${it.files} 个文件${it.size ? ` · ${kb(it.size)}` : ""}`);
    if (it.pinned) bits.push("已钉住");
    return bits.join(" · ");
  }

  async function thumbOf(id) {
    if (thumbs.has(id)) return thumbs.get(id);
    try {
      const url = await invoke("stash_thumb", { id });
      thumbs.set(id, url);
      /* FIFO 淘汰：超出上限时丢掉最早入缓存的一条，防长会话内存膨胀 */
      if (thumbs.size > THUMB_CACHE_MAX) {
        thumbs.delete(thumbs.keys().next().value);
      }
      return url;
    } catch (e) {
      return "";
    }
  }

  async function fillThumbs() {
    for (const img of [...listEl.querySelectorAll("img[data-id]")]) {
      if (img.dataset.filled === "1") continue;
      const url = await thumbOf(Number(img.dataset.id));
      if (url) {
        img.src = window.AtollUtil.safeUrl(url);
        img.dataset.filled = "1";
      }
    }
  }

  function rowHtml(it, i) {
    const num = i < 9 ? `<span class="t-num">${i + 1}</span>` : `<span class="t-num"></span>`;
    const face = it.has_thumb
      ? `<span class="t-thumb"><img data-id="${it.id}" alt="" /></span>`
      : `<span class="t-kind k-${esc(it.kind)}">${esc(KIND[it.kind] || "内容")}</span>`;
    return `<div class="t-row${i === sel ? " on" : ""}" data-i="${i}" data-id="${it.id}">
      ${num}
      ${face}
      <span class="t-main">
        <span class="t-preview${looksCode(it.preview) ? " mono" : ""}">${esc(it.preview || "(空)")}</span>
        <span class="t-meta">${esc(metaOf(it))}</span>
      </span>
      ${it.pinned ? `<span class="t-pin">钉</span>` : ""}
    </div>`;
  }

  async function paintSide() {
    const it = items[sel];
    const seq = ++sideSeq;
    if (!it) {
      sideEl.innerHTML = "";
      return;
    }
    const kind = KIND[it.kind] || "内容";
    let body = "";
    let acts = `<button class="t-btn main" data-act="copy">复制回剪贴板</button>`;
    if (it.kind === "image") {
      const url = await thumbOf(it.id);
      /* 竞态防护：await 期间选中项已变（或条目已被删），丢弃这次过期绘制 */
      if (seq !== sideSeq || items[sel] !== it) return;
      body =
        (url ? `<img class="t-side-img" data-act="open" src="${window.AtollUtil.attrUrl(url)}" alt="" title="点一下看大图" />` : "") +
        (it.ocr
          ? `<div class="t-side-title">图片文字</div><p class="t-side-text">${esc(it.ocr)}</p>`
          : `<div class="t-side-title">暂无文字</div>`);
      acts += `<button class="t-btn" data-act="ocr">${it.ocr ? "重新识图" : "识别文字"}</button>
        <button class="t-btn" data-act="open">看大图</button>`;
    } else if (it.kind === "files") {
      body = `<div class="t-side-title">${it.files} 个文件</div>
        <ul class="t-side-list">${(it.file_names || []).map((n) => `<li>${esc(n)}</li>`).join("")}</ul>`;
    } else {
      body = `<div class="t-side-title">${it.chars} 字</div><p class="t-side-text${looksCode(it.preview) ? " mono" : ""}">${esc(
        String(it.preview || "").length >= 89 ? it.preview + "…" : it.preview || "(空)"
      )}</p>`;
    }
    acts += `<button class="t-btn" data-act="pin">${it.pinned ? "取消钉住" : "钉住"}</button>
      <button class="t-btn" data-act="del">删除</button>`;
    sideEl.innerHTML = `
      <div class="t-side-title">${esc(kind)} · ${esc(metaOf(it))}</div>
      ${body}
      <div class="t-side-acts">${acts}</div>`;
  }

  function paint() {
    if (!items.length) {
      const q = qEl.value.trim();
      listEl.innerHTML = q
        ? `<div class="t-empty"><b>没找到「${esc(q)}」</b></div>`
        : `<div class="t-empty"><b>暂无内容</b></div>`;
      countEl.textContent = "";
      sideEl.innerHTML = "";
      return;
    }
    if (sel >= items.length) sel = 0;
    listEl.innerHTML = items.map((it, i) => rowHtml(it, i)).join("");
    countEl.textContent = `${items.length} 条`;
    fillThumbs();
    paintSide();
  }

  function setSel(next) {
    if (!items.length) return;
    const n = items.length;
    sel = ((next % n) + n) % n;
    listEl.querySelectorAll(".t-row").forEach((el, i) => el.classList.toggle("on", i === sel));
    const row = listEl.querySelector(`.t-row[data-i="${sel}"]`);
    if (row) row.scrollIntoView({ block: "nearest" });
    paintSide();
  }

  async function load(q) {
    const my = ++reqSeq;
    try {
      const res = await invoke("stash_query", { q: q || "", limit: 60 });
      if (my !== reqSeq) return;
      items = Array.isArray(res) ? res : [];
      sel = 0;
      paint();
    } catch (e) {
      if (my !== reqSeq) return;
      items = [];
      listEl.innerHTML = `<div class="t-empty"><b>读不到中转站</b>${esc(String(e))}</div>`;
    }
  }

  async function copyAndClose(it) {
    if (!it) return;
    try {
      await invoke("stash_copy", { id: it.id });
      countEl.textContent = "已复制 ✓";
      setTimeout(() => invoke("stash_close").catch(() => {}), 160);
    } catch (e) {
      countEl.textContent = "复制失败";
      setTimeout(() => (countEl.textContent = items.length ? `${items.length} 条` : ""), 1500);
    }
  }

  qEl.addEventListener("input", () => {
    clearTimeout(debounce);
    debounce = setTimeout(() => load(qEl.value), 110);
  });

  qEl.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") {
      ev.preventDefault();
      invoke("stash_close").catch(() => {});
      return;
    }
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      setSel(sel + 1);
      return;
    }
    if (ev.key === "ArrowUp") {
      ev.preventDefault();
      setSel(sel - 1);
      return;
    }
    if (ev.key === "Enter") {
      ev.preventDefault();
      copyAndClose(items[sel]);
      return;
    }
    if (qEl.value.trim() === "" && /^[1-9]$/.test(ev.key)) {
      const n = Number(ev.key) - 1;
      if (items[n]) {
        ev.preventDefault();
        copyAndClose(items[n]);
      }
    }
  });

  listEl.addEventListener("click", (ev) => {
    const row = ev.target.closest(".t-row");
    if (!row) return;
    const i = Number(row.dataset.i);
    if (i === sel) {
      copyAndClose(items[i]);
    } else {
      setSel(i);
    }
  });

  listEl.addEventListener("dblclick", (ev) => {
    const row = ev.target.closest(".t-row");
    if (!row) return;
    copyAndClose(items[Number(row.dataset.i)]);
  });

  sideEl.addEventListener("click", async (ev) => {
    const t = ev.target.closest("[data-act]");
    const it = items[sel];
    if (!t || !it) return;
    const act = t.dataset.act;
    if (act === "copy") return copyAndClose(it);
    if (act === "open") {
      try {
        await invoke("stash_open_image", { id: it.id });
      } catch (e) {
        countEl.textContent = String(e).slice(0, 30);
      }
      return;
    }
    if (act === "ocr") {
      t.disabled = true;
      t.textContent = "识别中…";
      try {
        const text = await invoke("stash_ocr", { id: it.id });
        it.ocr = text;
      } catch (e) {
        it.ocr = "";
        countEl.textContent = `没认出来：${String(e).slice(0, 26)}`;
      }
      paintSide();
      return;
    }
    if (act === "pin") {
      try {
        await invoke("stash_pin", { id: it.id, pinned: !it.pinned });
        it.pinned = !it.pinned;
        paint();
      } catch (e) {
        countEl.textContent = String(e).slice(0, 30);
      }
      return;
    }
    if (act === "del") {
      try {
        await invoke("stash_delete", { id: it.id });
        thumbs.delete(it.id);
        await load(qEl.value);
      } catch (e) {
        countEl.textContent = String(e).slice(0, 30);
      }
    }
  });

  closeBtn.addEventListener("click", () => invoke("stash_close").catch(() => {}));

  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") {
      ev.preventDefault();
      invoke("stash_close").catch(() => {});
    }
  });

  if (listen) {
    listen("atoll://stash-refresh", () => {
      qEl.value = "";
      sel = 0;
      load("");
      setTimeout(() => qEl.focus(), 0);
    }).catch(() => {});
  }

  /* 主题 + 语言跟随配置 / 系统同步（共享脚本） */
  if (window.AtollWinSync) window.AtollWinSync.boot();

  window.addEventListener("focus", () => setTimeout(() => qEl.focus(), 0));
  qEl.focus();
  load("");
})();