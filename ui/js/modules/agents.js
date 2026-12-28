/* Agent 状态（模块 id: agents · v2 多会话 + 实时计时 + 岛内零焦点直批 + 完成历史 + 柔和提示音）
 *
 * 数据契约见 agents.rs。核心原则：
 *   · 只画读得到的事实，不推断任务状态；
 *   · 长条最左：每个 Agent 一颗 26×26 环礁徽章，多会话时右下角显示数字角标；
 *   · 待审批/待处理常驻不翻页（琥珀豆 + 琥珀字），运行态实时读秒；
 *   · 面板里多会话按 App 分组展开子会话行，支持岛内零焦点直批（允许 / 拒绝 / 去窗口）与最近完成折叠历史。
 */
(function (I) {
  const TONE = {
    wait: { cls: "wait", color: "var(--st-wait)" },
    err: { cls: "err", color: "var(--st-err)" },
    run: { cls: "run", color: "var(--st-run)" },
    "": { cls: "", color: "var(--t2)" },
  };

  // 纯 DOM 小工具在 agents-dom.js（先于本文件加载）
  const {
    setClassIfChanged,
    updateHealthDot,
    syncBadgeCount,
    syncBadgeCore,
    fineStateText,
    diagHtml,
    toneRank,
    fmtLiveElapsed,
    metaHtml,
    tailHtml,
    subSessionsHtml,
  } = I.agentDom;
  let histOpen = false;
  const prevStateByApp = new Map();
  // 同一 (app, kind) 3 秒内去重，避免后端 atoll://agent-notify 与前端 checkTransitions 双播
  const recentAlertAt = new Map();
  // 面板内「诊断」展开态按 App 记忆：增量刷新不重建节点，只切 class
  const diagOpenByApp = new Set();

  /** 播放提醒：默认走微软在线语音播报（可在设置里切换音色 / 语速 / 柔和提示音） */
  function playAlert(kind, appName) {
    const key = `${appName || ""}|${kind || ""}`;
    const now = Date.now();
    const last = recentAlertAt.get(key) || 0;
    if (now - last < 3000) return;
    recentAlertAt.set(key, now);
    if (I.notifySound && I.notifySound.play) {
      void I.notifySound.play(kind, appName);
    }
  }

  /* Agent 通知配置：事件勾选 / 静默时段 / 暂停（cfg 实时读取） */
  const acfg = () => ((I.cfg && I.cfg.get && I.cfg.get().agents) || {});
  const toMin = (s) => {
    const [h, m] = String(s || "00:00").split(":").map(Number);
    return (h || 0) * 60 + (m || 0);
  };

  /** 本地时间是否落在静默时段 [start, end)，支持跨午夜（22:00–08:00） */
  function inQuietHours() {
    const a = acfg();
    if (!a.quiet_hours) return false;
    const s = toMin(a.quiet_start);
    const e = toMin(a.quiet_end);
    if (s === e) return false;
    const now = new Date();
    const cur = now.getHours() * 60 + now.getMinutes();
    return s < e ? cur >= s && cur < e : cur >= s || cur < e;
  }

  /** 状态跃迁 → 通知事件类型（waiting/needs_action→wait，err/failed→error，low_quota→low_quota，run→空→done） */
  function eventKind(cur, prev, r) {
    if (r.needs_action || cur === "waiting" || cur === "wait") return "wait";
    if (cur === "err" || cur === "failed" || cur === "error") return "error";
    if (cur === "low_quota") return "low_quota";
    if (prev === "run" && cur === "") return "done";
    return "";
  }

  /** 后端会话级通知事件：多会话并发不互相掩盖，审批 / 完成 / 出错精准播报 */
  function handleBackendNotify(ev) {
    if (!ev || !ev.kind) return;
    const a = acfg();
    const ui = (I.cfg && I.cfg.get && I.cfg.get().ui) || {};
    const enabled = Array.isArray(a.notify_events) ? a.notify_events : ["done", "wait", "error"];
    const fullscreen = !!(I.__shell && I.__shell.S && I.__shell.S.fullscreen);
    const canSound = !!a.sound_notify && !ui.paused && !fullscreen && !inQuietHours();
    if (!canSound || !enabled.includes(ev.kind)) return;
    if (ev.kind === "done") {
      const minMs = Math.max(5, Number(a.sound_min_secs || 5)) * 1000;
      const dur = Number(ev.duration_ms || 0);
      // 显式终态（Hook Stop / DB FINISH / Web SSE）无耗时也放行；有耗时则按阈值判断
      if (!ev.explicit_done && dur > 0 && dur < minMs) return;
      if (ev.explicit_done && dur > 0 && dur < minMs) return;
    }
    playAlert(ev.kind, ev.app);
  }

  if (I.listen) {
    I.listen("atoll://agent-notify", (e) => handleBackendNotify(e && e.payload));
  }

  /** 检测状态跃迁并触发提示音（作为兜底：暂停 / 全屏 / 静默时段 / 未勾选事件均不提示） */
  function checkTransitions(data) {
    const prefs = (data && data.prefs) || {};
    const a = acfg();
    const ui = (I.cfg && I.cfg.get && I.cfg.get().ui) || {};
    const rows = rowsOf(data);
    const enabled = Array.isArray(a.notify_events) ? a.notify_events : [];
    const canSound =
      !!a.sound_notify && !ui.paused && !prefs.fullscreen && !inQuietHours();
    const minMs = Math.max(5, Number(a.sound_min_secs || prefs.sound_min_secs || 5)) * 1000;
    for (const r of rows) {
      const cur = r.needs_action ? "wait" : r.state || "";
      const prev = prevStateByApp.get(r.app);
      if (prev !== undefined && prev !== cur && canSound) {
        const kind = eventKind(cur, prev, r);
        if (kind === "wait" && enabled.includes("wait")) {
          playAlert("wait", r.app);
        } else if (kind === "error" && enabled.includes("error")) {
          playAlert("error", r.app);
        } else if (kind === "low_quota" && enabled.includes("low_quota")) {
          playAlert("low_quota", r.app);
        } else if (
          kind === "done" &&
          enabled.includes("done") &&
          (r.fine_state === "done" || (r.elapsed_ms || 0) >= minMs)
        ) {
          playAlert("done", r.app);
        }
      }
      prevStateByApp.set(r.app, cur);
    }
  }

  function toneOf(r) {
    if (r.needs_action) return "wait";
    if (r.state === "err") return "err";
    if (r.state === "run") return "run";
    return "";
  }

  const isOff = (r) =>
    r.online === false || (r.online === undefined && r.running === false);

  function flip(b, text, color) {
    b.style.transition = "transform .16s ease, opacity .16s ease";
    b.style.transform = "translateY(-100%)";
    b.style.opacity = "0";
    setTimeout(() => {
      b.textContent = text;
      b.style.color = color;
      b.style.transition = "none";
      b.style.transform = "translateY(100%)";
      requestAnimationFrame(() => {
        b.style.transition = "transform .18s ease, opacity .18s ease";
        b.style.transform = "translateY(0)";
        b.style.opacity = "1";
      });
    }, 160);
  }

  function msgOf(r) {
    const proj = r.project ? `[${r.project}] ` : "";
    if (r.needs_action) return `${r.app} ${proj}${r.need_text || "等你处理"}`;
    const sub = r.subagent_count > 0 ? ` (+${r.subagent_count})` : "";
    return `${r.app} ${proj}${stText(r)}${sub}`;
  }

  function stText(r) {
    // 优先 8 细态文案；fine_state 缺失 / 未知时回退既有 state 逻辑（向后兼容）
    const fine = fineStateText(r);
    if (fine) return fine;
    if (r.needs_action) return r.activity || r.need_text || "等你处理";
    if (r.state === "run") return r.activity || "正在跑";
    if (r.state === "err") return r.activity || "出错了";
    if (!r.online && !r.running) return "没在运行";
    if (r.activity && r.activity.startsWith("做完了")) return r.activity;
    return "在线 · 待命";
  }

  function emptyHtml(data) {
    const n = Number(data && data.summary && data.summary.configured) || 0;
    const msg = n > 0 ? `已添加 ${n} 个 Agent · 当前均未运行` : "暂无运行中的 Agent";
    const btn = n > 0 ? "管理 Agent" : "+ 添加 / 管理";
    return `<div class="agent-empty"><span>${msg}</span><button class="agent-empty-btn" data-open-agent-prefs="1">${btn}</button></div>`;
  }

  function rowsOf(data) {
    return (data && Array.isArray(data.rows) && data.rows) || [];
  }

  function badgeClass(r) {
    return I.agentBadgeClass(r);
  }

  function rowTitle(r) {
    const bits = [r.window || r.activity || r.app];
    if (r.project) bits.push(`项目：${r.project}${r.branch ? " (" + r.branch + ")" : ""}`);
    bits.push("点击跳到窗口");
    return bits.join(" · ");
  }

  function rowHtml(r) {
    const nowMs = Date.now();
    const live = r.state === "run" && r.started_at ? fmtLiveElapsed(r.started_at, nowMs) : "";
    const when = live
      ? `<span class="tm agent-live-tm" data-started-at="${r.started_at}">${live}</span>`
      : r.when
      ? `<span class="tm">${I.esc(r.when)}</span>`
      : "";
    const cnt = r.session_count > 1 ? `<span class="ag-cnt-pill">${r.session_count} 会话</span>` : "";
    const diagOpen = diagOpenByApp.has(r.app) ? " agent-diag-open" : "";
    // diag 存在才渲染「诊断」入口；缺失时不输出任何额外节点，布局不变
    const diagBtn = r.diag
      ? `<button class="row-diag" data-row-act="diag" data-agent-diag="${I.esc(r.app)}" title="查看探针诊断">诊断</button>`
      : "";
    // 一键「标为误报」：状态不准时记录到本地指标（不上报），供误报率统计
    const fpBtn = r.state
      ? `<button class="row-fp" data-row-act="fp" data-fp-app="${I.esc(r.app)}" data-fp-state="${I.esc(r.state || "")}" data-fp-text="${I.esc(r.text || "")}" title="这条状态不准？标为误报并记录（本地）">误报</button>`
      : "";
    return `
      <div class="agent-group${diagOpen}" data-app="${I.esc(r.app)}">
        <div class="row agent-row${isOff(r) ? " off" : ""}${r.needs_action ? " wait" : ""}" data-app="${I.esc(
          r.app
        )}" data-state="${I.esc(r.state || "")}" data-project="${I.esc(r.project || "")}" title="${I.esc(rowTitle(r))}">
          ${I.agentBadge(r)}
          <span class="name">${I.esc(r.app)}</span>
          ${cnt}
          ${metaHtml(r)}
          <span class="st">${I.esc(stText(r))}</span>
          <span class="grow"></span>
          ${when}
          ${tailHtml(r)}
          ${fpBtn}
          ${diagBtn}
          <button class="row-more" data-row-more="${I.esc(r.app)}" title="更多（上移 / 下移 / 隐藏）">⋯</button>
        </div>
        ${subSessionsHtml(r)}
        ${diagHtml(r)}
      </div>`;
  }

  function historyHtml(data) {
    const hist = (data && Array.isArray(data.history) && data.history) || [];
    if (!hist.length) return "";
    const rows = histOpen
      ? `<div class="agent-hist-list">${hist
          .slice(0, 6)
          .map(
            (h) => `
          <div class="agent-hist-row${h.state === "err" ? " err" : ""}">
            <span class="h-app">${I.esc(h.app)}</span>
            ${h.project ? `<span class="ag-chip">${I.esc(h.project)}</span>` : ""}
            <span class="h-txt" title="${I.esc(h.text)}">${I.esc(h.text)}</span>
            <span class="grow"></span>
            ${h.duration_text ? `<span class="h-dur">${I.esc(h.duration_text)}</span>` : ""}
            <span class="tm">${I.esc(h.when || "")}</span>
          </div>`
          )
          .join("")}</div>`
      : "";
    return `
      <div class="agent-hist">
        <button class="agent-hist-toggle" data-agent-hist-toggle="1">
          <span>最近完成（${hist.length}）</span>
          <span>${histOpen ? "收起 ▴" : "展开 ▾"}</span>
        </button>
        ${rows}
      </div>`;
  }

  /** 更新面板内所有实时读秒标签（每秒一次，不销毁 DOM） */
  function refreshLiveTimers(root) {
    if (!root) return;
    const now = Date.now();
    root.querySelectorAll(".agent-live-tm[data-started-at]").forEach((el) => {
      const st = Number(el.dataset.startedAt || 0);
      if (st > 0) {
        const txt = fmtLiveElapsed(st, now);
        if (el.textContent !== txt) el.textContent = txt;
      }
    });
  }

  /** 面板增量刷新：对单会话普通行做原地 patch（保环礁动画不重启），有审批卡或多会话结构变化时精准更新容器 */
  function patchPanel(pbody, data) {
    checkTransitions(data);
    const list = pbody.querySelector(".agent-list");
    if (!list) return;
    const rows = rowsOf(data);
    const byApp = new Map(rows.map((r) => [r.app, r]));

    list.querySelectorAll(":scope > .agent-group").forEach((node) => {
      if (!byApp.has(node.dataset.app)) node.remove();
    });

    let empty = list.querySelector(":scope > .agent-empty");
    if (!rows.length) {
      const wantHtml = emptyHtml(data);
      if (!empty || empty.outerHTML !== wantHtml) {
        if (empty) empty.remove();
        const tmp = document.createElement("div");
        tmp.innerHTML = wantHtml;
        list.appendChild(tmp.firstElementChild);
      }
    } else if (empty) {
      empty.remove();
    }

    for (const r of rows) {
      let group = null;
      for (const n of list.querySelectorAll(":scope > .agent-group")) {
        if (n.dataset.app === r.app) {
          group = n;
          break;
        }
      }
      const subHtml = subSessionsHtml(r);
      const subSig = subHtml;
      const diagSig = diagHtml(r);
      if (!group) {
        const tmp = document.createElement("div");
        tmp.innerHTML = rowHtml(r);
        group = tmp.firstElementChild;
        group.dataset.subSig = subSig;
        group.dataset.diagSig = diagSig;
        list.appendChild(group);
      } else {
        const rowNode = group.querySelector(":scope > .agent-row");
        if (rowNode) {
          const keep = [];
          if (rowNode.classList.contains("hl")) keep.push("hl");
          if (rowNode.classList.contains("menu-open")) keep.push("menu-open");
          const wantCls = `row agent-row${isOff(r) ? " off" : ""}${r.needs_action ? " wait" : ""}${
            keep.length ? " " + keep.join(" ") : ""
          }`;
          if (rowNode.className !== wantCls) rowNode.className = wantCls;
          const state = r.state || "";
          if (rowNode.dataset.state !== state) rowNode.dataset.state = state;
          const badge = rowNode.querySelector(":scope > .badge.agent");
          if (badge) {
            const wantBadge = badgeClass(r);
            if (badge.className !== wantBadge) badge.className = wantBadge;
            // 热更新 .agb-core（图标 / 首字 / 品牌色）；下方 ring 仍只按状态换 src
            syncBadgeCore(badge, r);
            const ring = badge.querySelector(":scope > .agb-ring");
            if (ring) {
              const src = I.agentRingSrc(toneOf(r), isOff(r));
              if (ring.dataset.ring !== src) {
                ring.dataset.ring = src;
                ring.src = src;
              }
            }
          }
          const st = rowNode.querySelector(":scope > .st");
          const wantSt = stText(r);
          if (st && st.textContent !== wantSt) st.textContent = wantSt;
          // 实时计时 / 时间文本
          const nowMs = Date.now();
          const live = r.state === "run" && r.started_at ? fmtLiveElapsed(r.started_at, nowMs) : "";
          let tm = rowNode.querySelector(":scope > .tm");
          const wantTm = live || r.when || "";
          if (wantTm) {
            if (!tm) {
              tm = document.createElement("span");
              const anchor = rowNode.querySelector(":scope > .go, :scope > .ok, :scope > .row-more");
              rowNode.insertBefore(tm, anchor);
            }
            tm.className = live ? "tm agent-live-tm" : "tm";
            if (live) tm.dataset.startedAt = String(r.started_at);
            else delete tm.dataset.startedAt;
            if (tm.textContent !== wantTm) tm.textContent = wantTm;
          } else if (tm) {
            tm.remove();
          }
          // 尾部按钮（非直批卡时）
          const more = rowNode.querySelector(":scope > .row-more");
          let go = rowNode.querySelector(":scope > .go");
          let ok = rowNode.querySelector(":scope > .ok");
          if (r.needs_action && !r.approval_id) {
            if (ok) ok.remove();
            if (!go) {
              go = document.createElement("button");
              go.className = "go";
              go.title = "标记已处理，并跳到窗口";
              rowNode.insertBefore(go, more);
            }
            const need = r.need_id || "";
            if (go.dataset.go !== r.app || go.dataset.need !== need) {
              go.dataset.go = r.app;
              go.dataset.need = need;
              go.disabled = false;
              go.textContent = "去处理";
            }
          } else if (r.acked && !r.approval_id) {
            if (go) go.remove();
            if (!ok) {
              ok = document.createElement("span");
              ok.className = "ok";
              ok.textContent = "已处理";
              rowNode.insertBefore(ok, more);
            }
          } else {
            if (go) go.remove();
            if (ok) ok.remove();
          }
          // 诊断入口：仅 diag 存在时保留 / 渲染；缺失则移除，不影响既有布局
          let diagBtn = rowNode.querySelector(":scope > .row-diag");
          if (r.diag) {
            if (!diagBtn) {
              diagBtn = document.createElement("button");
              diagBtn.className = "row-diag";
              diagBtn.dataset.rowAct = "diag";
              diagBtn.title = "查看探针诊断";
              diagBtn.textContent = "诊断";
              rowNode.insertBefore(diagBtn, more);
            }
            if (diagBtn.dataset.agentDiag !== r.app) diagBtn.dataset.agentDiag = r.app;
          } else if (diagBtn) {
            diagBtn.remove();
          }
        }
        // 子会话 / 审批卡区域：仅内容变化时更新
        if (group.dataset.subSig !== subSig) {
          group.dataset.subSig = subSig;
          group
            .querySelectorAll(":scope > .agent-sub-list, :scope > .agent-appr-card")
            .forEach((n) => n.remove());
          if (subHtml) {
            const tmp = document.createElement("div");
            tmp.innerHTML = subHtml;
            while (tmp.firstElementChild) group.appendChild(tmp.firstElementChild);
          }
        }
        // 诊断详情块：签名变化时原地替换；展开态由 group 上的 class 记忆，不重建节点
        if (group.dataset.diagSig !== diagSig) {
          group.dataset.diagSig = diagSig;
          group.querySelectorAll(":scope > .agent-diag").forEach((n) => n.remove());
          if (diagSig) {
            const tmp = document.createElement("div");
            tmp.innerHTML = diagSig;
            while (tmp.firstElementChild) group.appendChild(tmp.firstElementChild);
          }
        }
      }
    }

    // 历史折叠区
    const hHtml = historyHtml(data);
    let histNode = list.querySelector(":scope > .agent-hist");
    if (hHtml) {
      if (!histNode || histNode.dataset.sig !== hHtml) {
        if (histNode) histNode.remove();
        const tmp = document.createElement("div");
        tmp.innerHTML = hHtml;
        histNode = tmp.firstElementChild;
        histNode.dataset.sig = hHtml;
        list.appendChild(histNode);
      }
    } else if (histNode) {
      histNode.remove();
    }
  }


  function syncBar(bi, data) {
    checkTransitions(data);
    const rows = rowsOf(data);
    const agbs = bi.querySelector(":scope > .agbs");
    if (!rows.length) {
      if (agbs) agbs.querySelectorAll(".agb[data-agent]").forEach((n) => n.remove());
      let box = agbs;
      if (!box) {
        box = document.createElement("span");
        box.className = "agbs";
        bi.insertBefore(box, bi.firstChild);
      }
      let still = box.querySelector(":scope > .agb:not([data-agent])");
      if (!still) {
        still = document.createElement("span");
        still.className = "agb";
        still.innerHTML = I.agentSvg({ letter: "·" });
        box.appendChild(still);
      }
      if (box.children.length > 1) {
        for (const child of [...box.children]) if (child !== still) child.remove();
      }
      const dot = bi.querySelector(":scope > .hdot");
      if (dot) dot.remove();
      const agn = bi.querySelector(":scope > .agn");
      if (agn) agn.remove();
      let txt = bi.querySelector(":scope > .txt");
      if (!txt) {
        txt = document.createElement("span");
        txt.className = "txt";
        bi.appendChild(txt);
      }
      if (txt.textContent !== "暂无运行中的 Agent") txt.textContent = "暂无运行中的 Agent";
      return;
    }
    const txt = bi.querySelector(":scope > .txt");
    if (txt) txt.remove();
    let box = bi.querySelector(":scope > .agbs");
    if (!box) {
      box = document.createElement("span");
      box.className = "agbs";
      bi.insertBefore(box, bi.firstChild);
    }
    const staticBadge = box.querySelector(":scope > .agb:not([data-agent])");
    if (staticBadge) staticBadge.remove();

    // 竖排轨道按 wait > err > run > idle 排序；横排保持后端行序不变
    const edge = (I.el("atoll") && I.el("atoll").dataset.edge) || "top";
    const vertical = edge === "left" || edge === "right";
    const ordered = vertical ? [...rows].sort((a, b) => toneRank(a) - toneRank(b)) : rows;
    const desired = ordered.map((r) => r.app);
    box.querySelectorAll(".agb[data-agent]").forEach((node) => {
      if (!desired.includes(node.dataset.agent)) node.remove();
    });
    for (const r of ordered) {
      let badge = null;
      for (const child of box.children) {
        if (child.dataset.agent === r.app) {
          badge = child;
          break;
        }
      }
      if (!badge) {
        badge = document.createElement("span");
        badge.className = `agb${toneOf(r) ? " " + toneOf(r) : ""}${isOff(r) ? " off" : ""}`;
        badge.dataset.agent = r.app;
        // 首次渲染同样写热更新标记，后续增量刷新据此比对
        badge.dataset.iconRev = r.icon_rev != null ? String(r.icon_rev) : "";
        badge.dataset.letter = I.agentLetter(r);
        badge.innerHTML = I.agentSvg(r);
        box.appendChild(badge);
      } else {
        setClassIfChanged(badge, `agb${toneOf(r) ? " " + toneOf(r) : ""}${isOff(r) ? " off" : ""}`);
        // 热更新内核（图标 / 首字 / 品牌色）；下方 ring 仍只按状态换 src
        syncBadgeCore(badge, r);
        const ring = badge.querySelector(":scope > .agb-ring");
        if (ring) {
          const src = I.agentRingSrc(toneOf(r), isOff(r));
          if (ring.dataset.ring !== src) {
            ring.dataset.ring = src;
            ring.src = src;
          }
        }
      }
      syncBadgeCount(badge, r.session_count || 0);
      const title = msgOf(r);
      if (badge.title !== title) badge.title = title;
    }
    const cur = [...box.querySelectorAll(":scope > .agb[data-agent]")].map((n) => n.dataset.agent);
    if (desired.join("\u0001") !== cur.join("\u0001")) {
      for (const app of desired) {
        const node = [...box.children].find((n) => n.dataset.agent === app);
        if (node) box.appendChild(node);
      }
    }
    // 竖排：最多展示 3 颗，超出部分在第 3 颗右下角挂 +N 汇总角标；横排不挂
    const VISIBLE_MAX = 3;
    const overflow = vertical ? Math.max(0, rows.length - VISIBLE_MAX) : 0;
    [...box.querySelectorAll(":scope > .agb[data-agent]")].forEach((n, i) => {
      let more = n.querySelector(":scope > .agb-more");
      if (vertical && i === VISIBLE_MAX - 1 && overflow > 0) {
        if (!more) {
          more = document.createElement("i");
          more.className = "agb-more";
          n.appendChild(more);
        }
        more.textContent = `+${overflow}`;
      } else if (more) {
        more.remove();
      }
    });
    updateHealthDot(bi, data);

    const first = rows.find((r) => r.needs_action) || rows[0];
    const msgs = rows.map((r) => ({ app: r.app, text: msgOf(r), color: TONE[toneOf(r)].color }));
    const msgsJson = JSON.stringify(msgs);
    const pinned = !!first.needs_action;
    const firstText = msgOf(first);
    const firstColor = TONE[toneOf(first)].color;
    let agn = bi.querySelector(":scope > .agn");
    if (!agn) {
      agn = document.createElement("span");
      agn.className = "agn";
      agn.appendChild(document.createElement("b"));
      bi.appendChild(agn);
    }
    const b = agn.querySelector("b");
    if (agn.dataset.msgs !== msgsJson) {
      agn.dataset.msgs = msgsJson;
      bi._agnNext = 0;
      bi._agnI = 0;
      if (b.textContent !== firstText) b.textContent = firstText;
      b.style.color = firstColor;
      agn.dataset.agent = first.app;
    } else {
      if (b.textContent !== firstText) b.textContent = firstText;
      if (b.style.color !== firstColor) b.style.color = firstColor;
      if (agn.dataset.agent !== first.app) agn.dataset.agent = first.app;
    }
    const pinValue = pinned ? "1" : "0";
    if (agn.dataset.pin !== pinValue) agn.dataset.pin = pinValue;
    setClassIfChanged(agn, `agn${pinned ? " wait" : ""}`);
  }

  function barItem({ data }) {
    const rows = rowsOf(data);
    if (!rows.length) {
      return `<span class="agbs"><span class="agb">${I.agentSvg({ letter: "·" })}</span></span><span class="txt">暂无运行中的 Agent</span>`;
    }
    const pills = rows
      .map((r) => {
        const cnt =
          r.session_count > 1
            ? `<i class="agb-cnt">${r.session_count > 9 ? "9+" : r.session_count}</i>`
            : "";
        return `<span class="agb${toneOf(r) ? " " + toneOf(r) : ""}${isOff(r) ? " off" : ""}" data-agent="${I.esc(
          r.app
        )}" ${I.agentBadgeAttrs(r)} title="${I.esc(msgOf(r))}">${I.agentSvg(r)}${cnt}</span>`;
      })
      .join("");
    const first = rows.find((r) => r.needs_action) || rows[0];
    const msgs = rows.map((r) => ({ app: r.app, text: msgOf(r), color: TONE[toneOf(r)].color }));
    const pinned = !!first.needs_action;
    return `<span class="agbs">${pills}</span><span class="agn${pinned ? " wait" : ""}" data-agent="${I.esc(
      first.app
    )}" data-msgs="${I.esc(JSON.stringify(msgs))}" data-pin="${pinned ? 1 : 0}"><b style="color:${
      TONE[toneOf(first)].color
    }">${I.esc(msgOf(first))}</b></span>`;
  }

  // 供 app.js 切换历史折叠态
  I.toggleAgentHistory = () => {
    histOpen = !histOpen;
    return histOpen;
  };

  // 诊断展开 / 收起：委托点击，只切 group 上的 class，不重建徽章 / 子会话节点
  document.addEventListener("click", (e) => {
    const btn = e.target.closest("[data-agent-diag]");
    if (!btn) return;
    e.stopPropagation();
    const app = btn.dataset.agentDiag || "";
    if (diagOpenByApp.has(app)) diagOpenByApp.delete(app);
    else diagOpenByApp.add(app);
    const group = btn.closest(".agent-group");
    if (group) group.classList.toggle("agent-diag-open", diagOpenByApp.has(app));
  });

  I.registry.defineModule({
    id: "agents",
    title: "Agent 状态",
    icon: I.icons.user,
    tint: "",
    order: 20,

    render: ({ data }) => {
      const rows = rowsOf(data);
      const list = rows.length ? rows.map(rowHtml).join("") : emptyHtml(data);
      const hidden =
        data && data.hidden
          ? `<div class="row muted agent-hidden"><span class="name" style="width:auto">另有 ${data.hidden} 条也在等你</span></div>`
          : "";
      return `<div class="agent-list">${list}${hidden}${historyHtml(data)}</div>`;
    },

    patch: (pbody, { data }) => patchPanel(pbody, data),

    barItem,

    syncBar: (bi, { data }) => syncBar(bi, data),

    /** 1s 心跳：顺手刷新面板实时读秒 + 3.2s 长条翻页 */
    tickBar: (el, now) => {
      refreshLiveTimers(document.getElementById("pbody"));
      const agn = el.querySelector(".agn");
      const b = agn && agn.querySelector("b");
      if (!b || agn.dataset.pin === "1") return;
      let msgs = [];
      try {
        msgs = JSON.parse(agn.dataset.msgs || "[]");
      } catch (e) {
        return;
      }
      if (msgs.length < 2) return;

      const t = (now instanceof Date ? now.getTime() : Date.now()) || Date.now();
      if (!el._agnNext) {
        el._agnNext = t + 3200;
        el._agnI = 0;
        return;
      }
      if (t < el._agnNext) return;

      el._agnNext = t + 3200;
      el._agnI = ((el._agnI || 0) + 1) % msgs.length;
      const m = msgs[el._agnI];
      agn.dataset.agent = m.app;
      flip(b, m.text, m.color);
    },
  });
})(window.Atoll);
