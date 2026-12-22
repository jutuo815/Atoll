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
    if (r.state === "run") return "run"; // Rust 端按 CPU 占用判定的「真在跑」
    return "";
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
    // 本地数据源（OpenCode / Antigravity / 信号）给的「做完了 · xxx」「最近活动 x 分钟前」
    const a = String(r.activity || "");
    if (a.startsWith("做完了") || a.startsWith("最近活动") || a.startsWith("用时")) return `${r.app} ${a}`;
    if (!r.running) return `${r.app} 没在运行`;
    return `${r.app} · ${r.activity || "在跑"}`;
  }

  /** 徽章内层：单个 SVG（clipPath 裁 Logo + g.mk-spin 环礁）；外层 agb 只管状态色与尺寸 */
  function icoOnly(r) {
    return I.agentSvg(r);
  }

  /** 模块健康微状态（独立于 Agent 行）：有模块取不到数据才出现的小点 */
  function healthDot(data) {
    const broken = (data && data.health && data.health.broken) || [];
    if (!broken.length) return "";
    const names = broken.map((b) => b.title || b.id).join("、");
    const first = broken[0];
    return `<span class="hdot" data-health="${I.esc(first.id)}" title="模块取不到数据：${I.esc(names)}"></span>`;
  }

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

  I.registry.defineModule({
    id: "agents",
    title: "Agent 状态",
    icon: I.icons.user,
    tint: "",
    order: 20,

    render: ({ data }) => {
      const rows = (data.rows || [])
        .map((r) => {
          const off = r.running === false ? " off" : "";
          const wait = r.needs_action ? " wait" : "";
          // 行尾：待处理给主按钮，处理完给一句话，其余留空
          const tail = r.needs_action
            ? `<button class="go" data-go="${I.esc(r.app)}" data-need="${I.esc(
                r.need_id
              )}" title="标记已处理，并把这个应用的窗口提到前面">去处理</button>`
            : r.acked
            ? `<span class="ok">已处理</span>`
            : "";
          const when = r.when ? `<span class="tm">${I.esc(r.when)}</span>` : "";
          return `
        <div class="row agent-row${off}${wait}" data-app="${I.esc(r.app)}" data-state="${I.esc(
            r.state || ""
          )}" title="${I.esc((r.window || r.activity || r.app) + " · 点击跳到窗口")}">
          ${I.agentBadge(r)}
          <span class="name">${I.esc(r.app)}</span>
          <span class="st">${I.esc(r.activity)}</span>
          <span class="grow"></span>
          ${when}
          ${tail}
          <button class="row-more" data-row-more="${I.esc(r.app)}" title="更多（上移 / 下移 / 隐藏）">⋯</button>
        </div>`;
        })
        .join("");
      const hidden = data.hidden
        ? `<div class="row muted"><span class="name" style="width:auto">另有 ${data.hidden} 条也在等你</span></div>`
        : "";
      return rows + hidden;
    },

    footer: (data) => {
      const broken = (data && data.health && data.health.broken) || [];
      const health = broken.length
        ? ` · ⚠ ${broken.map((b) => I.esc(b.title || b.id)).join("、")} 取不到数据`
        : "";
      return (
        `只报读得到的事实（进程 / 窗口 / 本地库 / 信号桥接：思考中·等审批·完成·报错·耗时）` +
        (data.source ? ` · ${I.esc(data.source)}` : "") +
        health
      );
    },

    /** 长条最左：一排零缝隙环礁徽章（挨着）+ 一条会上下翻页的状态消息 */
    barItem: ({ data }) => {
      const rows = (data && data.rows) || [];
      if (!rows.length) {
        return `<span class="agbs"><span class="agb">${I.agentSvg({ letter: "·" })}</span></span><span class="txt">没有 Agent</span>`;
      }

      const pills = rows
        .map((r) => {
          const t = TONE[toneOf(r)];
          return `<span class="agb${t.cls ? " " + t.cls : ""}${
            r.running === false ? " off" : ""
          }" data-agent="${I.esc(r.app)}" title="${I.esc(msgOf(r))}">${icoOnly(r)}</span>`;
        })
        .join("");

      // 待处理的第一条常驻；没有待处理就按顺序翻
      const first = rows.find((r) => r.needs_action) || rows[0];
      const msgs = rows.map((r) => ({ app: r.app, text: msgOf(r), color: TONE[toneOf(r)].color }));
      const pinned = !!first.needs_action;

      return `<span class="agbs">${pills}</span>${healthDot(data)}<span class="agn${pinned ? " wait" : ""}" data-agent="${I.esc(
        first.app
      )}" data-msgs="${I.esc(JSON.stringify(msgs))}" data-pin="${pinned ? 1 : 0}"><b style="color:${
        TONE[toneOf(first)].color
      }">${I.esc(msgOf(first))}</b></span>`;
    },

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