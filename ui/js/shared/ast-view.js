/* 环礁助手 · 视图片段（独立窗与抽屉面板共用，纯字符串模板，零 DOM 依赖）
 *
 * I.astView = {
 *   ring(done, attrs),        // 「环 + 豆」复选钮：未完成为空环，完成后环内落一颗豆
 *   dueTone(todo, now),       // overdue | soon | today | later | ""
 *   groupTodos(todos, now),   // [{ key, label, items }]，顺序：逾期 → 今天 → 随时 → 之后 → 已完成
 *   todoRow(todo, opt),       // opt.del 带删除钮；opt.now 决定 due 色调
 *   todoList(todos, opt),     // 分组列表 / 空态；opt.limit 只保留前 N 条
 *   memRow(mem, opt), memList(mems, opt),
 *   readouts(items),          // 仪表读数：[{ k, v, tone }]
 *   statePill(mood),          // 状态胶囊（与活的环礁同一套语义色）
 * }
 *
 * 约定：所有文本一律走 I.esc；片段里没有 src / href 插值。
 */
(function (I) {
  const ESC_MAP = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
  const esc = I.esc || ((s) => String(s == null ? "" : s).replace(/[&<>"']/g, (c) => ESC_MAP[c]));
  const tr = (k, fb) => (I.t && I.t(k) !== k ? I.t(k) : fb);

  const RING_SVG =
    '<svg viewBox="0 0 16 16" aria-hidden="true" focusable="false">' +
    '<circle class="ast-ring-o" cx="8" cy="8" r="5.4"/>' +
    '<circle class="ast-ring-i" cx="8" cy="8" r="2.1"/></svg>';
  const X_SVG =
    '<svg viewBox="0 0 16 16" aria-hidden="true" focusable="false"><path d="M4.6 4.6l6.8 6.8M11.4 4.6l-6.8 6.8"/></svg>';

  function ring(done, attrs) {
    return (
      '<button type="button" class="ast-ring' +
      (done ? " on" : "") +
      '" ' +
      (attrs || "") +
      ">" +
      RING_SVG +
      "</button>"
    );
  }

  function dueTone(t, now) {
    const at = Number(t && t.due_at);
    if (!at) return "";
    const n = Number(now) || Date.now();
    const diff = at - n;
    if (diff < 0) return "overdue";
    if (diff <= 2 * 3600000) return "soon";
    const d = new Date(at);
    const c = new Date(n);
    if (d.getFullYear() === c.getFullYear() && d.getMonth() === c.getMonth() && d.getDate() === c.getDate()) {
      return "today";
    }
    return "later";
  }

  const GROUPS = [
    ["overdue", "ast.grp.overdue", "逾期"],
    ["today", "ast.grp.today", "今天"],
    ["none", "ast.grp.none", "随时"],
    ["later", "ast.grp.later", "之后"],
    ["done", "ast.grp.done", "已完成"],
  ];

  function groupTodos(todos, now) {
    const map = { overdue: [], today: [], none: [], later: [], done: [] };
    for (const t of todos || []) {
      if (!t) continue;
      if (t.done) {
        map.done.push(t);
        continue;
      }
      const tone = dueTone(t, now);
      // soon（两小时内）与 today 合并成一组：都是「今天要处理」
      const key = tone === "soon" ? "today" : tone;
      (map[key] || map.none).push(t);
    }
    const out = [];
    for (const [key, k, fb] of GROUPS) {
      if (map[key].length) out.push({ key, label: tr(k, fb), items: map[key] });
    }
    return out;
  }

  function delBtn(kind, id) {
    const label = esc(tr("ast.del", "删除"));
    return (
      '<button type="button" class="ast-x-btn" data-del-' +
      kind +
      '="' +
      id +
      '" title="' +
      label +
      '" aria-label="' +
      label +
      '">' +
      X_SVG +
      "</button>"
    );
  }

  function todoRow(t, opt) {
    const o = opt || {};
    const id = esc(String(t && t.id != null ? t.id : ""));
    const done = !!(t && t.done);
    const tone = done ? "" : dueTone(t, o.now);
    const doneLabel = esc(tr("ast.done", "完成"));
    const due = t && t.due_label
      ? '<span class="ast-due' + (tone ? " " + tone : "") + '">' + esc(t.due_label) + "</span>"
      : "";
    return (
      '<div class="ast-row' +
      (done ? " done" : "") +
      '">' +
      ring(
        done,
        'data-ast-toggle="' +
          id +
          '" aria-pressed="' +
          (done ? "true" : "false") +
          '" title="' +
          doneLabel +
          '" aria-label="' +
          doneLabel +
          '"'
      ) +
      '<span class="ast-ttl">' +
      esc((t && t.title) || "") +
      "</span>" +
      due +
      (o.del ? delBtn("todo", id) : "") +
      "</div>"
    );
  }

  function todoList(todos, opt) {
    const o = opt || {};
    const list = (todos || []).filter(Boolean);
    if (!list.length) return '<div class="ast-empty">' + esc(tr("ast.todos.empty", "今日暂无待办")) + "</div>";
    const limit = Number(o.limit) || 0;
    let left = limit;
    let html = "";
    for (const g of groupTodos(list, o.now)) {
      let items = g.items;
      if (limit) {
        if (left <= 0) break;
        if (items.length > left) items = items.slice(0, left);
        left -= items.length;
      }
      html +=
        '<div class="ast-grp' +
        (g.key === "done" ? " done" : "") +
        '"><div class="ast-grp-h"><span>' +
        esc(g.label) +
        "</span><i>" +
        g.items.length +
        "</i></div>" +
        items.map((t) => todoRow(t, o)).join("") +
        "</div>";
    }
    return html;
  }

  const CAT = {
    preference: ["ast.cat.preference", "偏好"],
    fact: ["ast.cat.fact", "事实"],
    habit: ["ast.cat.habit", "习惯"],
  };
  function catLabel(c) {
    const k = CAT[c];
    return k ? tr(k[0], k[1]) : String(c || "");
  }

  function memRow(m, opt) {
    const o = opt || {};
    const id = esc(String(m && m.id != null ? m.id : ""));
    const cat = m && m.category ? '<span class="ast-cat">' + esc(catLabel(m.category)) + "</span>" : "";
    return (
      '<div class="ast-row mem">' +
      cat +
      '<span class="ast-ttl">' +
      esc((m && m.content) || "") +
      "</span>" +
      (o.del ? delBtn("mem", id) : "") +
      "</div>"
    );
  }

  function memList(mems, opt) {
    const o = opt || {};
    const list = (mems || []).filter(Boolean);
    if (!list.length) return '<div class="ast-empty">' + esc(tr("ast.mem.empty", "暂无长期记忆")) + "</div>";
    const limit = Number(o.limit) || 0;
    const items = limit ? list.slice(0, limit) : list;
    return '<div class="ast-grp">' + items.map((m) => memRow(m, o)).join("") + "</div>";
  }

  /** 只返回读数项；外层由调用方包 <div class="ast-ro">（头部位与面板布局不同） */
  function readouts(items) {
    return (items || [])
      .map(
        (it) =>
          '<div class="ast-ro-i' +
          (it && it.tone ? " " + it.tone : "") +
          '"><b>' +
          esc(String(it && it.v != null ? it.v : "")) +
          "</b><span>" +
          esc((it && it.k) || "") +
          "</span></div>"
      )
      .join("");
  }

  const MOODS = ["idle", "think", "speak", "alert", "err", "sleep"];
  function statePill(mood) {
    const m = MOODS.indexOf(mood) >= 0 ? mood : "idle";
    const word = I.atoll && I.atoll.stateWord ? I.atoll.stateWord(m) : m;
    return '<span class="ast-state" data-mood="' + m + '"><i></i>' + esc(word) + "</span>";
  }

  I.astView = { ring, dueTone, groupTodos, todoRow, todoList, memRow, memList, readouts, statePill, catLabel };
})(window.Atoll);
