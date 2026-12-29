/* Agent 状态 · 纯 DOM 小工具（从 agents.js 拆出，保持单文件 ≤ 700 行） */
(function (I) {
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

  /* ── 徽章内核热更新 ──────────────────────────────────────────
   * 背景：增量刷新过去只 patch 外圈 .agb-ring，.agb-core 里的 .agb-ico / .agb-ch
   * 完全不动，导致后台 10 秒后抽到图标 / 换图标 / 改首字时，徽章卡死在旧内容。
   * 这里只替换 .agb-core 内部内容，绝不碰兄弟 .agb-ring（不打断旋转动画）。 */
  function syncBadgeCore(badge, row) {
    if (!badge) return;
    const rev = row && row.icon_rev != null ? String(row.icon_rev) : "";
    const letter = I.agentLetter(row);
    const hasIcon = !!(row && row.icon);
    // 有 / 无图标切换时同步 has-icon class（旧逻辑只在首次渲染写）
    badge.classList.toggle("has-icon", hasIcon);
    const core = badge.querySelector(":scope > .agb-core");
    if (!core) return;
    const ico = core.querySelector(":scope > .agb-ico");
    const ch = core.querySelector(":scope > .agb-ch");
    const revChanged = (badge.dataset.iconRev || "") !== rev;
    const letterChanged = (badge.dataset.letter || "") !== letter;
    if (hasIcon) {
      const src = row.icon ? I.attrUrl(row.icon) : "";
      // 图标版本变化、节点缺失或换源时才重建内核；静止的字母层同理
      if (revChanged || !ico || ico.getAttribute("src") !== src) {
        core.innerHTML = I.agentCoreInner(row);
      }
    } else if (letterChanged || !ch) {
      core.innerHTML = I.agentCoreInner(row);
    }
    badge.dataset.iconRev = rev;
    badge.dataset.letter = letter;
  }

  /* ── 8 细态文案 ──────────────────────────────────────────────
   * fine_state 缺失 / 未知时返回 ""，由 agents.js 回退到既有 state 逻辑（向后兼容，不得报错）。
   * 状态机 §2.3 里的 wait_approval / wait_input 归一到契约 §2.6 的 wait。 */
  function normalizeFine(row) {
    const fs = row && row.fine_state;
    if (fs === "wait_approval" || fs === "wait_input") return "wait";
    return fs || "";
  }

  /** 完成态耗时：优先 elapsed_ms，缺省用 started_at 到现在的差值；都拿不到返回 0 */
  function doneDurationMs(row) {
    let ms = Number(row && row.elapsed_ms);
    if (!Number.isFinite(ms) || ms <= 0) {
      const st = Number(row && row.started_at);
      ms = Number.isFinite(st) && st > 0 ? Date.now() - st : 0;
    }
    return Math.max(0, ms);
  }

  function fmtDoneDuration(row) {
    const sec = Math.floor(doneDurationMs(row) / 1000);
    if (sec < 60) return `${sec} 秒`;
    const m = Math.floor(sec / 60);
    const s = sec % 60;
    if (m < 60) return `${m} 分 ${s} 秒`;
    const h = Math.floor(m / 60);
    return `${h} 小时 ${m % 60} 分`;
  }

  function fineStateText(row) {
    switch (normalizeFine(row)) {
      case "thinking":
        return "思考中…";
      case "run":
        return "正在生成";
      case "tool":
        return `正在用 ${(row && row.tool_name) || "工具"}`;
      case "compacting":
        return "整理上下文…";
      case "wait":
        return "等你审批";
      case "done":
        return `做完了 · 用时 ${fmtDoneDuration(row)}`;
      case "err":
        return "出错";
      case "idle":
        return "在线 · 待命";
      default:
        return "";
    }
  }

  /* ── 探针诊断（diag 可能为 null）────────────────────────────
   * 契约 §2.6：{ process, uia, io_stream, watch, title, verdict }，每层 { ok, hit, detail, ms }。
   * 任一层缺失就跳过，不抛错；整体缺失时返回 ""，面板布局完全不变。 */
  const DIAG_LAYERS = [
    ["process", "进程"],
    ["uia", "UIA"],
    ["io_stream", "IO流"],
    ["watch", "监听"],
    ["title", "标题"],
  ];

  function diagHtml(row) {
    const d = row && row.diag;
    if (!d || typeof d !== "object") return "";
    const layers = DIAG_LAYERS.map(([key, label]) => {
      const L = d[key];
      if (!L || typeof L !== "object") return "";
      const cls = L.ok === false ? "bad" : L.hit ? "hit" : "ok";
      const mark = L.ok === false ? "✕" : L.hit ? "✓" : "○";
      const ms = L.ms != null ? `${L.ms}ms` : "";
      return `<div class="ad-layer ${cls}" title="${I.esc(L.detail || "")}">
        <span class="ad-mark">${mark}</span><span class="ad-name">${label}</span><span class="ad-detail">${I.esc(L.detail || "")}</span><span class="ad-ms">${ms}</span>
      </div>`;
    }).join("");
    if (!layers.trim() && !d.verdict) return "";
    return `<div class="agent-diag" data-agent-diag-panel="${I.esc(row.app)}">
      ${d.verdict ? `<div class="ad-verdict">${I.esc(d.verdict)}</div>` : ""}
      <div class="ad-layers">${layers}</div>
    </div>`;
  }

  /** 竖排轨道排序优先级：待审批 > 出错 > 运行 > 空闲（契约 §2.6）；同优先级保持原顺序 */
  function toneRank(row) {
    if (row.needs_action) return 0;
    if (row.state === "err") return 1;
    if (row.state === "run") return 2;
    return 3;
  }

  /* ── 纯 HTML 片段构建（从 agents.js 拆出，控制单文件行数）────────────── */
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

  function metaHtml(r) {
    const parts = [];
    if (r.project) {
      const meta = r.branch ? `${r.project} · ${r.branch}` : r.project;
      parts.push(`<span class="ag-meta" title="${I.esc(meta)}">${I.esc(meta)}</span>`);
    }
    if (r.subagent_count > 0) {
      parts.push(`<span class="ag-sub-cnt" title="并发子任务数">+${r.subagent_count}</span>`);
    }
    return parts.join("");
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
        <div class="appr-head${danger ? " danger" : ""}">
          <span class="appr-tool">${I.esc(tool)}</span>
          ${proj ? `<span class="ag-meta">${I.esc(proj)}</span>` : ""}
        </div>
        <div class="appr-cmd" title="${I.esc(preview)}">${I.esc(preview)}</div>
        <div class="appr-btns">
          <button class="appr-btn focus" data-appr-act="fallback" data-appr-id="${I.esc(s.approval_id)}" data-app="${I.esc(app)}" data-pid="${I.esc(pid)}" data-project="${I.esc(proj)}">去窗口</button>
          <button class="appr-btn deny" data-appr-act="deny" data-appr-id="${I.esc(s.approval_id)}" data-app="${I.esc(app)}" data-pid="${I.esc(pid)}" data-project="${I.esc(proj)}">拒绝</button>
          <button class="appr-btn allow" data-appr-act="allow" data-appr-id="${I.esc(s.approval_id)}" data-app="${I.esc(app)}" data-pid="${I.esc(pid)}" data-project="${I.esc(proj)}">${danger ? "确认允许" : "允许"}</button>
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

  function emptyHtml(data) {
    const n = Number(data && data.summary && data.summary.configured) || 0;
    const msg = n > 0 ? `已添加 ${n} 个 Agent · 当前均未运行` : "暂无运行中的 Agent";
    const btn = n > 0 ? "管理 Agent" : "+ 添加 / 管理";
    return `<div class="agent-empty"><span>${msg}</span><button type="button" class="agent-empty-btn" data-open-agent-prefs="1">${btn}</button></div>`;
  }

  function historyHtml(data, histOpen) {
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
        <button type="button" class="agent-hist-toggle" data-agent-hist-toggle="1" aria-expanded="${histOpen ? "true" : "false"}">
          <span>最近完成（${hist.length}）</span>
          <span>${histOpen ? "收起 ▴" : "展开 ▾"}</span>
        </button>
        ${rows}
      </div>`;
  }

  I.agentDom = {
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
    approvalCardHtml,
    subSessionsHtml,
    emptyHtml,
    historyHtml,
  };
})(window.Atoll);
