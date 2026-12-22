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

  let histOpen = false;
  const prevStateByApp = new Map();
  let audioCtx = null;

  /** 柔和提示音（Web Audio 合成，零外部资源；仅在用户开启且非全屏时响） */
  function playChime(kind) {
    try {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return;
      if (!audioCtx) audioCtx = new AC();
      if (audioCtx.state === "suspended") audioCtx.resume().catch(() => {});
      const now = audioCtx.currentTime;
      const playTone = (freq, start, dur, gainPeak) => {
        const osc = audioCtx.createOscillator();
        const gain = audioCtx.createGain();
        osc.type = "sine";
        osc.frequency.setValueAtTime(freq, start);
        gain.gain.setValueAtTime(0.0001, start);
        gain.gain.exponentialRampToValueAtTime(gainPeak, start + 0.015);
        gain.gain.exponentialRampToValueAtTime(0.0001, start + dur);
        osc.connect(gain);
        gain.connect(audioCtx.destination);
        osc.start(start);
        osc.stop(start + dur + 0.02);
      };
      if (kind === "wait") {
        playTone(660, now, 0.14, 0.055);
        playTone(880, now + 0.12, 0.18, 0.055);
      } else if (kind === "err") {
        playTone(330, now, 0.22, 0.06);
      } else {
        playTone(587.3, now, 0.16, 0.045);
      }
    } catch (_) {}
  }

  /** 检测状态跃迁并触发提示音（非全屏 + 开启提示音） */
  function checkTransitions(data) {
    const prefs = (data && data.prefs) || {};
    const rows = rowsOf(data);
    const canSound = !!prefs.sound_notify && !prefs.fullscreen;
    const minMs = Math.max(5, Number(prefs.sound_min_secs || 30)) * 1000;
    for (const r of rows) {
      const cur = r.needs_action ? "wait" : r.state || "";
      const prev = prevStateByApp.get(r.app);
      if (prev !== undefined && prev !== cur && canSound) {
        if (cur === "wait") {
          playChime("wait");
        } else if (cur === "err") {
          playChime("err");
        } else if (prev === "run" && cur === "" && (r.elapsed_ms || 0) >= minMs) {
          playChime("done");
        }
      }
      prevStateByApp.set(r.app, cur);
    }
  }

  function fmtLiveElapsed(startedAt, nowMs) {
    if (!startedAt || startedAt <= 0) return "";
    const sec = Math.max(0, Math.floor((nowMs - startedAt) / 1000));
    const m = Math.floor(sec / 60);
    const s = sec % 60;
    if (m >= 60) {
      const h = Math.floor(m / 60);
      return `${h}:${String(m % 60).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
    }
    return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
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
    if (r.state === "run") {
      const sub = r.subagent_count > 0 ? ` (+${r.subagent_count})` : "";
      return `${r.app} ${proj}${r.activity || "正在跑"}${sub}`;
    }
    if (r.state === "err") {
      return `${r.app} ${proj}${r.activity || "出错了"}`;
    }
    if (!r.online && !r.running) return `${r.app} 没在运行`;
    if (r.activity && r.activity.startsWith("做完了")) return `${r.app} ${r.activity}`;
    return `${r.app} · 在线 · 待命`;
  }

  function stText(r) {
    if (r.needs_action) return r.activity || r.need_text || "等你处理";
    if (r.state === "run") return r.activity || "正在跑";
    if (r.state === "err") return r.activity || "出错了";
    if (!r.online && !r.running) return "没在运行";
    if (r.activity && r.activity.startsWith("做完了")) return r.activity;
    return "在线 · 待命";
  }

  function rowsOf(data) {
    return (data && Array.isArray(data.rows) && data.rows) || [];
  }

  function badgeClass(r) {
    const state = r.state || "";
    return `badge agent${state ? " " + state : ""}${isOff(r) ? " off" : ""}${r.icon ? " has-icon" : ""}`;
  }

  function rowTitle(r) {
    const bits = [r.window || r.activity || r.app];
    if (r.project) bits.push(`项目：${r.project}${r.branch ? " (" + r.branch + ")" : ""}`);
    bits.push("点击跳到窗口");
    return bits.join(" · ");
  }

  function metaHtml(r) {
    const chips = [];
    if (r.project) {
      chips.push(
        `<span class="ag-chip" title="${I.esc(r.branch ? r.project + " · " + r.branch : r.project)}">${I.esc(
          r.project
        )}</span>`
      );
    }
    if (r.subagent_count > 0) {
      chips.push(`<span class="ag-chip sub" title="并发子任务数">+${r.subagent_count}</span>`);
    }
    return chips.join("");
  }

  function tailHtml(r) {
    if (r.approval_id) {
      return "";
    }
    if (r.needs_action) {
      return `<button class="go" data-go="${I.esc(r.app)}" data-need="${I.esc(
        r.need_id
      )}" title="标记已处理，并跳到窗口">去处理</button>`;
    }
    return r.acked ? `<span class="ok">已处理</span>` : "";
  }

  /** 岛内零焦点直批卡片（Allow / Deny / 去窗口） */
  function approvalCardHtml(app, s) {
    if (!s || !s.approval_id) return "";
    const danger = !!s.danger;
    const tool = s.tool_name || "工具调用";
    const preview = s.tool_preview || s.activity || "等待授权执行";
    const pid = s.pid != null ? String(s.pid) : "";
    const proj = s.project || "";
    return `
      <div class="agent-appr-card${danger ? " danger" : ""}" data-appr-id="${I.esc(s.approval_id)}">
        <div class="appr-head">
          <span class="appr-tool">${danger ? "⚠ 高危 · " : ""}${I.esc(tool)}</span>
          ${proj ? `<span class="ag-chip">${I.esc(proj)}</span>` : ""}
        </div>
        <div class="appr-cmd" title="${I.esc(preview)}">${I.esc(preview)}</div>
        <div class="appr-btns">
          <button class="appr-btn allow" data-appr-act="allow" data-appr-id="${I.esc(s.approval_id)}" data-app="${I.esc(app)}" data-pid="${I.esc(pid)}" data-project="${I.esc(proj)}">${danger ? "确认允许" : "允许"}</button>
          <button class="appr-btn deny" data-appr-act="deny" data-appr-id="${I.esc(s.approval_id)}" data-app="${I.esc(app)}" data-pid="${I.esc(pid)}" data-project="${I.esc(proj)}">拒绝</button>
          <button class="appr-btn focus" data-appr-act="fallback" data-appr-id="${I.esc(s.approval_id)}" data-app="${I.esc(app)}" data-pid="${I.esc(pid)}" data-project="${I.esc(proj)}">去窗口</button>
        </div>
      </div>`;
  }

  /** 多会话展开子行（>=2 个会话时渲染） */
  function subSessionsHtml(r) {
    const sessions = Array.isArray(r.sessions) ? r.sessions : [];
    const cards = [];
    if (sessions.length <= 1) {
      if (r.approval_id) {
        cards.push(approvalCardHtml(r.app, sessions[0] || r));
      }
      return cards.join("");
    }
    const nowMs = Date.now();
    const items = sessions
      .map((s) => {
        const tone = s.needs_action ? "wait" : s.coarse || "";
        const live = s.started_at ? fmtLiveElapsed(s.started_at, nowMs) : "";
        const tm = live
          ? `<span class="tm agent-live-tm" data-started-at="${s.started_at}">${live}</span>`
          : s.when
          ? `<span class="tm">${I.esc(s.when)}</span>`
          : "";
        const pid = s.pid != null ? String(s.pid) : "";
        const proj = s.project || s.session_id || "会话";
        const branch = s.branch ? `<span class="sub-br">${I.esc(s.branch)}</span>` : "";
        const subCard = s.approval_id ? approvalCardHtml(r.app, s) : "";
        return `
          <div class="agent-sub-item">
            <div class="agent-sub-row${tone ? " " + tone : ""}" data-app="${I.esc(r.app)}" data-pid="${I.esc(pid)}" data-project="${I.esc(s.project || "")}" title="点击精准跳到该会话窗口">
              <i class="sub-dot ${tone || "idle"}"></i>
              <span class="sub-proj">${I.esc(proj)}</span>
              ${branch}
              <span class="sub-act">${I.esc(s.activity || "待命")}</span>
              <span class="grow"></span>
              ${tm}
            </div>
            ${subCard}
          </div>`;
      })
      .join("");
    return `<div class="agent-sub-list">${items}</div>`;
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
    return `
      <div class="agent-group" data-app="${I.esc(r.app)}">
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
          <button class="row-more" data-row-more="${I.esc(r.app)}" title="更多（上移 / 下移 / 隐藏）">⋯</button>
        </div>
        ${subSessionsHtml(r)}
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
      if (!empty) {
        empty = document.createElement("div");
        empty.className = "agent-empty";
        empty.innerHTML = `<span>暂无运行中的 Agent</span><button class="agent-empty-btn" data-open-agent-prefs="1">+ 添加 / 管理</button>`;
        list.appendChild(empty);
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
      if (!group) {
        const tmp = document.createElement("div");
        tmp.innerHTML = rowHtml(r);
        group = tmp.firstElementChild;
        group.dataset.subSig = subSig;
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

  function setClassIfChanged(node, cls) {
    if (node.className !== cls) node.className = cls;
  }

  function updateHealthDot(bi, data) {
    const broken = (data && data.health && data.health.broken) || [];
    let dot = bi.querySelector(":scope > .hdot");
    if (!broken.length) {
      if (dot) dot.remove();
      return;
    }
    if (!dot) {
      dot = document.createElement("span");
      dot.className = "hdot";
      const agn = bi.querySelector(":scope > .agn");
      bi.insertBefore(dot, agn);
    }
    const first = broken[0];
    const names = broken.map((b) => b.title || b.id).join("、");
    if (dot.dataset.health !== first.id) dot.dataset.health = first.id;
    const title = `模块取不到数据：${names}`;
    if (dot.title !== title) dot.title = title;
  }

  function syncBadgeCount(badge, count) {
    let cnt = badge.querySelector(":scope > .agb-cnt");
    if (count > 1) {
      if (!cnt) {
        cnt = document.createElement("i");
        cnt.className = "agb-cnt";
        badge.appendChild(cnt);
      }
      const txt = count > 9 ? "9+" : String(count);
      if (cnt.textContent !== txt) cnt.textContent = txt;
    } else if (cnt) {
      cnt.remove();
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

    const desired = rows.map((r) => r.app);
    box.querySelectorAll(".agb[data-agent]").forEach((node) => {
      if (!desired.includes(node.dataset.agent)) node.remove();
    });
    for (const r of rows) {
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
        badge.innerHTML = I.agentSvg(r);
        box.appendChild(badge);
      } else {
        setClassIfChanged(badge, `agb${toneOf(r) ? " " + toneOf(r) : ""}${isOff(r) ? " off" : ""}`);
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
        )}" title="${I.esc(msgOf(r))}">${I.agentSvg(r)}${cnt}</span>`;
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

  I.registry.defineModule({
    id: "agents",
    title: "Agent 状态",
    icon: I.icons.user,
    tint: "",
    order: 20,

    render: ({ data }) => {
      const rows = rowsOf(data);
      const list = rows.length
        ? rows.map(rowHtml).join("")
        : `<div class="agent-empty"><span>暂无运行中的 Agent</span><button class="agent-empty-btn" data-open-agent-prefs="1">+ 添加 / 管理</button></div>`;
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
