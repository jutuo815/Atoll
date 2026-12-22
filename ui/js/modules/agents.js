/* Agent 状态（模块 id: agents）
 *
 * 数据契约见 agents.rs。五条硬规则写在这里，别在别处再判断一遍：
 *   · 行内容只来自进程与窗口（没在运行 / 窗口标题 / 在跑但没窗口），不推断任务状态；
 *   · 长条最左：**几个 Agent 几个零缝隙环礁徽章，挨着排**，徽章里只放应用自己的图标；
 *   · 徽章后面跟**一条状态消息**，几秒往上翻一次（上下翻页），文字颜色跟着这条的状态走；
 *   · 待处理的那条不翻页（常驻），徽章豆变琥珀、消息琥珀加粗 + 左侧圆点——「这条在喊你」；
 *   · 消息槽宽度固定、徽章宽度固定：翻页/换字都不改岛宽，避免一长一短地闪。
 */
(function (I) {
  const TONE = {
    wait: { cls: "wait", color: "var(--st-wait)" },
    err: { cls: "err", color: "var(--st-err)" },
    run: { cls: "run", color: "var(--st-run)" },
    "": { cls: "", color: "var(--t2)" },
  };

  /** 一条 Agent 现在的"状态色"：等你 > 出错 > 真在干活 > 开着但闲着（只看读得到的事实） */
  function toneOf(r) {
    if (r.needs_action) return "wait";
    if (r.state === "err") return "err";
    if (r.state === "run") return "run";
    return "";
  }

  const isOff = (r) =>
    r.online === false || (r.online === undefined && r.running === false);

  /** 翻页：旧的往上走、新的从下面进来（180ms，别拖） */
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

  /** 一条 Agent 要说的那句话 */
  function msgOf(r) {
    if (r.needs_action) return `${r.app} ${r.need_text || "等你处理"}`;
    if (r.state === "run") {
      return `${r.app} 正在跑${r.activity ? " · " + r.activity : ""}`;
    }
    if (r.state === "err") {
      return `${r.app} ${r.activity || "出错了"}`;
    }
    if (!r.online && !r.running) return `${r.app} 没在运行`;
    // 在线但没有真实工作信号：稳态显示待命，环礁静止、豆薄荷绿
    return `${r.app} · 在线 · 待命`;
  }

  /** 面板 .st 文案：名字列已有 app，这里只放状态半句 */
  function stText(r) {
    if (r.needs_action) return r.activity || r.need_text || "等你处理";
    if (r.state === "run") return r.activity || "正在跑";
    if (r.state === "err") return r.activity || "出错了";
    if (!r.online && !r.running) return "没在运行";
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
    return (r.window || r.activity || r.app) + " · 点击跳到窗口";
  }

  function tailHtml(r) {
    if (r.needs_action) {
      return `<button class="go" data-go="${I.esc(r.app)}" data-need="${I.esc(
        r.need_id
      )}" title="标记已处理，并跳到窗口">去处理</button>`;
    }
    return r.acked ? `<span class="ok">已处理</span>` : "";
  }

  function rowHtml(r) {
    const when = r.when ? `<span class="tm">${I.esc(r.when)}</span>` : "";
    return `
        <div class="row agent-row${isOff(r) ? " off" : ""}${r.needs_action ? " wait" : ""}" data-app="${I.esc(
          r.app
        )}" data-state="${I.esc(r.state || "")}" title="${I.esc(rowTitle(r))}">
          ${I.agentBadge(r)}
          <span class="name">${I.esc(r.app)}</span>
          <span class="st">${I.esc(stText(r))}</span>
          <span class="grow"></span>
          ${when}
          ${tailHtml(r)}
          <button class="row-more" data-row-more="${I.esc(r.app)}" title="更多（上移 / 下移 / 隐藏）">⋯</button>
        </div>`;
  }

  function patchRow(node, r) {
    const keep = [];
    if (node.classList.contains("hl")) keep.push("hl");
    if (node.classList.contains("menu-open")) keep.push("menu-open");
    const wantCls = `row agent-row${isOff(r) ? " off" : ""}${r.needs_action ? " wait" : ""}${
      keep.length ? " " + keep.join(" ") : ""
    }`;
    if (node.className !== wantCls) node.className = wantCls;
    const state = r.state || "";
    if (node.dataset.state !== state) node.dataset.state = state;
    const title = rowTitle(r);
    if (node.title !== title) node.title = title;
    const badge = node.querySelector(":scope > .badge.agent");
    if (badge) {
      const wantBadge = badgeClass(r);
      if (badge.className !== wantBadge) badge.className = wantBadge;
      // 复用旋转层：只切 .agb-ring 的 src 到对应状态豆色图，节点不销毁、动画不重启
      const ring = badge.querySelector(":scope > .agb-ring");
      if (ring) {
        const src = I.agentRingSrc(toneOf(r), isOff(r));
        if (ring.dataset.ring !== src) {
          ring.dataset.ring = src;
          ring.src = src;
        }
      }
    }
    const name = node.querySelector(":scope > .name");
    if (name && name.textContent !== r.app) name.textContent = r.app;
    const st = node.querySelector(":scope > .st");
    if (st && st.textContent !== stText(r)) st.textContent = stText(r);
    const more = node.querySelector(":scope > .row-more");
    let tm = node.querySelector(":scope > .tm");
    if (r.when) {
      if (!tm) {
        tm = document.createElement("span");
        tm.className = "tm";
        const anchor = node.querySelector(":scope > .go, :scope > .ok, :scope > .row-more");
        node.insertBefore(tm, anchor);
      }
      if (tm.textContent !== r.when) tm.textContent = r.when;
    } else if (tm) {
      tm.remove();
    }
    let go = node.querySelector(":scope > .go");
    let ok = node.querySelector(":scope > .ok");
    if (r.needs_action) {
      if (ok) ok.remove();
      if (!go) {
        go = document.createElement("button");
        go.className = "go";
        go.title = "标记已处理，并跳到窗口";
        node.insertBefore(go, more);
      }
      const need = r.need_id || "";
      if (go.dataset.go !== r.app || go.dataset.need !== need) {
        go.dataset.go = r.app;
        go.dataset.need = need;
        go.disabled = false;
        go.textContent = "去处理";
      }
    } else if (r.acked) {
      if (go) go.remove();
      if (!ok) {
        ok = document.createElement("span");
        ok.className = "ok";
        node.insertBefore(ok, more);
      }
      if (ok.textContent !== "已处理") ok.textContent = "已处理";
    } else {
      if (go) go.remove();
      if (ok) ok.remove();
    }
  }

  /** 面板刷新：按 data-app 复用已有 .agent-row 节点，只改状态 class / 文字 / 时间 */
  function patchPanel(pbody, data) {
    const list = pbody.querySelector(".agent-list");
    if (!list) return;
    const rows = rowsOf(data);
    const byApp = new Map(rows.map((r) => [r.app, r]));
    list.querySelectorAll(".agent-row").forEach((node) => {
      if (!byApp.has(node.dataset.app)) node.remove();
    });
    let empty = list.querySelector(".agent-empty");
    if (!rows.length) {
      if (!empty) {
        empty = document.createElement("div");
        empty.className = "agent-empty";
        empty.textContent = "暂无运行中的 Agent";
        list.appendChild(empty);
      }
    } else if (empty) {
      empty.remove();
    }
    for (const r of rows) {
      let node = null;
      for (const n of list.querySelectorAll(".agent-row")) {
        if (n.dataset.app === r.app) {
          node = n;
          break;
        }
      }
      if (!node) {
        const tmp = document.createElement("div");
        tmp.innerHTML = rowHtml(r);
        node = tmp.firstElementChild;
        list.appendChild(node);
      } else {
        patchRow(node, r);
      }
    }
    // 仅当集合或顺序变化时重排（常规刷新不动节点，环礁动画不重启）
    const want = rows.map((r) => r.app);
    const cur = [...list.querySelectorAll(".agent-row")].map((n) => n.dataset.app);
    if (want.join("\u0001") !== cur.join("\u0001")) {
      const hidden = list.querySelector(".agent-hidden");
      for (const app of want) {
        const node = [...list.querySelectorAll(".agent-row")].find(
          (n) => n.dataset.app === app
        );
        if (node) list.insertBefore(node, hidden || null);
      }
    }
    let hidden = list.querySelector(".agent-hidden");
    if (data && data.hidden) {
      if (!hidden) {
        hidden = document.createElement("div");
        hidden.className = "row muted agent-hidden";
        hidden.innerHTML = `<span class="name" style="width:auto"></span>`;
        list.appendChild(hidden);
      }
      const span = hidden.querySelector(".name");
      const text = `另有 ${data.hidden} 条也在等你`;
      if (span.textContent !== text) span.textContent = text;
      if (list.lastElementChild !== hidden) list.appendChild(hidden);
    } else if (hidden) {
      hidden.remove();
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

  /** 长条刷新：按 data-agent 复用 .agb 节点与正在旋转的 .agb-ring <img>，只改属性/文字/ring src */
  function syncBar(bi, data) {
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
        const tmp = document.createElement("span");
        tmp.innerHTML = `<span></span>`;
        badge = tmp.firstElementChild;
        badge.className = `agb${toneOf(r) ? " " + toneOf(r) : ""}${isOff(r) ? " off" : ""}`;
        badge.dataset.agent = r.app;
        badge.innerHTML = I.agentSvg(r);
        box.appendChild(badge);
      } else {
        setClassIfChanged(badge, `agb${toneOf(r) ? " " + toneOf(r) : ""}${isOff(r) ? " off" : ""}`);
        // 复用旋转层：只切 .agb-ring 的 src 到对应状态豆色图，<img> 不销毁、匀速动画不重启
        const ring = badge.querySelector(":scope > .agb-ring");
        if (ring) {
          const src = I.agentRingSrc(toneOf(r), isOff(r));
          if (ring.dataset.ring !== src) {
            ring.dataset.ring = src;
            ring.src = src;
          }
        }
      }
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
      .map(
        (r) =>
          `<span class="agb${toneOf(r) ? " " + toneOf(r) : ""}${isOff(r) ? " off" : ""}" data-agent="${I.esc(
            r.app
          )}" title="${I.esc(msgOf(r))}">${I.agentSvg(r)}</span>`
      )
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
        : `<div class="agent-empty">暂无运行中的 Agent</div>`;
      const hidden =
        data && data.hidden
          ? `<div class="row muted agent-hidden"><span class="name" style="width:auto">另有 ${data.hidden} 条也在等你</span></div>`
          : "";
      return `<div class="agent-list">${list}${hidden}</div>`;
    },

    patch: (pbody, { data }) => patchPanel(pbody, data),

    barItem,

    /** 长条最左：复用节点增量刷新 */
    syncBar: (bi, { data }) => syncBar(bi, data),

    /** 上下翻页：有活儿的时候每 3.2s 换一条；待处理常驻不翻 */
    tickBar: (el, now) => {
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