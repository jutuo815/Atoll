/* 剪贴板中转站（模块 id: tray）—— 统一心智模型（V4）
 *
 * 单一入口：不再区分「内存剪贴板」和「stash」两套概念，面板里只呈现一个中转站：
 *   · 最近：刚复制进来的条目（最多显示 12 条）
 *   · 常驻 · 置顶：钉住的条目，永不被条数/天数清理
 * 支持：图片缩略图直览（点开大图）、一键纯文本粘贴（文字正文或图片 OCR 文字）、
 *       文件条目按住直接拖出到资源管理器 / 聊天窗口（WebView2 DownloadURL + asset 协议）。
 * 逐条操作都走 stopPropagation，避免和壳里的全局点击冲突。
 */
(function (I) {
  const KIND = { text: "文本", files: "文件", image: "图片" };
  const RECENT_SHOW = 12;

  const S = {
    thumbs: new Map(), // id -> data URL
    busy: new Set(), // 正在识图的 id
    files: new Map(), // id -> [{ name, url }] 供 dragstart 同步取用
  };

  function kb(n) {
    if (!n) return "";
    return n >= 1024 * 1024 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`;
  }

  function ago(ms) {
    if (!ms) return "";
    const d = Date.now() - ms;
    if (d < 60_000) return "刚刚";
    if (d < 3_600_000) return `${Math.floor(d / 60_000)} 分钟前`;
    if (d < 86_400_000) return `${Math.floor(d / 3_600_000)} 小时前`;
    return `${Math.floor(d / 86_400_000)} 天前`;
  }

  async function ensureThumb(id) {
    if (S.thumbs.has(id)) return S.thumbs.get(id);
    const url = await I.invoke("stash_thumb", { id });
    S.thumbs.set(id, url);
    return url;
  }

  async function fillThumbs(root) {
    const imgs = [...root.querySelectorAll("img[data-cl-thumb]")];
    for (const img of imgs) {
      const id = Number(img.dataset.clThumb);
      try {
        img.src = await ensureThumb(id);
        img.classList.add("on");
      } catch (e) {
        img.replaceWith(
          Object.assign(document.createElement("i"), { className: "cl-noimg", textContent: "读不出" })
        );
      }
    }
  }

  /** 预取文件条目的可拖出 URL（拖拽事件必须同步 setData，所以提前缓存） */
  async function prefetchFiles(root) {
    const rows = [...root.querySelectorAll(".cl-row[data-cl-files]")];
    const convert = window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.convertFileSrc;
    for (const row of rows) {
      const id = Number(row.dataset.clFiles);
      if (!id || S.files.has(id)) continue;
      try {
        const paths = await I.invoke("stash_stored_files", { id });
        let names = [];
        try {
          names = JSON.parse(row.dataset.clNames || "[]");
        } catch (e) {}
        S.files.set(
          id,
          (paths || []).map((p, i) => ({
            name: names[i] || String(p).split(/[\\/]/).pop() || `file-${i}`,
            url: convert ? convert(p) : p,
          }))
        );
      } catch (e) {
        S.files.set(id, []);
      }
    }
  }

  function toast(msg) {
    if (I.toast) I.toast(msg);
  }

  function refresh() {
    if (I.store && I.store.refresh) I.store.refresh("tray");
  }

  function rowHtml(it, i, fresh) {
    const kind = KIND[it.kind] || "内容";
    const metaBits = [];
    if (it.source) metaBits.push(it.source);
    metaBits.push(ago(it.at));
    if (it.kind === "text") metaBits.push(`${it.chars} 字`);
    if (it.kind === "image" && it.image) metaBits.push(`${it.image.w}×${it.image.h}`);
    if (it.kind === "files") metaBits.push(`${it.files} 个文件${it.size ? ` · ${kb(it.size)}` : ""}`);
    const busy = S.busy.has(it.id);
    const thumb = it.has_thumb
      ? `<div class="cl-th" data-cl-open="${it.id}" title="点一下看大图"><img data-cl-thumb="${it.id}" alt="" /></div>`
      : `<span class="cl-kind k-${I.esc(it.kind)}">${I.esc(kind)}</span>`;
    const ocrHtml = it.ocr
      ? `<div class="cl-ocr" title="图片里识别出的文字">文字：${I.esc(it.ocr)}</div>`
      : "";
    const imgActs =
      it.kind === "image"
        ? `<button class="cl-act" data-cl-ocr="${it.id}" ${busy ? "disabled" : ""} title="用系统 OCR 认出图里的字">${
            busy ? "识图中…" : it.ocr ? "重识" : "识图"
          }</button>`
        : "";
    const canPlain = it.kind === "text" || (it.kind === "image" && !!it.ocr);
    const plainAct = canPlain
      ? `<button class="cl-act" data-cl-plain="${it.id}" title="${it.kind === "text" ? "只把纯文本放回剪贴板，Ctrl+V 直接粘" : "把图里认出的文字放回剪贴板"}">${
          it.kind === "text" ? "纯文本" : "复制文字"
        }</button>`
      : "";
    const isFiles = it.kind === "files";
    const dragAttr = isFiles
      ? ` draggable="true" data-cl-files="${it.id}" data-cl-names="${I.esc(JSON.stringify(it.file_names || []))}"`
      : "";
    const dragHint = isFiles
      ? `<span class="cl-drag" title="按住这一行拖到资源管理器 / 聊天窗口">拖出 ⠿</span>`
      : "";
    return `<div class="cl-row${fresh ? " fresh" : ""}${it.pinned ? " pinned" : ""}" data-cl-row="${it.id}"${dragAttr}>
      ${thumb}
      <div class="cl-main">
        <div class="cl-preview">${I.esc(it.preview || "(空)")}</div>
        <div class="cl-meta">${I.esc(metaBits.join(" · "))}${it.pinned ? " · 已置顶" : ""}${dragHint}</div>
        ${ocrHtml}
      </div>
      <div class="cl-acts">
        <button class="cl-act main" data-cl-copy="${it.id}" title="放回剪贴板（文字/图片/文件都可以）">复制</button>
        ${plainAct}
        <button class="cl-act${it.pinned ? " on" : ""}" data-cl-pin="${it.id}" data-cl-pinned="${
          it.pinned ? "1" : "0"
        }" title="${it.pinned ? "取消置顶（之后会被清理）" : "置顶到「常驻」栏（不被条数/天数清理）"}">${
          it.pinned ? "取消置顶" : "置顶"
        }</button>
        ${imgActs}
        <button class="cl-act del" data-cl-del="${it.id}" title="从历史里删掉">删</button>
      </div>
    </div>`;
  }

  I.registry.defineModule({
    id: "tray",
    title: "剪贴板中转站",
    icon: I.icons.tray,
    tint: "tray",
    order: 70,

    render: ({ data }) => {
      const d = data || {};
      const items = d.items || [];
      const hot = d.hotkey || "Alt+V";
      if (!items.length) {
        return `<div class="state"><div class="state-txt">
          <b>中转站还是空的</b>
          <span class="dim">复制点文字 / 图片 / 文件，或者把文件拖到长条上；按 ${I.esc(hot)} 叫出浮层，数字键 1–9 直接取</span>
        </div></div>`;
      }

      const pinned = items.filter((it) => it.pinned);
      const recent = items.filter((it) => !it.pinned).slice(0, RECENT_SHOW);
      const pinnedIdSet = new Set(pinned.map((x) => x.id));
      const recentHtml = recent.length
        ? recent.map((it, i) => {
            // 「最新一条」绿线只给未置顶的真正最新一条
            const isNewest = i === 0 && !pinned.length;
            return rowHtml(it, i, isNewest);
          }).join("")
        : `<div class="cl-empty">最近没有新复制的内容${pinned.length ? "（钉住的都在下面「常驻」栏）" : ""}</div>`;
      const pinnedHtml = pinned.length
        ? pinned.map((it) => rowHtml(it, 0, false)).join("")
        : `<div class="cl-empty">还没有置顶的条目 · 点任意条目右侧的「置顶」把它放进常驻栏</div>`;

      const top = `<div class="cl-top">
        <span class="cl-count">共 ${d.count || items.length} 条 · 最近 ${items.filter((x) => !x.pinned).length} · 常驻 ${pinned.length}</span>
        <button class="cl-act" data-cl-clear="1" data-cl-keep="${pinned.length > 0 ? "1" : "0"}" title="${
          pinned.length > 0 ? "清空未置顶的条目（常驻的保留）" : "清空全部条目"
        }">${pinned.length > 0 ? "清空最近" : "清空"}</button>
      </div>`;

      return `${top}
        <div class="cl-sec" data-cl-sec="recent">
          <div class="cl-sec-h"><b>最近</b><span>${recent.length}${items.filter((x) => !x.pinned).length > recent.length ? ` / 共 ${items.filter((x) => !x.pinned).length}` : ""}</span></div>
          <div class="cl-list">${recentHtml}</div>
        </div>
        <div class="cl-sec" data-cl-sec="pinned">
          <div class="cl-sec-h"><b>常驻 · 置顶</b><span>${pinned.length}</span></div>
          <div class="cl-list">${pinnedHtml}</div>
        </div>`;
    },

    footer: (data) => {
      if (!data) return "";
      return I.esc(
        `${data.note || ""}｜最近 / 常驻两栏 · 纯文本直粘 · 文件可拖出 · 按 ${data.hotkey || "Alt+V"} 打开浮层`
      );
    },

    onMount: (root) => {
      fillThumbs(root);
      prefetchFiles(root);
      if (root.dataset.clBound === "1") return;
      root.dataset.clBound = "1";

      // 文件条目拖出：WebView2 认 Chromium 的 DownloadURL 格式，拖到 Explorer / 聊天窗口即成文件
      root.addEventListener("dragstart", (ev) => {
        const row = ev.target.closest && ev.target.closest(".cl-row[data-cl-files]");
        if (!row) return;
        const id = Number(row.dataset.clFiles);
        const urls = S.files.get(id) || [];
        if (!urls.length) {
          ev.preventDefault();
          toast("文件副本还没准备好，稍等一下再拖");
          return;
        }
        const first = urls[0];
        ev.dataTransfer.effectAllowed = "copy";
        ev.dataTransfer.setData("DownloadURL", `application/octet-stream:${first.name}:${first.url}`);
        ev.dataTransfer.setData("text/uri-list", first.url);
        toast(urls.length > 1 ? `拖出：${first.name}（其余 ${urls.length - 1} 个可逐个拖）` : `拖出：${first.name}`);
      });

      root.addEventListener("click", async (ev) => {
        const t = ev.target.closest(
          "[data-cl-copy],[data-cl-plain],[data-cl-pin],[data-cl-del],[data-cl-ocr],[data-cl-open],[data-cl-clear]"
        );
        if (!t) return;
        ev.stopPropagation();

        if (t.dataset.clClear !== undefined) {
          const keep = t.dataset.clKeep === "1";
          t.disabled = true;
          try {
            const msg = await I.invoke("stash_clear", { keepPinned: keep });
            S.thumbs.clear();
            S.files.clear();
            toast(msg);
            refresh();
          } catch (e) {
            toast(`清空失败：${e}`);
            t.disabled = false;
          }
          return;
        }

        const id = Number(
          t.dataset.clCopy || t.dataset.clPlain || t.dataset.clPin || t.dataset.clDel || t.dataset.clOcr || t.dataset.clOpen || 0
        );
        if (!id) return;

        if (t.dataset.clOpen) {
          try {
            await I.invoke("stash_open_image", { id });
          } catch (e) {
            toast(`打不开这张图：${e}`);
          }
          return;
        }

        if (t.dataset.clCopy) {
          const old = t.textContent;
          t.disabled = true;
          try {
            const msg = await I.invoke("stash_copy", { id });
            t.textContent = "已复制";
            toast(msg);
          } catch (e) {
            t.textContent = "失败";
            toast(`复制失败：${e}`);
          } finally {
            setTimeout(() => {
              t.disabled = false;
              t.textContent = old;
            }, 1100);
          }
          return;
        }

        if (t.dataset.clPlain) {
          try {
            const msg = await I.invoke("stash_copy_plain", { id });
            toast(msg);
          } catch (e) {
            toast(String(e));
          }
          return;
        }

        if (t.dataset.clPin) {
          const pinned = t.dataset.clPinned === "1";
          t.disabled = true;
          try {
            const msg = await I.invoke("stash_pin", { id, pinned: !pinned });
            toast(msg);
            refresh();
          } catch (e) {
            toast(`改置顶状态失败：${e}`);
            t.disabled = false;
          }
          return;
        }

        if (t.dataset.clDel) {
          t.disabled = true;
          try {
            await I.invoke("stash_delete", { id });
            S.thumbs.delete(id);
            S.files.delete(id);
            toast("已删除");
            refresh();
          } catch (e) {
            t.disabled = false;
            toast(`删除失败：${e}`);
          }
          return;
        }

        if (t.dataset.clOcr) {
          if (S.busy.has(id)) return;
          S.busy.add(id);
          t.disabled = true;
          t.textContent = "识图中…";
          try {
            const text = await I.invoke("stash_ocr", { id });
            toast(`认出来了：${String(text).slice(0, 24)}${String(text).length > 24 ? "…" : ""}`);
            refresh();
          } catch (e) {
            toast(`没认出来：${e}`);
          } finally {
            S.busy.delete(id);
            t.disabled = false;
          }
        }
      });
    },

    barItem: () => `<span class="bi-ico">${I.icons.tray}</span>`,
  });
})(window.Atoll);