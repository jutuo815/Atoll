/* 活的环礁「环礁光灵」· 唯一 DOM 写入器（主窗 / 独立窗共用）
 *
 * I.atoll = {
 *   html(variant, mood, opt),   // 字符串模板：零 id / 零 defs / 零滤镜 / 无 src·href 插值
 *   setMood(root, mood),        // 写 data-mood + aria-label +（mini 时）title；值没变不写
 *   act(root, name),            // 写 data-act，返回 ms；定时器清理（不依赖 animationend）
 *   clearActs(root),            // 清 data-act 与其定时器
 *   label(mood) / tip(mood) / stateWord(mood),
 *   reduced(),                  // prefers-reduced-motion 单例（无 matchMedia 时安全返回 false）
 *   onMotionChange(fn),         // 系统切换降级设置时的回调（模块用来清 act / 重排）
 *   ACT_MS, LA_SVG,
 * }
 *
 * 约定：
 *   · 状态只写 data-mood，不再双写 .idle/.think/… 类名（happy 是手势 data-act="hop"，不是状态）；
 *   · --la-st 只在组件根（.live-atoll / .atoll-cloud）按 tone 定义，不提升到 .atoll 根。
 */
(function (I) {
  /* 内联 SVG（viewBox="0 0 100 100"）：雕塑光学礁环 + 潮汐扫掠弧 + 浮游潟湖光灵（四态眉眼 + 三拍声波）
     + 梦泡 / 星芒 + 环轨灯珠；零 id / 零 defs / 零渐变 / 零滤镜 ⇒ 同页多实例不会撞 id */
  const LA_SVG =
    '<svg class="la-svg" viewBox="0 0 100 100" aria-hidden="true" focusable="false">' +
    '<g class="la-reef-grp" transform="rotate(-18 50 50)">' +
    '<path class="la-reef-glow" d="M90 50A40 40 0 1 1 10 50A40 40 0 1 1 90 50" pathLength="360"/>' +
    '<path class="la-reef" d="M90 50A40 40 0 1 1 10 50A40 40 0 1 1 90 50" pathLength="360"/>' +
    '<path class="la-reef-rim" d="M88.4 50A38.4 38.4 0 1 1 11.6 50A38.4 38.4 0 1 1 88.4 50" pathLength="360"/>' +
    '<path class="la-reef-spec" d="M91.6 50A41.6 41.6 0 1 1 8.4 50A41.6 41.6 0 1 1 91.6 50" pathLength="360"/>' +
    "</g>" +
    '<path class="la-sweep" d="M82 50A32 32 0 1 1 18 50A32 32 0 1 1 82 50" pathLength="360"/>' +
    '<g class="la-core">' +
    '<circle class="la-lagoon-ring" cx="50" cy="50" r="30.5"/>' +
    '<circle class="la-body-aura" cx="50" cy="51" r="27.5"/>' +
    '<path class="la-body" d="M50 27.5C65.5 27.5 75.5 37.5 75.5 51.5C75.5 65.5 64.5 74.5 50 74.5C35.5 74.5 24.5 65.5 24.5 51.5C24.5 37.5 34.5 27.5 50 27.5Z"/>' +
    '<ellipse class="la-body-inner" cx="50" cy="61.5" rx="16.5" ry="8.2"/>' +
    '<path class="la-body-spec" d="M34.5 39.5C38 33.5 44.5 31 51.5 31.6"/>' +
    '<g class="la-face">' +
    '<g class="la-eyes-open">' +
    '<ellipse class="la-eye-glow" cx="41.25" cy="50.75" rx="5.8" ry="7.8"/>' +
    '<ellipse class="la-eye-glow" cx="58.75" cy="50.75" rx="5.8" ry="7.8"/>' +
    '<rect class="la-eye la-eye-l" x="37.5" y="44.5" width="7.5" height="12.5" rx="3.75"/>' +
    '<rect class="la-eye la-eye-r" x="55" y="44.5" width="7.5" height="12.5" rx="3.75"/>' +
    '<circle class="la-catch" cx="39.8" cy="48" r="1.45"/>' +
    '<circle class="la-catch" cx="57.3" cy="48" r="1.45"/>' +
    "</g>" +
    '<g class="la-eyes-happy">' +
    '<path d="M36.5 52.5Q41.25 45.5 46 52.5"/>' +
    '<path d="M54 52.5Q58.75 45.5 63.5 52.5"/>' +
    "</g>" +
    '<g class="la-eyes-sleep">' +
    '<path d="M36.5 50.5Q41.25 55.5 46 50.5"/>' +
    '<path d="M54 50.5Q58.75 55.5 63.5 50.5"/>' +
    "</g>" +
    '<g class="la-eyes-err">' +
    '<path d="M37.5 47.5L44.2 51L37.5 54.5"/>' +
    '<path d="M62.5 47.5L55.8 51L62.5 54.5"/>' +
    "</g>" +
    '<g class="la-voice-bars">' +
    '<rect class="la-vb la-vb-1" x="43" y="61" width="2.8" height="4.4" rx="1.4"/>' +
    '<rect class="la-vb la-vb-2" x="48.6" y="59.4" width="2.8" height="7.6" rx="1.4"/>' +
    '<rect class="la-vb la-vb-3" x="54.2" y="61" width="2.8" height="4.4" rx="1.4"/>' +
    "</g>" +
    "</g></g>" +
    '<g class="la-zzz">' +
    '<circle class="la-z la-z1" cx="62" cy="36" r="1.8"/>' +
    '<circle class="la-z la-z2" cx="67.5" cy="30" r="2.6"/>' +
    "</g>" +
    '<g class="la-sparks">' +
    '<circle class="la-spark la-spark-1" cx="24" cy="24" r="2.2"/>' +
    '<circle class="la-spark la-spark-2" cx="84" cy="70" r="1.9"/>' +
    "</g>" +
    '<g class="la-orbit"><g class="la-bead"><g class="la-pearl-grp">' +
    '<circle class="la-glow la-glow-b" cx="78.28" cy="21.72" r="10.8"/>' +
    '<circle class="la-glow la-glow-a" cx="78.28" cy="21.72" r="8.2"/>' +
    '<circle class="la-bean" cx="78.28" cy="21.72" r="6.2"/>' +
    '<circle class="la-pearl-spec" cx="76.3" cy="19.8" r="2"/>' +
    "</g></g></g></svg>";

  const ACT_MS = { blink: 420, gaze: 1600, tide: 3200, scan: 1600, hop: 620 };
  const MOODS = ["idle", "think", "speak", "alert", "err", "sleep"];

  /* i18n 未加载 / 缺键时的中文兜底（独立窗与设置页可能只加载不调用） */
  const FB_LABEL = {
    idle: "环礁：待命",
    think: "环礁：思考中",
    speak: "环礁：播报中",
    alert: "环礁：有待处理提醒",
    err: "环礁：异常",
    sleep: "环礁：小憩中",
  };
  const FB_STATE = {
    idle: "待命",
    think: "思考中",
    speak: "播报中",
    alert: "有待处理",
    err: "异常",
    sleep: "小憩中",
  };

  const ESC_MAP = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
  function esc(s) {
    if (I.esc) return I.esc(s);
    return String(s == null ? "" : s).replace(/[&<>"']/g, (c) => ESC_MAP[c]);
  }

  function norm(mood) {
    return MOODS.indexOf(mood) >= 0 ? mood : "idle";
  }

  function tr(key, vars, fb) {
    let s = I.t && typeof I.t === "function" ? I.t(key, vars) : key;
    if (s == null || s === key) s = "";
    if (!s) {
      s = fb || key;
      if (vars) {
        for (const k of Object.keys(vars)) s = s.split("{" + k + "}").join(String(vars[k]));
      }
    }
    return s;
  }

  function label(mood) {
    const m = norm(mood);
    return tr("ast.label." + m, null, FB_LABEL[m]);
  }

  function stateWord(mood) {
    const m = norm(mood);
    return tr("ast.state." + m, null, FB_STATE[m]);
  }

  function tip(mood) {
    const m = norm(mood);
    return tr("ast.tip.bar", { s: stateWord(m) }, "环礁助手 · " + FB_STATE[m] + " · 点击展开面板");
  }

  function html(variant, mood, opt) {
    const o = opt || {};
    const v = variant === "hero" || variant === "ast" || variant === "stage" ? variant : "mini";
    const m = norm(mood);
    const cls = "live-atoll " + v + (o.gaze ? " gaze" : "");
    let attrs = ' class="' + cls + '" data-mood="' + m + '"';
    if (o.decorative) {
      attrs += ' aria-hidden="true"';
    } else {
      attrs += ' role="img" aria-label="' + esc(label(m)) + '"';
      if (v === "mini") attrs += ' title="' + esc(tip(m)) + '"';
    }
    return (
      "<span" +
      attrs +
      '><span class="la-pool" aria-hidden="true"></span>' +
      '<span class="la-ripple" aria-hidden="true"></span>' +
      LA_SVG +
      "</span>"
    );
  }

  /** root 可以是 document / 任意容器 / 单个元素 / 元素数组（测试友好） */
  function targets(root) {
    if (!root) {
      root = typeof document !== "undefined" ? document : null;
    }
    if (!root) return [];
    if (Array.isArray(root)) return root;
    if (root.classList && typeof root.classList.contains === "function" && root.classList.contains("live-atoll")) {
      return [root];
    }
    if (typeof root.querySelectorAll === "function") {
      return Array.prototype.slice.call(root.querySelectorAll(".live-atoll"));
    }
    return [];
  }

  function setMood(root, mood) {
    const m = norm(mood);
    const els = targets(root);
    if (!els.length) return;
    const lb = label(m);
    const tp = tip(m);
    els.forEach((el) => {
      if (!el || !el.dataset) return;
      if (el.dataset.mood !== m) el.dataset.mood = m;
      const decorative = el.getAttribute && el.getAttribute("aria-hidden") === "true";
      if (decorative) {
        if (el.hasAttribute && el.hasAttribute("aria-label")) el.removeAttribute("aria-label");
        if (el.hasAttribute && el.hasAttribute("title")) el.removeAttribute("title");
        return;
      }
      if (el.setAttribute && el.getAttribute("aria-label") !== lb) el.setAttribute("aria-label", lb);
      if (el.classList && el.classList.contains("mini")) {
        if (el.getAttribute("title") !== tp) el.setAttribute("title", tp);
      }
    });
  }

  function clearActs(root) {
    targets(root).forEach((el) => {
      if (!el) return;
      if (el._laT) {
        clearTimeout(el._laT);
        el._laT = 0;
      }
      if (el.dataset && el.dataset.act) delete el.dataset.act;
    });
  }

  function act(root, name) {
    if (!name || reduced()) return 0;
    const ms = ACT_MS[name] || 600;
    targets(root).forEach((el) => {
      if (!el || !el.dataset) return;
      if (el._laT) {
        clearTimeout(el._laT);
        el._laT = 0;
      }
      if (el.dataset.act === name) {
        // 相同手势重触发：先移除再写，并强制一次布局刷新，让 CSS 动画从头播
        delete el.dataset.act;
        void el.offsetWidth;
      }
      el.dataset.act = name;
      el._laT = setTimeout(() => {
        el._laT = 0;
        if (el.dataset && el.dataset.act === name) delete el.dataset.act;
      }, ms);
    });
    return ms;
  }

  /* ── prefers-reduced-motion：单例 + change 监听 ─────────── */
  let mq = null;
  let mqInit = false;
  let reducedNow = false;
  const motionSubs = [];

  function fireMotion() {
    for (const fn of motionSubs) {
      try {
        fn(reducedNow);
      } catch (e) {
        if (I.log) I.log(`onMotionChange 异常 ${e && e.message}`);
      }
    }
  }

  function initMq() {
    if (mqInit) return;
    mqInit = true;
    try {
      if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
        mq = window.matchMedia("(prefers-reduced-motion: reduce)");
        reducedNow = !!(mq && mq.matches);
        const onChange = (e) => {
          const next = !!(e && typeof e.matches === "boolean" ? e.matches : mq && mq.matches);
          if (next === reducedNow) return;
          reducedNow = next;
          if (reducedNow) clearActs(typeof document !== "undefined" ? document : null);
          fireMotion();
        };
        if (mq && typeof mq.addEventListener === "function") mq.addEventListener("change", onChange);
        else if (mq && typeof mq.addListener === "function") mq.addListener(onChange);
      }
    } catch (_) {
      mq = null;
      reducedNow = false;
    }
  }

  function reduced() {
    initMq();
    if (mq && typeof mq.matches === "boolean") reducedNow = !!mq.matches;
    return reducedNow;
  }

  function onMotionChange(fn) {
    initMq();
    if (typeof fn === "function") motionSubs.push(fn);
  }

  I.atoll = {
    html,
    setMood,
    act,
    clearActs,
    label,
    tip,
    stateWord,
    reduced,
    onMotionChange,
    ACT_MS,
    LA_SVG,
  };

  /* 兼容别名（旧 modules/assistant.js 里的同名函数） */
  I.liveAtollHtml = function (variant, mood, opt) {
    return html(variant, mood, opt);
  };
})(window.Atoll);
