/* 截图（模块 id: clip）—— 数据来自后端 clip.rs
 *
 * 这一页做四件事：列最近的截图、再复制一次、翻译（默认走本机 Magpie 网关，点了才调）、开框选。
 * 缩略图是**异步补进来的**：render 会被反复调用来量高度，所以在 onMount 里
 * 按文件名去要 data URL，拿到一张填一张，不重画整页。
 */
(function (I) {
  const S = {
    thumbs: new Map(), // name -> data URL
    trans: new Map(), // name -> { ok, text }
    busy: new Set(), // 正在翻译的 name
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

  /** 拉缩略图：同一张只请求一次 */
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

  async function translate(name, row) {
    if (S.busy.has(name)) return;
    S.busy.add(name);
    const box = row.querySelector(".sh-tr");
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
      const hot = d.hotkey || "Alt+`";

      const btn = `<button class="sh-new" data-shot-new title="框选一块区域（${I.esc(hot)}）">
        <b>截一张</b><span>${I.esc(hot)}</span></button>`;

      if (!shots.length) {
        return `<div class="sh-top">${btn}</div>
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
          return `<div class="sh-row" data-shot-row="${I.esc(s.name)}">
            <div class="sh-thumb"><img data-thumb="${I.esc(s.name)}" alt="" /></div>
            <div class="sh-main">
              <div class="sh-line">
                <span class="sh-dim">${s.w}×${s.h}</span>
                <span class="sh-meta">${I.esc(kb(s.bytes))} · ${I.esc(ago(s.at_ms))}</span>
              </div>
              <div class="sh-tr">${trHtml}</div>
            </div>
            <div class="sh-acts">
              <button class="sh-act" data-shot-copy="${I.esc(s.name)}">复制</button>
              <button class="sh-act tr" data-shot-tr="${I.esc(s.name)}" title="${
                d.can_translate ? `译成${I.esc(d.to || "中文")}（${I.esc(d.channel || "Magpie 网关")}）` : "这条通道还没配 key"
              }">译</button>
            </div>
          </div>`;
        })
        .join("");

      return `<div class="sh-top">${btn}<span class="sh-count">${d.total || shots.length} 张 · 留最近 60 张</span></div>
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
        const t = ev.target.closest("[data-shot-new],[data-shot-copy],[data-shot-tr],[data-shot-copytr]");
        if (!t) return;
        ev.stopPropagation();
        if (t.dataset.shotCopytr) {
          const tr = S.trans.get(t.dataset.shotCopytr);
          if (!tr || !tr.ok) return;
          try {
            await I.invoke("clip_set_text", { text: tr.text });
            tr.copied = true;
            t.after(Object.assign(document.createElement("span"), { className: "sh-tr-c", textContent: "已进剪贴板" }));
          } catch (e) {
            I.toast && I.toast(`复制失败：${e}`);
          }
          return;
        }
        if (t.dataset.shotNew !== undefined) {
          try {
            await I.invoke("clip_begin");
          } catch (e) {
            I.toast && I.toast(`开不了框选：${e}`);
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

    barItem: () => I.badge("clip", I.icons.clip),
  });
})(window.Atoll);
