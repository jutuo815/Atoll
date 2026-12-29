/* 活的环礁 · 纯状态逻辑（无 DOM 依赖，模块与独立窗共用，可单测）
 *
 * 约定：常量集中在 K；所有函数只读入参、不改外部状态，返回新值。
 *   · deriveMood(st)        主窗 R1–R7 阶梯（第一个命中即返回）
 *   · deriveWindowMood(st)  独立窗 W1–W4 阶梯
 *   · stepErr(prev, bad, now)  err 的「慢起快落」滞回
 *   · cloudHold / speakHold  按码点数估算显示时长
 *   · pickAct               微动作加权选型（禁连续重复、scan 每 5 次 ≤ 1）
 *   · gazeAngle             指针视线跟随角度（夹 ±GAZE_CLAMP）
 *   · sortQueue / trimQueue 云朵队列按 prio 降序（同分保序）+ 上限
 */
(function (I) {
  const K = {
    ERR_CONFIRM_MS: 1200, // err 确认窗口
    THINK_HOLD_MS: 4000, // think 保持窗口
    SPEAK_BASE_MS: 800,
    SPEAK_PER_CHAR: 210,
    SPEAK_MIN_MS: 1800,
    SPEAK_MAX_MS: 12000,
    CHAT_TIMEOUT_MS: 60000, // 独立窗 think 兜底
    CLOUD_BASE_MS: 1600,
    CLOUD_PER_CHAR: 110,
    CLOUD_MIN_MS: 2600,
    CLOUD_MAX_MS: 9000,
    CLOUD_RESUME_MS: 800, // 暂停恢复后的最小剩余时长
    QUEUE_MAX: 3,
    GAP_MS: 380, // 条与条之间静默
    ACT_GAP_MS: 3000, // 微动作结束后静默
    ACT_JITTER_MS: 4000, // 随机抖动上限
    GAZE_CLAMP: 26, // 视线夹限（度）
    ERR_HOLD_MS: 2600, // 独立窗 err 瞬态
    HOP_MS: 620, // happy 手势
  };

  const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

  /** 按码点计数（emoji / 代理对不折半） */
  const cpLen = (s) => Array.from(String(s == null ? "" : s)).length;

  function cloudHold(text) {
    return clamp(K.CLOUD_BASE_MS + K.CLOUD_PER_CHAR * cpLen(text), K.CLOUD_MIN_MS, K.CLOUD_MAX_MS);
  }

  function speakHold(text) {
    return clamp(K.SPEAK_BASE_MS + K.SPEAK_PER_CHAR * cpLen(text), K.SPEAK_MIN_MS, K.SPEAK_MAX_MS);
  }

  /** 夜间：本地小时 >= 23 或 < 7 */
  function isNight(now) {
    const h = new Date(now == null ? Date.now() : now).getHours();
    return h >= 23 || h < 7;
  }

  /** 主窗 mood 阶梯（纯函数）：R1 paused → R2 speak → R3 alert → R4 night → R5 err → R6 think → R7 idle */
  function deriveMood(st) {
    const s = st || {};
    const now = Number(s.now) || 0;
    if (s.paused) return "sleep";
    if (Number(s.speakUntil) > now) return "speak";
    if (s.hasItem) return "alert";
    if (s.night) return "sleep";
    if (Number(s.errSince) > 0 && now - Number(s.errSince) >= K.ERR_CONFIRM_MS) return "err";
    if (Number(s.thinkUntil) > now || Number(s.running) >= 1) return "think";
    return "idle";
  }

  /** 独立窗 mood 阶梯（纯函数）：W1 speak → W2 think → W3 err → W4 idle（夜间不 sleep） */
  function deriveWindowMood(st) {
    const s = st || {};
    const now = Number(s.now) || 0;
    if (Number(s.speakUntil) > now) return "speak";
    if (s.busy && Number(s.thinkDeadline) > now) return "think";
    if (Number(s.errUntil) > now) return "err";
    return "idle";
  }

  /** err 滞回：坏信号持续才记录起点；信号一消失立即清零 */
  function stepErr(prev, bad, now) {
    if (!bad) return 0;
    return prev ? prev : Number(now) || 0;
  }

  const ACT_WEIGHTS = [
    ["blink", 0.4],
    ["gaze", 0.25],
    ["tide", 0.2],
    ["scan", 0.15],
  ];

  /** 微动作选型：禁连续重复；scan 过去 5 次内出现过就不再选；权重归一后按 rand 落点 */
  function pickAct(prev, seq, rand) {
    const hist = Array.isArray(seq) ? seq : [];
    const last5 = hist.slice(-5);
    const scanBlocked = last5.indexOf("scan") >= 0;
    const pool = ACT_WEIGHTS.filter(([name]) => name !== prev && !(name === "scan" && scanBlocked));
    const usable = pool.length ? pool : ACT_WEIGHTS.filter(([name]) => name !== prev);
    const source = usable.length ? usable : ACT_WEIGHTS;
    const total = source.reduce((a, [, w]) => a + w, 0);
    const r = typeof rand === "function" ? rand() : Math.random();
    let x = clamp(r, 0, 0.999999) * total;
    for (const [name, w] of source) {
      x -= w;
      if (x < 0) return name;
    }
    return source[source.length - 1][0];
  }

  /** 视线跟随：豆在 -45°，gaze 是相对旋转偏移；夹 ±GAZE_CLAMP */
  function gazeAngle(dx, dy) {
    const ang = (Math.atan2(dy, dx) * 180) / Math.PI;
    const d = (((ang + 45 + 540) % 360) + 360) % 360 - 180;
    return clamp(d, -K.GAZE_CLAMP, K.GAZE_CLAMP);
  }

  /** 2D 视线偏移（归一化到单位圆内，供光灵双眼跟随指针） */
  function gazeOffset(dx, dy, radius) {
    const x = Number(dx) || 0;
    const y = Number(dy) || 0;
    const dist = Math.hypot(x, y);
    if (!dist) return { x: 0, y: 0 };
    const r = Number(radius) > 0 ? Number(radius) : 140;
    const mag = Math.min(1, dist / r);
    return { x: (x / dist) * mag, y: (y / dist) * mag };
  }

  const PRIO = {
    due: 100,
    agWait: 90,
    wxWarn: 85,
    wxNowcast: 80,
    quotaLow: 70,
    soonTodo: 60,
  };

  /** 按 prio 降序稳定排序（同分保持原收集顺序） */
  function sortQueue(items) {
    return (items || [])
      .map((x, i) => ({ x, i }))
      .sort((a, b) => (Number(b.x && b.x.prio) || 0) - (Number(a.x && a.x.prio) || 0) || a.i - b.i)
      .map((o) => o.x);
  }

  /** 排序 + 截断到上限（丢弃低分条目不写冷却，之后可重新收集） */
  function trimQueue(items, max) {
    return sortQueue(items).slice(0, max == null ? K.QUEUE_MAX : max);
  }

  /** 下一次需要重新推导的时间戳（0 = 无需排期）：err 确认 / err 瞬态 / speak / think 保持到期 */
  function nextRecheck(st) {
    const s = st || {};
    const now = Number(s.now) || 0;
    let at = 0;
    const consider = (t) => {
      if (t > now && (!at || t < at)) at = t;
    };
    if (Number(s.errSince) > 0 && now - Number(s.errSince) < K.ERR_CONFIRM_MS) {
      consider(Number(s.errSince) + K.ERR_CONFIRM_MS);
    }
    if (Number(s.errFlashUntil) > now) consider(Number(s.errFlashUntil));
    if (Number(s.speakUntil) > now) consider(Number(s.speakUntil));
    if (Number(s.thinkUntil) > now && Number(s.running) < 1) consider(Number(s.thinkUntil));
    return at;
  }

  /** 收集候选提醒（纯函数，带 prio；去重 / 冷却由调用方按 seenUntil 过滤）
   *  ctx = { now, cfg, ast, agentsRows, weather, quotaRows } */
  function collectReminders(ctx) {
    const c = ctx || {};
    const now = Number(c.now) || 0;
    const cfg = c.cfg || {};
    const d = c.ast || {};
    const out = [];
    const add = (key, text, prio, cooldown, todoId) =>
      out.push({ key, text, tone: "warn", mood: "alert", prio, cooldown, todoId: todoId || 0 });

    // 1. 到期提醒（100）
    if (Array.isArray(d.due_reminders)) {
      for (const r of d.due_reminders) {
        if (r && r.title) add(`due:${r.id || r.title}`, `提醒：${r.title}`, PRIO.due, 15 * 60000, r.id || 0);
      }
    }

    // 2. Agent 等待用户处理（90）
    for (const r of c.agentsRows || []) {
      if (r && (r.needs_action || r.state === "wait")) {
        add(`ag-wait:${r.app}`, `${r.app} 正在等你处理`, PRIO.agWait, 15 * 60000, 0);
      }
    }

    // 3. 官方天气预警（85）& 30 分钟内短临雨雪（80）
    const wx = c.weather || null;
    if (wx && (!cfg.weather || cfg.weather.alert_notify !== false)) {
      for (const w of Array.isArray(wx.warn) ? wx.warn : []) {
        if (w && w.name) add(`wx-warn:${w.name}`, `天气预警：${w.name}`, PRIO.wxWarn, 2 * 3600000, 0);
      }
      const nc = wx.nowcast;
      if (nc && nc.text && Number(nc.start_min) >= 0 && Number(nc.start_min) <= 30) {
        add(`wx-nc:${nc.text}`, nc.text, PRIO.wxNowcast, 45 * 60000, 0);
      }
    }

    // 4. AI 额度偏低告警（70，仅当用户开启低额度预警）
    const qCfg = cfg.quota || {};
    if (qCfg.alert_enabled === true) {
      const lim = Number.isFinite(Number(qCfg.alert_percent)) ? Number(qCfg.alert_percent) : 20;
      for (const r of c.quotaRows || []) {
        if (!r) continue;
        const p = Number(r.pct);
        if (r.low === true || (Number.isFinite(p) && p <= lim)) {
          const name = r.name || r.label || r.app || r.id || "AI";
          const pct = Number.isFinite(p) ? `${Math.round(p)}%` : "偏低";
          add(`quota-low:${name}:${pct}`, `${name} 额度仅剩 ${pct}`, PRIO.quotaLow, 60 * 60000, 0);
        }
      }
    }

    // 5. 即将到期的待办（30 分钟内，60）
    for (const t of Array.isArray(d.todos) ? d.todos : []) {
      if (!t || t.done || !t.due_at) continue;
      const leftMin = Math.round((Number(t.due_at) - now) / 60000);
      if (leftMin > 0 && leftMin <= 30) {
        add(`soon-todo:${t.id}`, `${leftMin}分钟后：${t.title}`, PRIO.soonTodo, 35 * 60000, 0);
      }
    }

    // 默认克制原则：只留高价值提醒（到期 / Agent 待批 / 天气预警·短临 / 低额度 / 待办临期）
    return out;
  }

  I.atollState = {
    K,
    PRIO,
    ACT_WEIGHTS,
    clamp,
    cpLen,
    cloudHold,
    speakHold,
    isNight,
    deriveMood,
    deriveWindowMood,
    stepErr,
    pickAct,
    gazeAngle,
    gazeOffset,
    sortQueue,
    trimQueue,
    nextRecheck,
    collectReminders,
  };
})(window.Atoll);
