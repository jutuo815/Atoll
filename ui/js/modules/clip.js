/* 截图（模块 id: clip）—— 数据来自后端 clip.rs
 *
 * 这一页做这些事：列最近的截图、点缩略图打开大图、再复制一次、翻译（默认走本机
 * Magpie 网关，点了才调）、删除单张、打开截图目录、开框选。
 * 缩略图是**异步补进来的**：render 会被反复调用来量高度，所以在 onMount 里
 * 按文件名去要 data URL，拿到一张填一张，不重画整页。
 */
(function (I) {
  const S = {
    thumbs: new Map(), // name -> data URL
    trans: new Map(), // name -> { ok, text, copied }
    ocr: new Map(), // name -> 系统 OCR 认出来的文字
    busy: new Set(), // 正在翻译的 name
    oding: new Set(), // 正在识图的 name
  };

  function kb(n) {
    if (!n) return "";
    return n >= 1024 * 1024 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.round(n / 1024)} KB`;
  }

  function ago(ms) {
    if (!ms) return "";
    const d = Date.now() - ms;
    if (d < 60_000) return "刚刚";
    if (d < 3_600_000) return `${Math.floor(d / 60_000)} 分钟前`;
    if (d < 86_400_000) return `${Math.floor(d / 3_600_000)} 小时前`;
    return `${Math.floor(d / 86_400_000)} 天前`;
  }

  /** 拉缩略图：同一张只请求一次（删掉后清缓存重拉） */
  async function ensureThumb(name) {
    if (S.thumbs.has(name)) return S.thumbs.get(name);
    const url = await I.invoke("clip_thumb", { name });
    S.thumbs.set(name, url);
    return url;
  }

  async function fillThumbs(root) {
    const imgs = [...root.querySelectorAll("img[data-thumb]")];
    for (const img of imgs) {
      const name = img.dataset.thumb;
      try {
        img.src = await ensureThumb(name);
        img.classList.add("on");
      } catch (e) {
        img.replaceWith(Object.assign(document.createElement("i"), { className: "sh-noimg", textContent: "读不出" }));
      }
    }
  }

  /** 「已进剪贴板」标签：同一行只留一个，重复点不会越叠越多（P1-7） */
  function markCopied(box) {
    if (!box) return;
    if (box.querySelector(".sh-tr-c")) return;
    const tag = Object.assign(document.createElement("span"), { className: "sh-tr-c", textContent: "已进剪贴板" });
    box.appendChild(tag);
  }

  function toast(msg) {
    if (I.toast) I.toast(msg);
  }

  async function translate(name, row) {
    if (S.busy.has(name)) return;
    S.busy.add(name);
    const box = row && row.querySelector(".sh-tr");
    if (box) box.innerHTML = `<span class="dim">正在译…（要点时间，别关面板）</span>`;
    try {
      const r = await I.invoke("clip_translate", { name });
      S.trans.set(name, { ok: true, text: r.text || "" });
      // 译完直接进剪贴板：面板是 NOACTIVATE 窗口，选字复制很别扭
      if (r.text) {
        try {
          await I.invoke("clip_set_text", { text: r.text });
          S.trans.get(name).copied = true;
        } catch (e) {
          I.log && I.log(`译文没进剪贴板：${e}`);
        }
      }
    } catch (e) {
      S.trans.set(name, { ok: false, text: String(e && e.message ? e.message : e) });
    } finally {
      S.busy.delete(name);
    }
    const now = S.trans.get(name);
    if (box && now) {
      box.innerHTML = now.ok
        ? `<span class="sh-tr-t" data-shot-copytr="${I.esc(name)}" title="点一下再把译文复制一遍">${I.esc(now.text)}</span>${
            now.copied ? `<span class="sh-tr-c">已进剪贴板</span>` : ""
          }`
        : `<span class="sh-tr-e">${I.esc(now.text)}</span>`;
    }
  }

  I.registry.defineModule({
    id: "clip",
    title: "截图",
    icon: I.icons.clip,
    tint: "clip",
    order: 60,

    render: ({ data }) => {
      const d = data || {};
      const shots = d.shots || [];
      const hot = d.hotkey || "Alt+Shift+S";

      const btn = `<button class="sh-new" data-shot-new title="框选一块区域（${I.esc(hot)}）">
        <b>截一张</b><span>${I.esc(hot)}</span></button>`;
      const dirBtn = `<button class="sh-dir" data-shot-dir title="打开截图保存目录">打开目录</button>`;

      if (!shots.length) {
        return `<div class="sh-top">${btn}${dirBtn}
          <span class="sh-count">还没有截图</span></div>
          <div class="state"><div class="state-txt">
            <b>还没截过</b>
            <span class="dim">按 ${I.esc(hot)}（或点上面那个按钮）拉一块区域，截完自动进剪贴板，也留在这里</span>
          </div></div>`;
      }

      const rows = shots
        .map((s) => {
          const tr = S.trans.get(s.name);
          const trHtml = tr
            ? tr.ok
              ? `<span class="sh-tr-t" data-shot-copytr="${I.esc(s.name)}" title="点一下再复制一遍">${I.esc(tr.text)}</span>${
                  tr.copied ? `<span class="sh-tr-c">已进剪贴板</span>` : ""
                }`
              : `<span class="sh-tr-e">${I.esc(tr.text)}</span>`
            : "";
          const ocrText = S.ocr.get(s.name) || s.ocr || "";
          const ocrHtml = ocrText
            ? `<div class="sh-ocr" title="系统 OCR 认出的文字（已存索引，本地搜索能搜到）">${I.esc(ocrText)}</div>`
            : "";
          return `<div class="sh-row" data-shot-row="${I.esc(s.name)}">
            <div class="sh-thumb" data-shot-open="${I.esc(s.name)}" title="点一下打开大图"><img data-thumb="${I.esc(
              s.name
            )}" alt="" /></div>
            <div class="sh-main">
              <div class="sh-line">
                <span class="sh-dim">${s.w}×${s.h}</span>
                <span class="sh-meta">${I.esc(kb(s.bytes))} · ${I.esc(ago(s.at_ms))}</span>
              </div>
              <div class="sh-tr">${trHtml}</div>
              ${ocrHtml}
            </div>
            <div class="sh-acts">
              <button class="sh-act" data-shot-open="${I.esc(s.name)}" title="用系统看图程序打开">打开</button>
              <button class="sh-act" data-shot-copy="${I.esc(s.name)}" title="再复制一次到剪贴板">复制</button>
              <button class="sh-act ocr" data-shot-ocr="${I.esc(s.name)}" title="用 Windows 自带 OCR 提取图里的文字（已存索引，搜索能搜到）">${
                S.oding.has(s.name) ? "识别中…" : "识图"
              }</button>
              <button class="sh-act tr" data-shot-tr="${I.esc(s.name)}" title="${
                d.can_translate ? `译成${I.esc(d.to || "中文")}（${I.esc(d.channel || "Magpie 网关")}）` : "这条通道还没配 key"
              }">译</button>
              <button class="sh-act" data-shot-stash="${I.esc(s.name)}" title="再存一份到剪贴板中转站">存中转</button>
              <button class="sh-act del" data-shot-del="${I.esc(s.name)}" title="删除这张截图">删除</button>
            </div>
          </div>`;
        })
        .join("");

      return `<div class="sh-top">${btn}${dirBtn}<span class="sh-count">${d.total || shots.length} 张 · 留最近 60 张 · 截完自动识别文字</span></div>
        <div class="sh-list">${rows}</div>`;
    },

    footer: (data) => {
      if (!data) return "";
      const ch = data.channel || "Magpie 网关";
      return I.esc(
        data.can_translate
          ? `存在 ${data.dir}｜译成 ${data.to || "中文"} 走 ${ch}，点了才调一次`
          : `存在 ${data.dir}｜${ch} 还没配 key（设置页「翻译」里换通道或填 key）`
      );
    },

    onMount: (root) => {
      fillThumbs(root);
      // 壳会在每次 render 后都调这个钩子（量高度也会触发），所以监听只绑一次
      if (root.dataset.shBound === "1") return;
      root.dataset.shBound = "1";
      root.addEventListener("click", async (ev) => {
        const t = ev.target.closest(
          "[data-shot-new],[data-shot-copy],[data-shot-tr],[data-shot-copytr],[data-shot-open],[data-shot-del],[data-shot-dir],[data-shot-ocr],[data-shot-stash]"
        );
        if (!t) return;
        ev.stopPropagation();
        if (t.dataset.shotOcr) {
          const name = t.dataset.shotOcr;
          if (S.oding.has(name)) return;
          S.oding.add(name);
          t.disabled = true;
          t.textContent = "识别中…";
          try {
            const text = await I.invoke("clip_ocr", { name });
            S.ocr.set(name, text);
            toast("认出来了 · 已在本地搜索里可搜");
            I.store.refresh("clip");
          } catch (e) {
            toast(`没认出来：${e}`);
          } finally {
            S.oding.delete(name);
            t.disabled = false;
            t.textContent = "识图";
          }
          return;
        }
        if (t.dataset.shotStash) {
          t.disabled = true;
          try {
            const msg = await I.invoke("clip_to_stash", { name: t.dataset.shotStash });
            toast(`${msg} · 按 Alt+V 查看`);
            I.store.refresh("tray");
          } catch (e) {
            toast(`没存进去：${e}`);
          } finally {
            t.disabled = false;
          }
          return;
        }
        if (t.dataset.shotDir !== undefined) {
          try {
            await I.invoke("clip_open_dir");
          } catch (e) {
            toast(`打不开目录：${e}`);
          }
          return;
        }
        if (t.dataset.shotOpen) {
          try {
            await I.invoke("clip_open_shot", { name: t.dataset.shotOpen });
          } catch (e) {
            toast(`打不开这张图：${e}`);
          }
          return;
        }
        if (t.dataset.shotDel) {
          const name = t.dataset.shotDel;
          t.disabled = true;
          try {
            await I.invoke("clip_delete_shot", { name });
            S.thumbs.delete(name);
            S.trans.delete(name);
            toast("已删除截图");
            I.store.refresh("clip");
          } catch (e) {
            t.disabled = false;
            toast(`删除失败：${e}`);
          }
          return;
        }
        if (t.dataset.shotCopytr) {
          const tr = S.trans.get(t.dataset.shotCopytr);
          if (!tr || !tr.ok) return;
          try {
            await I.invoke("clip_set_text", { text: tr.text });
            tr.copied = true;
            markCopied(t.closest(".sh-tr"));
          } catch (e) {
            toast(`复制失败：${e}`);
          }
          return;
        }
        if (t.dataset.shotNew !== undefined) {
          try {
            await I.invoke("clip_begin");
          } catch (e) {
            toast(`开不了框选：${e}`);
          }
          return;
        }
        if (t.dataset.shotCopy) {
          try {
            const msg = await I.invoke("clip_copy_shot", { name: t.dataset.shotCopy });
            t.textContent = "已复制";
            setTimeout(() => (t.textContent = "复制"), 1200);
            I.log && I.log(msg);
          } catch (e) {
            t.textContent = "失败";
            setTimeout(() => (t.textContent = "复制"), 1200);
          }
          return;
        }
        if (t.dataset.shotTr) {
          const row = t.closest("[data-shot-row]");
          t.disabled = true;
          await translate(t.dataset.shotTr, row);
          t.disabled = false;
        }
      });
    },

    barItem: () => `<span class="bi-ico clip-ico">${I.icons.clip}</span>`,
  });
})(window.Atoll);