/* 设置窗 · 分组页渲染（常规 / 外观 / 岛与长条 / 模块管理） */
(function (I) {
  const B = I.__prefs;
  const f = B.f;
  const S = B.state;

  const cfg = f.cfg, ui = f.ui, ap = f.ap, barCfg = f.barCfg,
    seg = f.seg, sw = f.sw, row = f.row, chip = f.chip, esc = f.esc, t = f.t,
    isEnabled = f.isEnabled, select = f.select, num = f.num;
  const PRESET_FONTS = f.PRESET_FONTS;

  function pageGeneral() {
    const c = cfg();
    const u = ui();
    const langCur = u.lang || "system";
    const fsMode = u.fullscreen_avoid === false ? "off" : u.fullscreen_avoid === "keep" || u.fullscreen_avoid === "off" ? u.fullscreen_avoid : "hide";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.general"))}</div>
      <div class="set-card">
        ${row(
          t("set.lang"),
          t("set.lang.desc"),
          seg("lang", langCur, [
            { v: "zh", label: t("set.lang.zh") },
            { v: "en", label: t("set.lang.en") },
            { v: "system", label: t("set.lang.system") },
          ]),
          { k: "lang", kw: "language 语言 autostart 开机 自启" }
        )}
        ${row(t("set.autostart"), t("set.autostart.desc"), sw("autostart", !!u.autostart), {
          k: "autostart", kw: "autostart 开机 自启 startup",
        })}
        ${row(t("set.paused"), t("set.paused.desc"), sw("ui-paused", !!u.paused), {
          k: "paused", kw: "pause 暂停 勿扰 dnd quiet",
        })}
        ${row(
          t("set.fullscreen_mode"),
          t("set.fullscreen_mode.desc"),
          seg("fullscreen-mode", fsMode, [
            { v: "hide", label: t("set.fullscreen_mode.hide") },
            { v: "keep", label: t("set.fullscreen_mode.keep") },
            { v: "off", label: t("set.fullscreen_mode.off") },
          ]),
          { k: "fullscreen_avoid", kw: "fullscreen 全屏 游戏 hide keep off" }
        )}
        ${row(t("set.privacy"), t("set.privacy.desc"), sw("privacy", c.privacy !== false), {
          k: "privacy", kw: "privacy 隐私 脱敏 mask account",
        })}
      </div>
    </div>`;
  }

  function pageAppearance() {
    const a = ap();
    const font = a.font || "system";
    const isPreset = PRESET_FONTS.includes(font);
    const fs = Number(a.font_size) || 14;
    const sc = Number(a.scale) || 1;
    const themeCur = cfg().theme || "auto";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.appearance"))}</div>
      <div class="set-card">
        ${row(
          t("set.theme"),
          t("set.theme.desc"),
          seg("theme", themeCur, [
            { v: "ink", label: t("set.theme.ink") },
            { v: "porcelain", label: t("set.theme.porcelain") },
            { v: "aurora", label: t("set.theme.aurora") },
            { v: "auto", label: t("set.theme.auto") },
          ]),
          { k: "theme", kw: "theme 主题 dark 深色 light 浅色 aurora" }
        )}
        <div class="set-ctl-row">
          <div class="set-l"><b>${esc(t("set.font"))}</b><span>${esc(t("set.font.desc"))}</span></div>
          <div class="chips" style="padding-top:4px">
            ${PRESET_FONTS.map((fn) => chip(t("set.font." + fn), `data-act="font" data-val="${fn}"`, font === fn)).join("")}
          </div>
          <div class="set-form" style="flex-basis:100%; padding-top:4px">
            <input class="set-in grow" id="fontCustom" data-change="font-custom" placeholder="${esc(
              t("set.font.custom_ph")
            )}" value="${isPreset ? "" : esc(font)}" />
            <button class="chip" data-act="font-custom">${esc(t("set.font.custom"))}</button>
          </div>
        </div>
        ${row(
          t("set.font_size"),
          t("set.font_size.desc"),
          seg("font-size", fs, [12, 13, 14, 15, 16].map((n) => ({ v: n, label: String(n) + " px" }))),
          { k: "font_size", kw: "font 字体 size 字号" }
        )}
        ${row(
          t("set.scale"),
          t("set.scale.desc"),
          seg("scale", sc, [0.9, 1.0, 1.1, 1.2].map((n) => ({ v: n, label: Math.round(n * 100) + "%" }))),
          { k: "scale", kw: "scale 缩放 zoom" }
        )}
        ${row(
          t("set.radius"),
          t("set.radius.desc"),
          seg("radius", a.radius === "square" ? "square" : "round", [
            { v: "round", label: t("set.radius.round") },
            { v: "square", label: t("set.radius.square") },
          ]),
          { k: "radius", kw: "radius 圆角 round square" }
        )}
      </div>
    </div>`;
  }

  function barSideHtml(side) {
    const list = (barCfg()[side] || []).slice();
    const rows = list.length
      ? list
          .map((id, i) => {
            const spec = I.registry.get(id);
            const title = spec ? spec.title : id;
            return `<div class="set-item">
              <span class="nm">${esc(title)}</span>
              <button class="mv" data-act="bar-move" data-side="${side}" data-id="${esc(id)}" data-dir="-1" title="上移" ${
              i === 0 ? "disabled" : ""
            }>↑</button>
              <button class="mv" data-act="bar-move" data-side="${side}" data-id="${esc(id)}" data-dir="1" title="下移" ${
              i === list.length - 1 ? "disabled" : ""
            }>↓</button>
              <button class="mv rm" data-act="bar-rm" data-side="${side}" data-id="${esc(id)}" title="移出">✕</button>
            </div>`;
          })
          .join("")
      : `<div class="set-empty">${esc(t("set.bar_empty"))}</div>`;

    const other = side === "left" ? "right" : "left";
    const avail = I.registry
      .list()
      .filter((s) => s.id !== "prefs" && s.id !== "agents" && s.barItem && isEnabled(s.id))
      .filter((s) => !list.includes(s.id) && !(barCfg()[other] || []).includes(s.id));
    const addKey = side === "left" ? "bar.add_left" : "bar.add_right";
    const add =
      avail.length > 0
        ? `<div class="set-avail">${avail
            .map((s) => chip(`${t(addKey)} ${s.title}`, `data-act="bar-add" data-side="${side}" data-id="${s.id}"`))
            .join("")}</div>`
        : "";
    return `<div class="set-block"><div class="set-l"><b>${esc(
      t(side === "left" ? "set.bar_left" : "set.bar_right")
    )}</b></div>${rows}${add}</div>`;
  }

  function pageDock() {
    const w = cfg().window || {};
    const edgeCur = w.edge || "top";
    const u = ui();
    const he = Number(u.hover_expand_ms) || 180;
    const hs = Number(u.hover_switch_ms) || 70;
    const hc = Number(u.hover_close_ms) || 1500;
    const monitors = S.monitors.length
      ? S.monitors.map((m) => (typeof m === "string" ? { name: m, label: m } : m || {})).map((m) => {
          const name = m.name || m.label || "";
          return `<option value="${esc(name)}" ${w.monitor === name ? "selected" : ""}>${esc(m.label || name)}</option>`;
        }).join("")
      : "";
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.dock"))}</div>
      <div class="set-card">
        ${row(
          t("set.dock_edge"),
          t("set.dock_edge.desc"),
          seg("dock", edgeCur, [
            { v: "top", label: t("set.dock_edge.top") },
            { v: "left", label: t("set.dock_edge.left") },
            { v: "right", label: t("set.dock_edge.right") },
          ]),
          { k: "edge", kw: "dock 停靠 edge 边 top left right" }
        )}
        ${row(
          t("set.monitor"),
          t("set.monitor.desc"),
          `<select class="set-sel" data-change="monitor" style="flex:1 1 150px">
            <option value="" ${!w.monitor ? "selected" : ""}>${esc(t("set.monitor.follow"))}</option>
            ${monitors}
          </select>`,
          { k: "monitor", kw: "monitor 显示器 screen 屏幕 display" }
        )}
        ${row(
          t("set.recenter"),
          t("set.recenter.desc"),
          chip(t("set.recenter.btn"), `data-act="recenter"`),
          { k: "recenter", kw: "recenter 复位 锚点 anchor 主屏" }
        )}
      </div>
      <div class="set-card">
        ${f.ctlRow(
          { k: "hover_expand_ms", title: t("set.hover_expand"), desc: t("set.hover_expand.desc"), kw: "hover expand delay 延迟" },
          t("set.hover_expand"),
          t("set.hover_expand.desc"),
          `<div class="set-form">${num("hoverExpandMs", he, 60, 600, 20, 'data-change="hover-expand"')}<span class="dim">ms</span></div>`
        )}
        ${f.ctlRow(
          { k: "hover_switch_ms", title: t("set.hover_switch"), desc: t("set.hover_switch.desc"), kw: "switch debounce 防抖" },
          t("set.hover_switch"),
          t("set.hover_switch.desc"),
          `<div class="set-form">${num("hoverSwitchMs", hs, 0, 300, 10, 'data-change="hover-switch"')}<span class="dim">ms</span></div>`
        )}
        ${row(
          t("set.hover_close"),
          t("set.hover_close.desc"),
          seg("hover-close", hc <= 1000 ? 800 : hc >= 2200 ? 3000 : 1500, [
            { v: 800, label: t("set.hover_close.800") },
            { v: 1500, label: t("set.hover_close.1500") },
            { v: 3000, label: t("set.hover_close.3000") },
          ]),
          { k: "hover_close_ms", kw: "close 离开 合上 延迟 delay" }
        )}
        ${row(t("set.remember_page"), t("set.remember_page.desc"), sw("remember-page", !!u.remember_last_page), {
          k: "remember_last_page", kw: "remember 记忆 上次页 tab",
        })}
        ${row(
          t("set.wheel_speed"),
          t("set.wheel_speed.desc"),
          seg("wheel-speed", u.wheel_speed || "normal", [
            { v: "slow", label: t("set.wheel_speed.slow") },
            { v: "normal", label: t("set.wheel_speed.normal") },
            { v: "fast", label: t("set.wheel_speed.fast") },
          ]),
          { k: "wheel_speed", kw: "wheel 滚轮 scroll 滚动 speed" }
        )}
      </div>
      <div class="set-card" style="padding:0 12px">${barSideHtml("left")}${barSideHtml("right")}</div>
    </div>`;
  }

  function pageModules() {
    const rows = S.catalog
      .filter((c) => c.id !== "prefs" && c.id !== "settings")
      .map((c) => {
        const on = isEnabled(c.id);
        const page = B.PAGE_BY_MODULE[c.id];
        const summary = on ? t("set.modules.summary") : t("set.modules.disabled");
        const gotoBtn = page
          ? `<button class="chip mini" data-act="goto-page" data-id="${esc(page)}" ${on ? "" : "disabled"}>${esc(t("set.modules.settings"))}</button>`
          : "";
        return `<div class="set-item">
          <span class="nm">${esc(c.title || c.id)}<small>${esc(summary)}</small></span>
          ${sw("module", on, `data-id="${esc(c.id)}"`)}
          ${gotoBtn}
        </div>`;
      })
      .join("");
    return `<div class="pw-page">
      <div class="pw-title">${esc(t("g.modules"))}</div>
      <div class="set-hint">${esc(t("set.modules.desc"))}</div>
      <div class="set-card">${rows || `<div class="set-empty">—</div>`}</div>
    </div>`;
  }

  f.renderers = Object.assign(f.renderers || {}, {
    pageGeneral, pageAppearance, pageDock, pageModules,
  });
})(window.Atoll);
