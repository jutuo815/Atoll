/* 环礁助手（模块 id: assistant · 活的环礁 + 岛下顺序提醒云朵队列 + 待办/记忆/对话）
 *
 * 状态模型（见 dev/preview/live-atoll-ux-spec.md）：
 *   · mood = 单一推导阶梯 R1–R7（paused → speak → alert → sleep(夜) → err → think → idle）
 *   · happy 不是状态，是手势 data-act="hop"；微动作只在 idle 派发（递归单定时器）
 *   · 云朵按 prio 排序、最多 3 条；时长按字数（cloudHold）；hover/focus/隐藏/竖排/展开/全屏全部停表
 *   · 定时器 / 监听器归属集中在 startLifeLoop / stopLifeLoop（禁用即清零）
 */
(function (I) {
  const L = I.atollState || {};
  const A = I.atoll || null;
  const V = I.astView || null;
  const K = L.K || {};
  const ERR_CONFIRM_MS = K.ERR_CONFIRM_MS || 1200;
  const THINK_HOLD_MS = K.THINK_HOLD_MS || 4000;
  const QUEUE_MAX = K.QUEUE_MAX || 3;
  const GAP_MS = K.GAP_MS || 380;
  const ACT_GAP_MS = K.ACT_GAP_MS || 3000;
  const ACT_JITTER_MS = K.ACT_JITTER_MS || 4000;
  const CLOUD_RESUME_MS = K.CLOUD_RESUME_MS || 800;
  const HOLD_POLL_MS = 400;
  const PRIO = L.PRIO || { due: 100, agWait: 90, wxWarn: 85, wxNowcast: 80, quotaLow: 70, soonTodo: 60 };
  const cpLen = L.cpLen || ((s) => Array.from(String(s || "")).length);
  const clampNum = L.clamp || ((v, lo, hi) => Math.min(hi, Math.max(lo, v)));
  const cloudHold = L.cloudHold || ((t) => clampNum(1600 + 110 * cpLen(t), 2600, 9000));
  const speakHold = L.speakHold || ((t) => clampNum(800 + 210 * cpLen(t), 1800, 12000));
  const isNightAt =
    L.isNight ||
    ((t) => {
      const h = new Date(t == null ? Date.now() : t).getHours();
      return h >= 23 || h < 7;
    });

  const spokenIds = new Set();
  const seenUntil = new Map();
  const queue = [];
  const actSeq = [];

  let lifeTimer = null;
  let actChainTimer = null;
  let deriveTimer = null;
  let recheckTimer = null;
  let showTimer = null;
  let holdTimer = null;
  let gapTimer = null;
  let gazeRaf = 0;
  let gazeDirty = false;
  let gazePending = null;
  let gazeBound = false;
  let hoverHold = false;
  let focusHold = false;
  let hopBusyUntil = 0;
  let currentItem = null;
  let cloudBound = false;
  let storeSubscribed = false;
  let cfgSubscribed = false;
  let motionHooked = false;
  let lastMood = "";
  let speakUntil = 0;
  let thinkUntil = 0;
  let errSince = 0;
  let errFlashUntil = 0;

  /* ── 配置 / 快照读取 ─────────────────────────────────────── */
  const cfgAll = () => (I.cfg && I.cfg.get && I.cfg.get()) || {};
  const cfgUi = () => cfgAll().ui || {};
  const snapOf = (id) => (I.store && I.store.get && I.store.get(id)) || {};
  const storeErr = (id) => !!(I.store && I.store.statusOf && I.store.statusOf(id) === "error");
  const isEnabled = () => !I.store || !I.store.isEnabled || I.store.isEnabled("assistant");
  const tr = (k, fb) => (I.t && I.t(k) !== k ? I.t(k) : fb);
  const tOr = (key, vars, fb) => {
    const s = I.t ? I.t(key, vars) : key;
    if (s && s !== key) return s;
    let out = fb != null ? fb : key;
    if (vars) for (const k of Object.keys(vars)) out = out.split("{" + k + "}").join(String(vars[k]));
    return out;
  };

  /* ── 云朵队列：收集（带 prio） ─────────────────────────────── */
  function canEnqueue(key, now) {
    if (!key) return false;
    if ((seenUntil.get(key) || 0) > now) return false;
    if (currentItem && currentItem.key === key) return false;
    return !queue.some((x) => x.key === key);
  }

  /** 收集当前所有真实待提醒事项（纯收集在 atollState.collectReminders，这里叠冷却 / 去重） */
  function collectReminders(astData) {
    const now = Date.now();
    if (cfgUi().paused) return [];
    const d = astData || snapOf("assistant").data || {};
    const items = L.collectReminders
      ? L.collectReminders({
          now,
          cfg: cfgAll(),
          ast: d,
          agentsRows: (snapOf("agents").data && snapOf("agents").data.rows) || [],
          weather: snapOf("weather").data || null,
          quotaRows: (snapOf("quota").data && snapOf("quota").data.rows) || [],
        })
      : [];
    return items.filter((item) => canEnqueue(item.key, now));
  }

  /* ── 云朵气泡：显示 / 停表 / 队列推进 ─────────────────────── */
  function cloudHeld() {
    if (hoverHold || focusHold) return true;
    if (typeof document !== "undefined" && document.hidden) return true;
    const sh = I.__shell;
    if (!sh) return false;
    const S = sh.S || {};
    if (typeof sh.f.vertical === "function" && sh.f.vertical()) return true;
    return !!(S.expanded || S.fullscreen);
  }

  const stopShowTimer = () => { if (showTimer) { clearTimeout(showTimer); showTimer = null; } };
  const stopHoldTimer = () => { if (holdTimer) { clearInterval(holdTimer); holdTimer = null; } };
  function freezeShow(now) {
    if (!currentItem) return;
    stopShowTimer();
    currentItem.held = true;
    currentItem.remain = Math.max(0, currentItem.deadline - now);
  }
  function armShow(now) {
    if (!currentItem) return;
    stopShowTimer();
    const ms = Math.max(0, currentItem.remain);
    currentItem.deadline = now + ms;
    showTimer = setTimeout(onShowTimer, ms);
  }
  function onShowTimer() {
    showTimer = null;
    if (!currentItem) return;
    if (cloudHeld()) return freezeShow(Date.now());
    finishCurrent();
  }
  function armHoldTimer() {
    if (holdTimer) return;
    holdTimer = setInterval(() => {
      if (!currentItem) return stopHoldTimer();
      const now = Date.now();
      const held = cloudHeld();
      if (held && !currentItem.held) freezeShow(now);
      else if (!held && currentItem.held) {
        currentItem.held = false;
        currentItem.remain = Math.max(currentItem.remain, CLOUD_RESUME_MS);
        armShow(now);
      }
    }, HOLD_POLL_MS);
  }

  function startShow(next) {
    const now = Date.now();
    currentItem = next;
    currentItem.remain = cloudHold(next.text);
    currentItem.deadline = now + currentItem.remain;
    seenUntil.set(next.key, now + (next.cooldown || 15 * 60000));
    if (next.todoId && I.invoke) I.invoke("assistant_ack_reminder", { id: next.todoId }).catch(() => {});
    currentItem.held = cloudHeld();
    if (!currentItem.held) armShow(now);
    armHoldTimer();
    syncCloudDom(next);
    pushMood(now);
  }

  function finishCurrent() {
    stopShowTimer();
    stopHoldTimer();
    const had = !!currentItem;
    currentItem = null;
    syncCloudDom(null);
    if (had) pushMood();
    if (queue.length > 0 && !gapTimer) {
      gapTimer = setTimeout(() => { gapTimer = null; pumpQueue(); }, GAP_MS);
    }
  }

  function pumpQueue() {
    if (currentItem || gapTimer) return;
    if (!isEnabled() || cfgUi().paused || queue.length === 0) return syncCloudDom(null);
    if (cloudHeld()) return; // 门关着不取新条（也不消耗）
    startShow(queue.shift());
  }

  function refreshLiveState(astData) {
    const items = collectReminders(astData);
    if (items.length) {
      const merged = queue.concat(items);
      const trimmed = L.trimQueue ? L.trimQueue(merged, QUEUE_MAX) : merged.slice(0, QUEUE_MAX);
      queue.length = 0;
      for (const it of trimmed) queue.push(it);
    }
    pumpQueue();
  }

  function blurIfInside(wrap) {
    if (typeof document === "undefined") return;
    const a = document.activeElement;
    if (a && wrap && wrap.contains && wrap.contains(a) && typeof a.blur === "function") a.blur();
  }

  function renderDots(el, total) {
    if (!el || typeof document === "undefined") return;
    const n = total > 1 ? Math.min(total, 3) : 0;
    if (el.dataset.n === String(n)) return;
    el.dataset.n = String(n);
    while (el.firstChild) el.removeChild(el.firstChild);
    for (let i = 0; i < n; i++) {
      const d = document.createElement("i");
      if (i === 0) d.className = "on";
      el.appendChild(d);
    }
    el.hidden = n === 0;
  }

  function bindCloud() {
    if (cloudBound || typeof document === "undefined") return;
    const wrap = document.getElementById("atollCloudWrap");
    const box = document.getElementById("atollCloud");
    const main = document.getElementById("atollCloudMain") || box;
    const closeBtn = document.getElementById("atollCloudClose");
    if (!wrap || !box || !main) return;
    cloudBound = true;
    const activate = (e) => {
      if (e && e.stopPropagation) e.stopPropagation();
      if (!isEnabled()) return;
      flashMood("happy", 1200);
      finishCurrent();
      if (I.invoke) I.invoke("assistant_open", { seed: "" }).catch(() => {});
      blurIfInside(wrap);
    };
    box.addEventListener("pointerenter", () => (hoverHold = true));
    box.addEventListener("pointerleave", () => (hoverHold = false));
    box.addEventListener("focusin", () => (focusHold = true));
    box.addEventListener("focusout", (e) => {
      if (!e.relatedTarget || !box.contains(e.relatedTarget)) focusHold = false;
    });
    main.addEventListener("click", (e) => {
      if (e.target && e.target.closest && e.target.closest("#atollCloudClose")) return;
      activate(e);
    });
    main.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " " || e.key === "Spacebar") {
        if (e.preventDefault) e.preventDefault();
        activate(e);
      } else if (e.key === "Escape") {
        if (e.stopPropagation) e.stopPropagation();
        finishCurrent();
        blurIfInside(wrap);
      }
    });
    if (closeBtn) {
      closeBtn.addEventListener("click", (e) => {
        if (e.stopPropagation) e.stopPropagation();
        finishCurrent();
        blurIfInside(wrap);
      });
    }
  }

  function syncCloudDom(rem) {
    if (typeof document === "undefined") return;
    bindCloud();
    const wrap = document.getElementById("atollCloudWrap");
    const box = document.getElementById("atollCloud");
    const main = document.getElementById("atollCloudMain");
    const txt = document.getElementById("atollCloudTxt");
    const live = document.getElementById("atollCloudLive");
    const dots = document.getElementById("atollCloudDots");
    if (!wrap || !box || !txt) return;
    const show = Boolean(isEnabled() && !cfgUi().paused && rem && rem.text);
    wrap.hidden = !show;
    box.classList.remove("busy", "warn", "idle");
    box.classList.add((rem && rem.tone) || "idle");
    const text = show ? String(rem.text) : "";
    if (txt.textContent !== text) txt.textContent = text;
    const moreN = show ? queue.length : 0;
    const moreTxt = moreN > 0 ? tOr("ast.cloud.more", { n: moreN }, `还有 ${moreN} 条提醒`) : "";
    if (main && show) {
      const aria = moreTxt ? `${text} · ${moreTxt}` : text;
      if (main.getAttribute("aria-label") !== aria) main.setAttribute("aria-label", aria);
      const hint = tOr("ast.cloud.hint", null, "打开环礁助手");
      const tip = moreTxt ? `${hint} · ${moreTxt}` : hint;
      if (main.getAttribute("title") !== tip) main.setAttribute("title", tip);
    } else if (main && main.hasAttribute("aria-label")) {
      main.removeAttribute("aria-label");
    }
    if (live) {
      const liveText = show ? (moreTxt ? `${text} · ${moreTxt}` : text) : "";
      if (live.textContent !== liveText) live.textContent = liveText;
    }
    renderDots(dots, show ? queue.length + 1 : 0);
    const sh = I.__shell;
    if (sh && sh.S && sh.S.cloudVisible !== show) {
      sh.S.cloudVisible = show;
      if (sh.f && sh.f.syncSize) sh.f.syncSize();
    }
  }

  /* ── mood 推导阶梯（R1–R7） ───────────────────────────────── */
  function agentsBroken() {
    if (I.store && I.store.isEnabled && !I.store.isEnabled("agents")) return false;
    if (storeErr("agents")) return true;
    const rows = (snapOf("agents").data && snapOf("agents").data.rows) || [];
    for (const r of rows) if (r && (r.state === "err" || r.fine_state === "err")) return true;
    return false;
  }
  function runningAgents() {
    const s = (snapOf("agents").data && snapOf("agents").data.summary) || {};
    return Number(s.running) || 0;
  }
  function sampleErr(now) {
    const bad = storeErr("assistant") || agentsBroken() || errFlashUntil > now;
    errSince = L.stepErr ? L.stepErr(errSince, bad, now) : bad ? errSince || now : 0;
    return bad;
  }
  function deriveMood(now) {
    const t = now || Date.now();
    const st = {
      now: t, paused: !!cfgUi().paused, speakUntil, hasItem: !!currentItem,
      night: isNightAt(t), errSince, thinkUntil, running: runningAgents(),
    };
    if (L.deriveMood) return L.deriveMood(st);
    if (st.paused) return "sleep";
    if (st.speakUntil > t) return "speak";
    if (st.hasItem) return "alert";
    if (st.night) return "sleep";
    if (st.errSince && t - st.errSince >= ERR_CONFIRM_MS) return "err";
    if (st.thinkUntil > t || st.running >= 1) return "think";
    return "idle";
  }
  function pushMood(now) {
    const mood = deriveMood(now || Date.now());
    if (mood === lastMood) return;
    lastMood = mood;
    if (A && A.setMood) A.setMood(document, mood);
    if (mood !== "idle") {
      if (actChainTimer) { clearTimeout(actChainTimer); actChainTimer = null; }
      resetGaze();
      return;
    }
    if (actAllowed()) scheduleNextAct(ACT_GAP_MS + Math.floor(Math.random() * ACT_JITTER_MS));
  }
  function scheduleRecheck(now) {
    if (recheckTimer) { clearTimeout(recheckTimer); recheckTimer = null; }
    const st = { now, errSince, errFlashUntil, speakUntil, thinkUntil, running: runningAgents() };
    const at = L.nextRecheck ? L.nextRecheck(st) : 0;
    if (at) recheckTimer = setTimeout(() => { recheckTimer = null; deriveNow(); }, Math.max(40, at - now + 20));
  }
  function deriveNow() {
    const now = Date.now();
    sampleErr(now);
    if (runningAgents() >= 1) thinkUntil = now + THINK_HOLD_MS;
    pushMood(now);
    scheduleRecheck(now);
  }
  function queueDerive(delay) {
    if (deriveTimer) clearTimeout(deriveTimer);
    deriveTimer = setTimeout(() => { deriveTimer = null; deriveNow(); }, delay == null ? 250 : delay);
  }
  function flashGesture(name) {
    if (!A || !A.act) return;
    const ms = A.act(document, name || "hop");
    if (ms > 0) hopBusyUntil = Date.now() + ms + ACT_GAP_MS;
  }
  /** 保留函数名：happy → 手势 hop；speak → speakUntil；err → errFlashUntil；其余只重推 */
  function flashMood(mood, ms) {
    const now = Date.now();
    const dur = Number(ms) || 1800;
    if (mood === "happy") return flashGesture("hop");
    if (mood === "speak") speakUntil = Math.max(speakUntil, now + dur);
    else if (mood === "err") errFlashUntil = Math.max(errFlashUntil, now + dur);
    deriveNow();
  }

  /* ── 微动作链（只在 idle 派发，递归单定时器） ─────────────── */
  function actAllowed() {
    if (typeof document === "undefined" || document.hidden) return false;
    if (A && A.reduced && A.reduced()) return false;
    if (lastMood !== "idle" || cfgUi().paused || isNightAt(Date.now()) || !isEnabled()) return false;
    const sh = I.__shell;
    return !(sh && sh.S && sh.S.fullscreen);
  }
  function pickNextAct() {
    const prev = actSeq.length ? actSeq[actSeq.length - 1] : "";
    const act = L.pickAct ? L.pickAct(prev, actSeq) : "blink";
    actSeq.push(act);
    if (actSeq.length > 8) actSeq.shift();
    return act;
  }
  function scheduleNextAct(delay) {
    if (actChainTimer || !actAllowed()) return;
    const wait = Math.max(300, delay == null ? ACT_GAP_MS + Math.floor(Math.random() * ACT_JITTER_MS) : delay);
    actChainTimer = setTimeout(tickAct, wait);
  }
  function tickAct() {
    actChainTimer = null;
    if (!actAllowed()) { if (A && A.clearActs) A.clearActs(document); return; }
    const now = Date.now();
    if (hopBusyUntil > now) return scheduleNextAct(hopBusyUntil - now + 60);
    const ms = A && A.act ? A.act(document, pickNextAct()) : 0;
    if (!ms) return;
    scheduleNextAct(ms + ACT_GAP_MS + Math.floor(Math.random() * ACT_JITTER_MS));
  }
  function stopActChain() {
    if (actChainTimer) { clearTimeout(actChainTimer); actChainTimer = null; }
    if (A && A.clearActs) A.clearActs(document);
  }

  /* ── 视线跟随（仅面板 hero，±26°） ────────────────────────── */
  function gazeAllowed() {
    if (typeof document === "undefined" || document.hidden) return false;
    if (A && A.reduced && A.reduced()) return false;
    if (lastMood !== "idle" || cfgUi().paused) return false;
    const sh = I.__shell;
    return !!(sh && sh.S && sh.S.expanded);
  }
  function resetGaze() {
    if (gazeRaf && typeof cancelAnimationFrame === "function") cancelAnimationFrame(gazeRaf);
    gazeRaf = 0;
    gazePending = null;
    if (!gazeDirty || typeof document === "undefined") return;
    gazeDirty = false;
    document.querySelectorAll(".live-atoll.gaze").forEach((el) => {
      if (!el.style) return;
      if (el.style.getPropertyValue("--la-gaze") !== "0deg") el.style.setProperty("--la-gaze", "0deg");
      el.style.setProperty("--la-gx", "0");
      el.style.setProperty("--la-gy", "0");
    });
  }
  function applyGaze() {
    gazeRaf = 0;
    const p = gazePending;
    gazePending = null;
    if (!p || !p.el || !gazeAllowed()) return;
    const r = p.el.getBoundingClientRect ? p.el.getBoundingClientRect() : null;
    if (!r || !r.width) return;
    const dx = p.x - (r.left + r.width / 2);
    const dy = p.y - (r.top + r.height / 2);
    const d = L.gazeAngle ? L.gazeAngle(dx, dy) : 0;
    const o = L.gazeOffset ? L.gazeOffset(dx, dy) : { x: 0, y: 0 };
    gazeDirty = true;
    p.el.style.setProperty("--la-gaze", d.toFixed(1) + "deg");
    p.el.style.setProperty("--la-gx", o.x.toFixed(2));
    p.el.style.setProperty("--la-gy", o.y.toFixed(2));
  }
  function onPointerMove(e) {
    if (!gazeAllowed()) return resetGaze();
    const el = document.querySelector(".live-atoll.hero.gaze");
    if (!el) return;
    gazePending = { x: e.clientX, y: e.clientY, el };
    if (gazeRaf || typeof requestAnimationFrame !== "function") return;
    gazeRaf = requestAnimationFrame(applyGaze);
  }
  function bindGaze() {
    if (gazeBound || typeof window === "undefined" || !window.addEventListener) return;
    gazeBound = true;
    window.addEventListener("pointermove", onPointerMove, { passive: true });
    window.addEventListener("blur", resetGaze);
    const dw = document.getElementById("drawer");
    if (dw) dw.addEventListener("pointerleave", resetGaze);
  }
  function unbindGaze() {
    if (!gazeBound || typeof window === "undefined" || !window.removeEventListener) return;
    gazeBound = false;
    window.removeEventListener("pointermove", onPointerMove);
    window.removeEventListener("blur", resetGaze);
    const dw = document.getElementById("drawer");
    if (dw) dw.removeEventListener("pointerleave", resetGaze);
  }

  /* ── 生命周期：5s tick + 订阅（禁用即清零） ───────────────── */
  function lifeTick() {
    if (typeof document === "undefined") return;
    if (!isEnabled()) return stopLifeLoop();
    if (document.hidden) return;
    refreshLiveState();
    deriveNow();
    const sh = I.__shell;
    if (!(sh && sh.S && sh.S.expanded)) resetGaze();
    if (lastMood === "idle" && !actChainTimer && actAllowed()) {
      scheduleNextAct(ACT_GAP_MS + Math.floor(Math.random() * ACT_JITTER_MS));
    }
  }

  function subscribeStore() {
    if (storeSubscribed || !I.store || !I.store.subscribe) return;
    storeSubscribed = true;
    I.store.subscribe((id) => {
      if (!isEnabled()) return stopLifeLoop();
      if (id === null) {
        if (!lifeTimer) startLifeLoop();
        return;
      }
      if (id === "agents" || id === "weather" || id === "quota" || id === "assistant") {
        const astSnap = I.store.get ? I.store.get("assistant") : null;
        if (id === "assistant" && astSnap && astSnap.data) speakReminders(astSnap.data);
        if (!lifeTimer) startLifeLoop();
        refreshLiveState();
        queueDerive(250);
      }
    });
  }

  function subscribeCfg() {
    if (cfgSubscribed || !I.cfg || !I.cfg.subscribe) return;
    cfgSubscribed = true;
    I.cfg.subscribe(() => {
      if (typeof document === "undefined") return;
      if (!isEnabled()) return stopLifeLoop();
      if (!lifeTimer) return startLifeLoop();
      lastMood = ""; // 语言 / 文案可能变：强制重写一次 aria-label / title
      deriveNow();
      refreshLiveState();
    });
  }

  function stopLifeLoop() {
    if (lifeTimer) { clearInterval(lifeTimer); lifeTimer = null; }
    if (actChainTimer) clearTimeout(actChainTimer);
    if (deriveTimer) clearTimeout(deriveTimer);
    if (recheckTimer) clearTimeout(recheckTimer);
    if (gapTimer) clearTimeout(gapTimer);
    actChainTimer = deriveTimer = recheckTimer = gapTimer = null;
    stopShowTimer();
    stopHoldTimer();
    if (gazeRaf && typeof cancelAnimationFrame === "function") cancelAnimationFrame(gazeRaf);
    gazeRaf = 0;
    gazePending = null;
    actSeq.length = 0;
    hopBusyUntil = 0;
    currentItem = null;
    if (A && A.clearActs) A.clearActs(document);
    resetGaze();
    unbindGaze();
    syncCloudDom(null);
    lastMood = "";
  }

  function startLifeLoop() {
    subscribeStore();
    subscribeCfg();
    if (!isEnabled()) return stopLifeLoop();
    if (typeof document === "undefined") return;
    if (A && A.onMotionChange && !motionHooked) {
      motionHooked = true;
      A.onMotionChange(() => {
        if (A.reduced && A.reduced()) { stopActChain(); resetGaze(); return; }
        deriveNow();
        if (actAllowed()) scheduleNextAct(ACT_GAP_MS);
      });
    }
    bindCloud();
    bindGaze();
    deriveNow();
    refreshLiveState();
    if (lifeTimer) return;
    lifeTimer = setInterval(lifeTick, 5000);
    if (actAllowed()) scheduleNextAct(ACT_GAP_MS + Math.floor(Math.random() * ACT_JITTER_MS));
  }

  /* ── 面板文案 / 语音 ──────────────────────────────────────── */
  function isNightOrPaused() {
    return !!cfgUi().paused || isNightAt(Date.now());
  }
  function heroSummary(astData) {
    if (currentItem) return currentItem.text;
    const d = astData || snapOf("assistant").data || {};
    const pending = Number(d.pending_count) || 0;
    if (pending > 0) return `今日还有 ${pending} 项待办`;
    return isNightOrPaused() ? "小憩中" : "全岛状态正常";
  }
  function briefText(data) {
    const todos = (data && data.todos) || [];
    if (!todos.length) return "今天暂无待办事项。";
    const top = todos
      .slice(0, 3)
      .map((t) => (t.due_label ? `${t.due_label} ${t.title}` : t.title))
      .join("，");
    return `今天还有 ${data.pending_count || todos.length} 项待办：${top}`;
  }
  function speakReminders(data) {
    if (!data || !data.voice_remind || !Array.isArray(data.due_reminders)) return;
    if (cfgUi().paused) return;
    for (const r of data.due_reminders) {
      if (!r || !r.id || spokenIds.has(r.id)) continue;
      spokenIds.add(r.id);
      if (I.invoke) I.invoke("assistant_ack_reminder", { id: r.id }).catch(() => {});
      const text = `提醒：${r.title || ""}`;
      flashMood("speak", speakHold(text));
      if (I.notifySound && I.notifySound.play) void I.notifySound.play("done", "", text);
    }
  }

  /* ── 模块定义 ─────────────────────────────────────────────── */
  I.registry.defineModule({
    id: "assistant",
    title: "环礁助手",
    icon: I.icons.sparkle,
    tint: "assistant",
    order: 15,

    render: ({ data }) => {
      const d = data || {};
      const todos = d.todos || [];
      const mood = deriveMood(Date.now());
      const cfg = cfgAll();
      const hot = (cfg.hotkeys && cfg.hotkeys.assistant) || "Ctrl+Alt+A";
      const heroTitle = tr("ast.open.title", "打开环礁助手窗口");
      const heroAtoll = A && A.html ? A.html("hero", mood, { decorative: true, gaze: true }) : "";
      const now = Date.now();
      const tones = V ? todos.map((t) => V.dueTone(t, now)) : [];
      const overdue = tones.filter((k) => k === "overdue").length;
      const dueToday = tones.filter((k) => k === "overdue" || k === "today" || k === "soon").length;
      const rows = V
        ? V.todoList(todos, { now, limit: 6 })
        : `<div class="ast-empty">${I.esc(tr("ast.todos.empty", "今日暂无待办"))}</div>`;
      const ro = V
        ? V.readouts([
            { k: tr("ast.ro.todos", "待办"), v: Number(d.pending_count) || 0 },
            { k: tr("ast.ro.due", "今日到期"), v: dueToday, tone: overdue ? "bad" : dueToday ? "warn" : "" },
            { k: tr("ast.ro.mem", "记忆"), v: Number(d.memories_count) || 0 },
          ])
        : "";
      const pill = V ? V.statePill(mood) : "";

      return `<div class="ast-hero-bar">
          <button type="button" class="ast-hero-atoll" data-open-assistant title="${I.esc(heroTitle)}" aria-label="${I.esc(heroTitle)}">${heroAtoll}</button>
          <div class="ast-hero-meta">
            <b>${I.esc(tr("ast.title", "环礁助手"))}${pill}</b>
            <span>${I.esc(heroSummary(d))}</span>
          </div>
          <div class="ast-ro">${ro}</div>
        </div>
        <div class="sch-acts">
          <button class="chip on" data-open-assistant>${I.esc(tr("ast.open", "打开助手"))} ${hot ? `<b>${I.esc(hot)}</b>` : ""}</button>
          <button class="chip" data-assistant-clip>${I.esc(tr("ast.ask_clip", "问剪贴板"))}</button>
          <button class="chip" data-assistant-brief>${I.esc(tr("ast.voice_brief", "语音简报"))}</button>
        </div>
        <div class="ast-list">${rows}</div>`;
    },

    onMount: (root) => {
      startLifeLoop();
      root.querySelectorAll("[data-open-assistant]").forEach((btn) => {
        btn.addEventListener("click", () => {
          if (btn.classList.contains("ast-hero-atoll")) flashGesture("hop");
          if (I.invoke) I.invoke("assistant_open", { seed: "" }).catch(() => {});
        });
      });
      const clipBtn = root.querySelector("[data-assistant-clip]");
      if (clipBtn) {
        clipBtn.addEventListener("click", () => {
          if (I.invoke) I.invoke("assistant_open", { seed: "__CLIP__" }).catch(() => {});
        });
      }
      const briefBtn = root.querySelector("[data-assistant-brief]");
      if (briefBtn) {
        briefBtn.addEventListener("click", () => {
          const text = briefText(snapOf("assistant").data || {});
          flashMood("speak", speakHold(text));
          if (I.notifySound && I.notifySound.speakText) void I.notifySound.speakText(text);
          else if (I.notifySound && I.notifySound.play) void I.notifySound.play("done", "", text);
        });
      }
      root.querySelectorAll("[data-ast-toggle]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const id = Number(btn.dataset.astToggle);
          if (!id) return;
          flashMood("happy", 1800);
          if (I.invoke) I.invoke("assistant_toggle_todo", { id }).catch(() => {});
        });
      });
    },

    barItem: () => {
      startLifeLoop();
      return A && A.html ? A.html("mini", deriveMood(Date.now())) : "";
    },

    /** 持久节点：长条重排时只更新 mood / title / aria-label，不重建 SVG（保住动画相位） */
    syncBar: (bi) => {
      if (bi && A && A.setMood) A.setMood(bi, deriveMood(Date.now()));
    },
  });
})(window.Atoll);
