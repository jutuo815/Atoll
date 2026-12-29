/* 环礁助手独立窗（仪表舱）逻辑：对话 / 待办 / 长期记忆 + 语音朗读 + 活的环礁
 *
 * mood 阶梯 W1–W4（夜间不切 sleep：窗口是用户主动打开的）：
 *   W1 speak  = 朗读窗口（按字数估算 speakHold）
 *   W2 think  = chat 在途（带 60s 兜底，Promise.race）
 *   W3 err    = 用户发起的请求失败 / 超时（2.6s 瞬态）
 *   W4 idle   = 其余
 *
 * 视图片段统一走 I.astView（ui/js/shared/ast-view.js），与抽屉面板同一套行 / 复选钮 / 读数。
 */
(function (I) {
  const esc = I.esc;
  const $ = (id) => document.getElementById(id);
  const L = I.atollState || {};
  const K = L.K || {};
  const A = I.atoll || null;
  const V = I.astView || null;
  const CHAT_TIMEOUT_MS = K.CHAT_TIMEOUT_MS || 60000;
  const ERR_HOLD_MS = K.ERR_HOLD_MS || 2600;
  const speakHold =
    L.speakHold || ((t) => Math.min(12000, Math.max(1800, 800 + 210 * Array.from(String(t || "")).length)));
  const SUGS = [
    ["ast.sug.1", "10分钟后提醒我喝水"],
    ["ast.sug.2", "今天有什么安排？"],
    ["ast.sug.3", "记住我习惯用中文交流"],
  ];

  let state = { todos: [], memories: [], messages: [], api_ready: false };
  let busy = false;
  let useClip = false;
  let moodNow = "";
  let moodTimer = 0;
  let speakUntil = 0;
  let errUntil = 0;
  let thinkDeadline = 0;
  let gazeRaf = 0;
  let gazePending = null;

  const tr = (k, fb) => (I.t && I.t(k) !== k ? I.t(k) : fb);
  const hhmm = (ms) => (I.hhmm ? I.hhmm(ms) : "");

  /* ── 头部：环礁 hero（点击 = hop）+ 状态胶囊 + 读数 ─────────── */
  const heroBtn = $("astHero");
  if (heroBtn && A && A.html) heroBtn.innerHTML = A.html("hero", "idle", { decorative: true, gaze: true });
  const heroEl = heroBtn ? heroBtn.querySelector(".live-atoll") : null;
  if (heroBtn) {
    heroBtn.addEventListener("click", () => {
      if (A && A.act) A.act(document, "hop");
    });
  }

  function setGaze(deg, gx, gy) {
    if (!heroEl || !heroEl.style) return;
    heroEl.style.setProperty("--la-gaze", deg.toFixed(1) + "deg");
    heroEl.style.setProperty("--la-gx", (Number(gx) || 0).toFixed(2));
    heroEl.style.setProperty("--la-gy", (Number(gy) || 0).toFixed(2));
  }
  function resetGaze() {
    gazePending = null;
    setGaze(0, 0, 0);
  }
  function onPointerMove(e) {
    if (!heroEl || moodNow !== "idle" || (A && A.reduced && A.reduced())) return resetGaze();
    gazePending = { x: e.clientX, y: e.clientY };
    if (gazeRaf) return;
    gazeRaf = requestAnimationFrame(() => {
      gazeRaf = 0;
      const p = gazePending;
      gazePending = null;
      if (!p || moodNow !== "idle") return;
      const r = heroEl.getBoundingClientRect();
      const dx = p.x - (r.left + r.width / 2);
      const dy = p.y - (r.top + r.height / 2);
      const d = L.gazeAngle ? L.gazeAngle(dx, dy) : 0;
      const o = L.gazeOffset ? L.gazeOffset(dx, dy) : { x: 0, y: 0 };
      setGaze(d, o.x, o.y);
    });
  }

  /* ── mood（W1–W4） ─────────────────────────────────────────── */
  function curMood() {
    const now = Date.now();
    if (L.deriveWindowMood) return L.deriveWindowMood({ now, speakUntil, busy, thinkDeadline, errUntil });
    if (speakUntil > now) return "speak";
    if (busy && thinkDeadline > now) return "think";
    if (errUntil > now) return "err";
    return "idle";
  }

  function pushMood() {
    const m = curMood();
    if (m === moodNow) return;
    moodNow = m;
    if (A && A.setMood) A.setMood(document, m);
    const winEl = document.querySelector(".ast-win");
    if (winEl && winEl.dataset.mood !== m) winEl.dataset.mood = m;
    const slot = $("astStateSlot");
    if (slot && V) slot.innerHTML = V.statePill(m);
    if (m !== "idle") resetGaze();
  }

  function recheck() {
    if (moodTimer) clearTimeout(moodTimer);
    moodTimer = 0;
    const now = Date.now();
    let at = 0;
    const consider = (t) => {
      if (t > now && (!at || t < at)) at = t;
    };
    if (speakUntil > now) consider(speakUntil);
    if (busy && thinkDeadline > now) consider(thinkDeadline);
    if (errUntil > now) consider(errUntil);
    if (at) {
      moodTimer = setTimeout(() => {
        moodTimer = 0;
        pushMood();
      }, Math.max(40, at - now + 30));
    }
    pushMood();
  }

  /** happy → 手势 hop（不改色）；speak → speakUntil；err → errUntil 瞬态 */
  function flashMood(name, ms) {
    const now = Date.now();
    if (name === "happy") {
      if (A && A.act) A.act(document, "hop");
      return;
    }
    if (name === "speak") speakUntil = Math.max(speakUntil, now + (Number(ms) || 4000));
    else if (name === "err") errUntil = Math.max(errUntil, now + (Number(ms) || ERR_HOLD_MS));
    recheck();
  }

  /* ── 渲染 ─────────────────────────────────────────────────── */
  function renderHeader() {
    const now = Date.now();
    const pending = (state.todos || []).filter((t) => t && !t.done);
    let overdue = 0;
    let today = 0;
    if (V) {
      for (const t of pending) {
        const tone = V.dueTone(t, now);
        if (tone === "overdue") overdue++;
        else if (tone === "today" || tone === "soon") today++;
      }
    }
    const mems = (state.memories || []).length;
    const ro = $("astReadouts");
    if (ro && V) {
      ro.innerHTML = V.readouts([
        { k: tr("ast.ro.todos", "待办"), v: pending.length },
        { k: tr("ast.ro.due", "今日到期"), v: overdue + today, tone: overdue ? "bad" : today ? "warn" : "" },
        { k: tr("ast.ro.mem", "记忆"), v: mems },
      ]);
    }
    const tt = $("astTabTodos");
    if (tt) tt.textContent = pending.length ? String(pending.length) : "";
    const tm = $("astTabMem");
    if (tm) tm.textContent = mems ? String(mems) : "";
    const model = $("astModel");
    if (model) {
      model.classList.toggle("on", !!state.api_ready);
      const sp = model.querySelector("span");
      if (sp) sp.textContent = state.api_ready ? tr("ast.model.ready", "模型就绪") : tr("ast.model.off", "未配置模型");
    }
  }

  function msgRow(m, idx) {
    const when = m.created_at ? hhmm(m.created_at) : "";
    if (m.role === "assistant") {
      return (
        '<article class="ast-msg assistant">' +
        '<header class="ast-msg-h"><i></i><span>' +
        esc(tr("ast.who", "环礁")) +
        "</span>" +
        (when ? "<time>" + esc(when) + "</time>" : "") +
        "</header>" +
        '<div class="ast-msg-b">' +
        esc(m.content || "") +
        "</div>" +
        '<footer class="ast-msg-f">' +
        '<button type="button" class="ast-act" data-speak="' +
        idx +
        '">' +
        esc(tr("ast.speak", "朗读")) +
        "</button>" +
        '<button type="button" class="ast-act" data-copy="' +
        idx +
        '">' +
        esc(tr("ast.copy", "复制")) +
        "</button>" +
        "</footer></article>"
      );
    }
    return (
      '<article class="ast-msg user"><div class="ast-msg-b">' +
      esc(m.content || "") +
      "</div>" +
      (when ? '<time class="ast-msg-t">' + esc(when) + "</time>" : "") +
      "</article>"
    );
  }

  function blankHtml() {
    const stage = A && A.html ? A.html("stage", moodNow || "idle", { decorative: true }) : "";
    const sugs = SUGS.map(
      ([k, fb]) =>
        '<button type="button" class="ast-sug" data-sug="' + esc(tr(k, fb)) + '">' + esc(tr(k, fb)) + "</button>"
    ).join("");
    return (
      '<div class="ast-blank">' +
      stage +
      "<h3>" +
      esc(tr("ast.blank.title", "今天想记点什么？")) +
      "</h3><p>" +
      esc(tr("ast.blank.hint", "直接说一句话就行：记待办、设提醒，或者让我记住你的偏好。")) +
      '</p><div class="ast-sugs">' +
      sugs +
      "</div></div>"
    );
  }

  function pendingHtml() {
    return (
      '<article class="ast-msg assistant pending"><header class="ast-msg-h"><i></i><span>' +
      esc(tr("ast.who", "环礁")) +
      '</span></header><div class="ast-msg-b"><span class="ast-dots"><i></i><i></i><i></i></span><span>' +
      esc(tr("ast.thinking", "思考中…")) +
      "</span></div></article>"
    );
  }

  function renderMessages() {
    const box = $("astMsgs");
    if (!box) return;
    const list = state.messages || [];
    let html = list.length ? list.map(msgRow).join("") : blankHtml();
    if (busy) html += pendingHtml();
    box.innerHTML = html;
    box.scrollTop = box.scrollHeight;
  }

  function renderTodos() {
    const box = $("astTodoList");
    if (box && V) box.innerHTML = V.todoList(state.todos || [], { del: true, now: Date.now() });
  }

  function renderMemories() {
    const box = $("astMemList");
    if (box && V) box.innerHTML = V.memList(state.memories || [], { del: true });
  }

  function renderAll() {
    renderHeader();
    renderMessages();
    renderTodos();
    renderMemories();
  }

  function switchTab(name) {
    document.querySelectorAll(".ast-tab").forEach((b) => {
      const on = b.dataset.tab === name;
      b.classList.toggle("on", on);
      b.setAttribute("aria-selected", on ? "true" : "false");
    });
    const panes = { chat: "paneChat", todos: "paneTodos", memory: "paneMemory" };
    for (const k of Object.keys(panes)) {
      const p = $(panes[k]);
      if (p) p.hidden = k !== name;
    }
    const focusId = name === "chat" ? "astInput" : name === "todos" ? "astTodoIn" : "astMemIn";
    const el = $(focusId);
    if (el) el.focus();
  }

  function setClip(on) {
    useClip = !!on;
    const b = $("astClip");
    if (b) b.setAttribute("aria-pressed", useClip ? "true" : "false");
  }

  /* ── 数据 ─────────────────────────────────────────────────── */
  async function refresh() {
    try {
      state = (await I.invoke("assistant_state")) || state;
      renderAll();
    } catch (_) {
      /* 后台刷新失败保持静默：不弹错、不变色 */
    }
  }

  async function sendChat(text, forceClip) {
    const msg = String(text || "").trim();
    if (!msg || busy) return;
    busy = true;
    thinkDeadline = Date.now() + CHAT_TIMEOUT_MS;
    recheck();
    $("astSend").disabled = true;
    const clip = forceClip || useClip;
    state.messages = [...(state.messages || []), { role: "user", content: msg, created_at: Date.now() }];
    renderMessages();
    let timedOut = false;
    let timer = 0;
    try {
      const timeoutP = new Promise((_, reject) => {
        timer = setTimeout(() => {
          timedOut = true;
          reject(new Error("timeout"));
        }, CHAT_TIMEOUT_MS);
      });
      const res = await Promise.race([
        I.invoke("assistant_chat", { text: msg, includeClipboard: !!clip }),
        timeoutP,
      ]);
      if (res && res.state) state = res.state;
      flashMood("happy", 1200);
    } catch (e) {
      const content = timedOut
        ? tr("ast.chat.timeout", "请求超时（60 秒），已中止。")
        : `${tr("ast.chat.error", "出错：")}${e && e.message ? e.message : e}`;
      state.messages = [...(state.messages || []), { role: "assistant", content, created_at: Date.now() }];
      flashMood("err", ERR_HOLD_MS);
    } finally {
      if (timer) clearTimeout(timer);
      busy = false;
      thinkDeadline = 0;
      $("astSend").disabled = false;
      setClip(false);
      renderAll();
      recheck();
      $("astInput").focus();
    }
  }

  async function applySeed(seed) {
    if (!seed) return;
    switchTab("chat");
    if (seed === "__CLIP__") {
      setClip(true);
      await sendChat("请帮我总结并提炼剪贴板里的关键信息", true);
    } else {
      $("astInput").value = seed;
      $("astInput").focus();
    }
  }

  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
    } catch (_) {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      try {
        document.execCommand("copy");
      } catch (__) {}
      ta.remove();
    }
    if (I.toast) I.toast(tr("ast.copied", "已复制"));
  }

  /* ── 事件 ─────────────────────────────────────────────────── */
  document.querySelectorAll(".ast-tab").forEach((b) => {
    b.addEventListener("click", () => switchTab(b.dataset.tab));
  });

  $("astClose").addEventListener("click", () => I.invoke("assistant_close").catch(() => {}));
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") I.invoke("assistant_close").catch(() => {});
  });
  window.addEventListener("pointermove", onPointerMove, { passive: true });
  window.addEventListener("blur", resetGaze);
  document.addEventListener("pointerleave", resetGaze);

  $("astClip").addEventListener("click", () => setClip(!useClip));

  $("astChatForm").addEventListener("submit", (e) => {
    e.preventDefault();
    const v = $("astInput").value;
    $("astInput").value = "";
    void sendChat(v, false);
  });

  $("astTodoForm").addEventListener("submit", async (e) => {
    e.preventDefault();
    const v = $("astTodoIn").value.trim();
    if (!v) return;
    $("astTodoIn").value = "";
    await I.invoke("assistant_add_todo", { title: v, dueAt: null }).catch(() => {});
    await refresh();
  });

  $("astMemForm").addEventListener("submit", async (e) => {
    e.preventDefault();
    const v = $("astMemIn").value.trim();
    if (!v) return;
    $("astMemIn").value = "";
    await I.invoke("assistant_add_memory", { content: v, category: "preference" }).catch(() => {});
    await refresh();
  });

  document.querySelectorAll("[data-quick]").forEach((b) => {
    b.addEventListener("click", () => {
      const q = b.dataset.quick;
      if (q === "总结剪贴板") void sendChat("请帮我总结剪贴板内容", true);
      else void sendChat(q, false);
    });
  });

  $("astClearChat").addEventListener("click", async () => {
    await I.invoke("assistant_clear_messages").catch(() => {});
    await refresh();
  });

  $("astMsgs").addEventListener("click", (e) => {
    const sug = e.target.closest("[data-sug]");
    if (sug) {
      $("astInput").value = sug.dataset.sug || "";
      $("astInput").focus();
      return;
    }
    const sp = e.target.closest("[data-speak]");
    if (sp) {
      const m = (state.messages || [])[Number(sp.dataset.speak)];
      if (m && m.content && I.notifySound) {
        flashMood("speak", speakHold(m.content));
        if (I.notifySound.speakText) void I.notifySound.speakText(m.content);
        else if (I.notifySound.play) void I.notifySound.play("done", "", m.content);
      }
      return;
    }
    const cp = e.target.closest("[data-copy]");
    if (cp) {
      const m = (state.messages || [])[Number(cp.dataset.copy)];
      if (m && m.content) void copyText(m.content);
    }
  });

  $("astTodoList").addEventListener("click", async (e) => {
    const tog = e.target.closest("[data-ast-toggle]");
    if (tog) {
      await I.invoke("assistant_toggle_todo", { id: Number(tog.dataset.astToggle) }).catch(() => {});
      flashMood("happy", 1400);
      return refresh();
    }
    const del = e.target.closest("[data-del-todo]");
    if (del) {
      await I.invoke("assistant_delete_todo", { id: Number(del.dataset.delTodo) }).catch(() => {});
      return refresh();
    }
  });

  $("astMemList").addEventListener("click", async (e) => {
    const del = e.target.closest("[data-del-mem]");
    if (!del) return;
    await I.invoke("assistant_delete_memory", { id: Number(del.dataset.delMem) }).catch(() => {});
    return refresh();
  });

  /* ── 启动 ─────────────────────────────────────────────────── */
  (async function boot() {
    if (window.AtollWinSync) await window.AtollWinSync.boot();
    if (I.cfg && I.cfg.load) await I.cfg.load();
    const cfg = (I.cfg && I.cfg.get && I.cfg.get()) || {};
    const hk = (cfg.hotkeys && cfg.hotkeys.assistant) || "Ctrl+Alt+A";
    const hkEl = $("astHk");
    if (hkEl) hkEl.textContent = hk;
    await refresh();
    try {
      const seed = await I.invoke("assistant_seed");
      if (seed) await applySeed(seed);
    } catch (_) {}
    if (I.listen) {
      I.listen("atoll://assistant-open", (ev) => {
        void refresh();
        if (ev && ev.payload) void applySeed(String(ev.payload));
      });
      I.listen("atoll://cfg-changed", () => void refresh());
    }
    recheck();
    $("astInput").focus();
  })();
})(window.Atoll);
