/* 环礁助手（模块 id: assistant · 3D 自主微动作活环礁 + 岛下顺序提醒云朵队列 + 待办/记忆/对话） */
(function (I) {
  const spokenIds = new Set();
  const seenUntil = new Map();
  const queue = [];
  const IDLE_ACTS = ["act-peek-l", "act-peek-r", "act-tilt", "act-scan"];
  const SHOW_MS = 7500;
  const GAP_MS = 380;

  let moodOverride = "";
  let moodTimer = null;
  let lifeTimer = null;
  let showTimer = null;
  let gapTimer = null;
  let idleTick = 0;
  let currentItem = null;
  let cloudBound = false;
  let storeSubscribed = false;

  const ATOLL_IMG = {
    idle: "assets/atoll/idle.png",
    think: "assets/atoll/think.png",
    speak: "assets/atoll/think.png",
    alert: "assets/atoll/think.png",
    happy: "assets/atoll/happy.png",
    sleep: "assets/atoll/sleep.png",
  };

  function isNightOrPaused() {
    const ui = (I.cfg && I.cfg.get && I.cfg.get().ui) || {};
    if (ui.paused) return true;
    const h = new Date().getHours();
    return h >= 23 || h < 7;
  }

  function canEnqueue(key, now) {
    if (!key) return false;
    if ((seenUntil.get(key) || 0) > now) return false;
    if (currentItem && currentItem.key === key) return false;
    return !queue.some((x) => x.key === key);
  }

  /** 收集当前所有真实待提醒事项，按优先级依次入队（播完一条自动下一条，全播完即静默） */
  function collectReminders(astData) {
    const now = Date.now();
    const ui = (I.cfg && I.cfg.get && I.cfg.get().ui) || {};
    if (ui.paused) return [];
    const d = astData || (I.store && I.store.get && I.store.get("assistant").data) || {};
    const cfg = (I.cfg && I.cfg.get && I.cfg.get()) || {};
    const out = [];

    // 1. 到期提醒
    if (Array.isArray(d.due_reminders)) {
      for (const r of d.due_reminders) {
        if (!r || !r.title) continue;
        out.push({
          key: `due:${r.id || r.title}`,
          todoId: r.id || 0,
          text: `提醒：${r.title}`,
          tone: "warn",
          mood: "alert",
          cooldown: 15 * 60000,
        });
      }
    }

    // 2. Agent 等待用户处理
    const agRows = (I.store && I.store.get && I.store.get("agents").data && I.store.get("agents").data.rows) || [];
    for (const r of agRows) {
      if (r && (r.needs_action || r.state === "wait")) {
        out.push({
          key: `ag-wait:${r.app}`,
          text: `${r.app} 正在等你处理`,
          tone: "warn",
          mood: "alert",
          cooldown: 15 * 60000,
        });
      }
    }

    // 3. 官方天气预警 & 30 分钟内短临雨雪
    const wx = (I.store && I.store.get && I.store.get("weather").data) || null;
    if (wx && (!cfg.weather || cfg.weather.alert_notify !== false)) {
      const warns = Array.isArray(wx.warn) ? wx.warn : [];
      for (const w of warns) {
        if (w && w.name) {
          out.push({
            key: `wx-warn:${w.name}`,
            text: `天气预警：${w.name}`,
            tone: "warn",
            mood: "alert",
            cooldown: 2 * 3600000,
          });
        }
      }
      const nc = wx.nowcast;
      if (nc && nc.text && Number(nc.start_min) >= 0 && Number(nc.start_min) <= 30) {
        out.push({
          key: `wx-nc:${nc.text}`,
          text: nc.text,
          tone: "warn",
          mood: "alert",
          cooldown: 45 * 60000,
        });
      }
    }

    // 4. AI 额度偏低告警（仅在用户开启低额度预警时触发，对齐后端默认 false）
    const qCfg = cfg.quota || {};
    if (qCfg.alert_enabled === true) {
      const lim = Number.isFinite(Number(qCfg.alert_percent)) ? Number(qCfg.alert_percent) : 20;
      const qRows = (I.store && I.store.get && I.store.get("quota").data && I.store.get("quota").data.rows) || [];
      for (const r of qRows) {
        if (!r) continue;
        const p = Number(r.pct);
        if (r.low === true || (Number.isFinite(p) && p <= lim)) {
          const name = r.name || r.label || r.app || r.id || "AI";
          const pct = Number.isFinite(p) ? `${Math.round(p)}%` : "偏低";
          out.push({
            key: `quota-low:${name}:${pct}`,
            text: `${name} 额度仅剩 ${pct}`,
            tone: "warn",
            mood: "alert",
            cooldown: 60 * 60000,
          });
        }
      }
    }

    // 5. 即将到期的待办（30 分钟内）
    const todos = Array.isArray(d.todos) ? d.todos : [];
    for (const t of todos) {
      if (!t || t.done || !t.due_at) continue;
      const leftMin = Math.round((Number(t.due_at) - now) / 60000);
      if (leftMin > 0 && leftMin <= 30) {
        out.push({
          key: `soon-todo:${t.id}`,
          text: `${leftMin}分钟后：${t.title}`,
          tone: "warn",
          mood: "alert",
          cooldown: 35 * 60000,
        });
      }
    }

    // 默认克制原则：仅保留高价值提醒（到期提醒、Agent 待审批、天气预警/30分钟短临、低额度告警、即将到期待办）；
    // 不默认主动弹出常规忙碌播报、久坐或深夜关怀，避免打扰。
    return out.filter((item) => canEnqueue(item.key, now));
  }

  function finishCurrent() {
    if (showTimer) {
      clearTimeout(showTimer);
      showTimer = null;
    }
    currentItem = null;
    syncCloudDom(null);
    if (!moodOverride) syncDomMood(currentMood());
    if (queue.length > 0 && !gapTimer) {
      gapTimer = setTimeout(() => {
        gapTimer = null;
        pumpQueue();
      }, GAP_MS);
    }
  }

  function pumpQueue() {
    if (currentItem || gapTimer) return;
    const enabled = !I.store || !I.store.isEnabled || I.store.isEnabled("assistant");
    const ui = (I.cfg && I.cfg.get && I.cfg.get().ui) || {};
    if (!enabled || ui.paused || queue.length === 0) {
      syncCloudDom(null);
      return;
    }
    const next = queue.shift();
    currentItem = next;
    seenUntil.set(next.key, Date.now() + (next.cooldown || 15 * 60000));
    if (next.todoId && I.invoke) {
      I.invoke("assistant_ack_reminder", { id: next.todoId }).catch(() => {});
    }
    syncCloudDom(next);
    if (!moodOverride && next.mood) syncDomMood(next.mood);
    showTimer = setTimeout(finishCurrent, SHOW_MS);
  }

  function refreshLiveState(astData) {
    const items = collectReminders(astData);
    for (const item of items) queue.push(item);
    pumpQueue();
  }

  function heroSummary(astData) {
    if (currentItem) return currentItem.text;
    const d = astData || (I.store && I.store.get && I.store.get("assistant").data) || {};
    const pending = Number(d.pending_count) || 0;
    if (pending > 0) return `今日还有 ${pending} 项待办`;
    return isNightOrPaused() ? "小憩中" : "全岛状态正常";
  }

  function currentMood() {
    if (moodOverride) return moodOverride;
    if (currentItem && currentItem.mood) return currentItem.mood;
    return isNightOrPaused() ? "sleep" : "idle";
  }

  function syncDomMood(mood) {
    const src = ATOLL_IMG[mood] || ATOLL_IMG.idle;
    document.querySelectorAll(".live-atoll").forEach((el) => {
      el.classList.remove("idle", "happy", "speak", "think", "alert", "sleep");
      el.classList.add(mood || "idle");
      const img = el.querySelector("img");
      if (img && img.getAttribute("src") !== src) img.setAttribute("src", src);
    });
  }

  function syncCloudDom(rem) {
    if (typeof document === "undefined") return;
    const wrap = document.getElementById("atollCloudWrap");
    const box = document.getElementById("atollCloud");
    const txt = document.getElementById("atollCloudTxt");
    const closeBtn = document.getElementById("atollCloudClose");
    if (!wrap || !box || !txt) return;
    if (!cloudBound) {
      cloudBound = true;
      box.addEventListener("click", (e) => {
        if (e.target && e.target.closest && e.target.closest("#atollCloudClose")) return;
        e.stopPropagation();
        flashMood("happy", 1200);
        finishCurrent();
        I.invoke("assistant_open", { seed: "" }).catch(() => {});
      });
      if (closeBtn) {
        closeBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          finishCurrent();
        });
      }
    }
    const enabled = !I.store || !I.store.isEnabled || I.store.isEnabled("assistant");
    const ui = (I.cfg && I.cfg.get && I.cfg.get().ui) || {};
    const show = Boolean(enabled && !ui.paused && rem && rem.text);
    wrap.hidden = !show;
    box.classList.remove("busy", "warn", "idle");
    box.classList.add((rem && rem.tone) || "idle");
    if (show && txt.textContent !== rem.text) txt.textContent = rem.text;
    const sh = I.__shell;
    if (sh && sh.S && sh.S.cloudVisible !== show) {
      sh.S.cloudVisible = show;
      if (sh.f && sh.f.syncSize) sh.f.syncSize();
    }
  }

  function flashMood(mood, ms) {
    moodOverride = mood;
    syncDomMood(mood);
    if (moodTimer) clearTimeout(moodTimer);
    moodTimer = setTimeout(() => {
      moodOverride = "";
      syncDomMood(currentMood());
    }, ms || 1800);
  }

  /** 自主生命节律：精灵微动作 + 检查新提醒入队（模块禁用时立刻停表归零开销） */
  function stopLifeLoop() {
    if (lifeTimer) {
      clearInterval(lifeTimer);
      lifeTimer = null;
    }
    if (showTimer) {
      clearTimeout(showTimer);
      showTimer = null;
    }
    if (gapTimer) {
      clearTimeout(gapTimer);
      gapTimer = null;
    }
    currentItem = null;
    syncCloudDom(null);
  }

  function startLifeLoop() {
    if (!storeSubscribed && I.store && I.store.subscribe) {
      storeSubscribed = true;
      I.store.subscribe((id) => {
        const enabled = !I.store || !I.store.isEnabled || I.store.isEnabled("assistant");
        if (!enabled) {
          stopLifeLoop();
          return;
        }
        if (id === "agents" || id === "weather" || id === "quota" || id === "assistant") {
          const astSnap = I.store.get ? I.store.get("assistant") : null;
          if (id === "assistant" && astSnap && astSnap.data) speakReminders(astSnap.data);
          refreshLiveState();
        }
      });
    }
    const enabled = !I.store || !I.store.isEnabled || I.store.isEnabled("assistant");
    if (!enabled) {
      stopLifeLoop();
      return;
    }
    if (lifeTimer || typeof document === "undefined") return;
    lifeTimer = setInterval(() => {
      if (document.hidden) return;
      const stillOn = !I.store || !I.store.isEnabled || I.store.isEnabled("assistant");
      if (!stillOn) {
        stopLifeLoop();
        return;
      }
      idleTick++;
      refreshLiveState();
      if (moodOverride) return;
      const mood = currentMood();
      if (mood === "idle") {
        if (idleTick % 6 === 0) {
          flashMood("happy", 1300);
          return;
        }
        const act = IDLE_ACTS[idleTick % IDLE_ACTS.length];
        document.querySelectorAll(".live-atoll").forEach((el) => {
          el.classList.remove(...IDLE_ACTS);
          void el.offsetWidth;
          el.classList.add(act);
        });
      }
    }, 5000);
  }

  function liveAtollHtml(variant, mood) {
    const m = mood || "idle";
    const src = ATOLL_IMG[m] || ATOLL_IMG.idle;
    return `<span class="live-atoll ${variant} ${m}">
      <span class="la-aura" aria-hidden="true"></span>
      <span class="la-orbit" aria-hidden="true"></span>
      <img class="la-img" src="${src}" alt="环礁" draggable="false" />
    </span>`;
  }

  function speakReminders(data) {
    if (!data || !data.voice_remind || !Array.isArray(data.due_reminders)) return;
    const ui = (I.cfg && I.cfg.get && I.cfg.get().ui) || {};
    if (ui.paused) return;
    for (const r of data.due_reminders) {
      if (!r || !r.id || spokenIds.has(r.id)) continue;
      spokenIds.add(r.id);
      if (I.invoke) I.invoke("assistant_ack_reminder", { id: r.id }).catch(() => {});
      flashMood("speak", 3800);
      if (I.notifySound && I.notifySound.play) {
        void I.notifySound.play("done", "", `提醒：${r.title || ""}`);
      }
    }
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

  I.liveAtollHtml = liveAtollHtml;

  I.registry.defineModule({
    id: "assistant",
    title: "环礁助手",
    icon: I.icons.sparkle,
    tint: "assistant",
    order: 15,

    render: ({ data }) => {
      const d = data || {};
      const todos = d.todos || [];
      const mood = currentMood();
      const cfg = (I.cfg && I.cfg.get && I.cfg.get()) || {};
      const hot = (cfg.hotkeys && cfg.hotkeys.assistant) || "Ctrl+Alt+A";
      const tr = (k, fb) => (I.t && I.t(k) !== k ? I.t(k) : fb);

      const rows = todos.length
        ? todos
            .map(
              (t) => `<div class="ast-row">
                <button class="ast-chk" data-ast-toggle="${I.esc(String(t.id))}" title="${I.esc(tr("ast.done", "完成"))}">○</button>
                <span class="ast-ttl">${I.esc(t.title || "")}</span>
                ${t.due_label ? `<span class="ast-due">${I.esc(t.due_label)}</span>` : ""}
              </div>`
            )
            .join("")
        : `<div class="ast-empty">${I.esc(tr("ast.todos.empty", "今日暂无待办"))}</div>`;

      return `<div class="ast-hero-bar">
          ${liveAtollHtml("hero", mood)}
          <div class="ast-hero-meta">
            <b>${I.esc(tr("ast.title", "环礁助手"))}</b>
            <span>${I.esc(heroSummary(d))}</span>
          </div>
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
      const openBtn = root.querySelector("[data-open-assistant]");
      if (openBtn) {
        openBtn.addEventListener("click", () => {
          I.invoke("assistant_open", { seed: "" }).catch(() => {});
        });
      }
      const clipBtn = root.querySelector("[data-assistant-clip]");
      if (clipBtn) {
        clipBtn.addEventListener("click", () => {
          I.invoke("assistant_open", { seed: "__CLIP__" }).catch(() => {});
        });
      }
      const briefBtn = root.querySelector("[data-assistant-brief]");
      if (briefBtn) {
        briefBtn.addEventListener("click", () => {
          const latest = (I.store && I.store.get && I.store.get("assistant").data) || {};
          flashMood("speak", 4000);
          if (I.notifySound && I.notifySound.speakText) {
            void I.notifySound.speakText(briefText(latest));
          } else if (I.notifySound && I.notifySound.play) {
            void I.notifySound.play("done", "", briefText(latest));
          }
        });
      }
      root.querySelectorAll("[data-ast-toggle]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const id = Number(btn.dataset.astToggle);
          if (!id) return;
          flashMood("happy", 1800);
          I.invoke("assistant_toggle_todo", { id }).catch(() => {});
        });
      });
    },

    barItem: () => {
      startLifeLoop();
      return liveAtollHtml("mini", currentMood());
    },
  });
})(window.Atoll);
