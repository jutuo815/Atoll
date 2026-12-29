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
  /* 内联 SVG（viewBox="0 0 100 100"）：纤细光学礁环 + 潮汐扫掠弧 + 陶瓷机身/曜石面罩「环礁小灵 V6」
     （珊瑚芽天线 + 双侧耳罩 + 四态发光眉眼 + 腮红/微笑 + 三拍声波）+ 梦泡 / 四角星芒 + 环轨灯珠；
     零 id / 零 defs / 零渐变 / 零滤镜 ⇒ 同页多实例不会撞 id */
  const LA_SVG =
    '<svg class="la-svg" viewBox="0 0 100 100" aria-hidden="true" focusable="false">' +
    '<g class="la-reef-grp" transform="rotate(-18 50 50)">' +
    '<path class="la-reef-glow" d="M93.5 50A43.5 43.5 0 1 1 6.5 50A43.5 43.5 0 1 1 93.5 50" pathLength="360"/>' +
    '<path class="la-reef" d="M93.5 50A43.5 43.5 0 1 1 6.5 50A43.5 43.5 0 1 1 93.5 50" pathLength="360"/>' +
    '<path class="la-reef-rim" d="M91.9 50A41.9 41.9 0 1 1 8.1 50A41.9 41.9 0 1 1 91.9 50" pathLength="360"/>' +
    '<path class="la-reef-spec" d="M94.8 50A44.8 44.8 0 1 1 5.2 50A44.8 44.8 0 1 1 94.8 50" pathLength="360"/>' +
    "</g>" +
    '<path class="la-sweep" d="M87.5 50A37.5 37.5 0 1 1 12.5 50A37.5 37.5 0 1 1 87.5 50" pathLength="360"/>' +
    '<g class="la-core">' +
    '<circle class="la-lagoon-ring" cx="50" cy="54" r="35"/>' +
    '<circle class="la-body-aura" cx="50" cy="54" r="31"/>' +
    '<g class="la-crest">' +
    '<path class="la-crest-stem" d="M50 30.5V24.5"/>' +
    '<circle class="la-crest-glow" cx="50" cy="21.5" r="5.6"/>' +
    '<circle class="la-crest-dot" cx="50" cy="21.5" r="3.4"/>' +
    '<circle class="la-crest-spec" cx="48.9" cy="20.4" r="1.1"/>' +
    "</g>" +
    '<rect class="la-ear la-ear-l" x="18.5" y="46" width="5.5" height="15" rx="2.75"/>' +
    '<rect class="la-ear la-ear-r" x="76" y="46" width="5.5" height="15" rx="2.75"/>' +
    '<path class="la-body" d="M50 29C67.5 29 77.5 39 77.5 53.5C77.5 67 66.5 76.5 50 76.5C33.5 76.5 22.5 67 22.5 53.5C22.5 39 32.5 29 50 29Z"/>' +
    '<ellipse class="la-body-inner" cx="50" cy="69" rx="14" ry="4.5"/>' +
    '<path class="la-body-spec" d="M33 36.5C38 32 45 30.5 53 31.2"/>' +
    '<rect class="la-visor" x="28.5" y="39.5" width="43" height="27.5" rx="13.75"/>' +
    '<path class="la-visor-glint" d="M34 44.2C37.5 42 42 41.4 46.5 41.6"/>' +
    '<g class="la-face">' +
    '<g class="la-eyes-open">' +
    '<ellipse class="la-eye-glow" cx="41.5" cy="52" rx="5.2" ry="6.8"/>' +
    '<ellipse class="la-eye-glow" cx="58.5" cy="52" rx="5.2" ry="6.8"/>' +
    '<rect class="la-eye la-eye-l" x="38.1" y="46.8" width="6.8" height="10.4" rx="3.4"/>' +
    '<rect class="la-eye la-eye-r" x="55.1" y="46.8" width="6.8" height="10.4" rx="3.4"/>' +
    '<circle class="la-catch" cx="39.9" cy="49.4" r="1.35"/>' +
    '<circle class="la-catch" cx="56.9" cy="49.4" r="1.35"/>' +
    "</g>" +
    '<ellipse class="la-cheek" cx="34.2" cy="57" rx="2.9" ry="1.6"/>' +
    '<ellipse class="la-cheek" cx="65.8" cy="57" rx="2.9" ry="1.6"/>' +
    '<path class="la-smile" d="M46.6 60.4Q50 62.6 53.4 60.4"/>' +
    '<g class="la-eyes-happy">' +
    '<path d="M37 53.5Q41.5 47 46 53.5"/>' +
    '<path d="M54 53.5Q58.5 47 63 53.5"/>' +
    "</g>" +
    '<g class="la-eyes-sleep">' +
    '<path d="M37 52Q41.5 56.2 46 52"/>' +
    '<path d="M54 52Q58.5 56.2 63 52"/>' +
    "</g>" +
    '<g class="la-eyes-err">' +
    '<path d="M37.8 49L44 52.2L37.8 55.4"/>' +
    '<path d="M62.2 49L56 52.2L62.2 55.4"/>' +
    "</g>" +
    '<g class="la-voice-bars">' +
    '<rect class="la-vb la-vb-1" x="43.8" y="59.8" width="2.5" height="3.8" rx="1.25"/>' +
    '<rect class="la-vb la-vb-2" x="48.75" y="58.4" width="2.5" height="6.6" rx="1.25"/>' +
    '<rect class="la-vb la-vb-3" x="53.7" y="59.8" width="2.5" height="3.8" rx="1.25"/>' +
    "</g>" +
    "</g></g>" +
    '<g class="la-zzz">' +
    '<circle class="la-z la-z1" cx="67" cy="33" r="1.8"/>' +
    '<circle class="la-z la-z2" cx="73" cy="26.5" r="2.6"/>' +
    "</g>" +
    '<g class="la-sparks">' +
    '<path class="la-spark la-spark-1" d="M21 16L22.2 19.8L26 21L22.2 22.2L21 26L19.8 22.2L16 21L19.8 19.8Z"/>' +
    '<path class="la-spark la-spark-2" d="M84 68L85 71L88 72L85 73L84 76L83 73L80 72L83 71Z"/>' +
    "</g>" +
    '<g class="la-orbit"><g class="la-bead"><g class="la-pearl-grp">' +
    '<circle class="la-glow la-glow-b" cx="80.76" cy="19.24" r="10.2"/>' +
    '<circle class="la-glow la-glow-a" cx="80.76" cy="19.24" r="7.4"/>' +
    '<circle class="la-bean" cx="80.76" cy="19.24" r="5.2"/>' +
    '<circle class="la-pearl-spec" cx="79.1" cy="17.6" r="1.7"/>' +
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
    return tr("ast.tip.bar", { s: stateWord(m) }, "环礁助手 · " + FB_STATE[m] + " · 点击打开对话框");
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
