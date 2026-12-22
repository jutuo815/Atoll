/* 配置（前后端唯一一份「这台机器的习惯」）
 *
 * 存在 %APPDATA%\atoll\config.json，由 Rust 读写；前端只持有一份副本，
 * 改完整性回传（save_config），避免两边各改一半互相覆盖。
 * 后端 save_config 会向所有窗口广播 atoll://cfg-changed，各窗自行重拉。
 *
 * 谁在用它：
 *   · app.js   长条左右显示哪些条目、位置锚点
 *   · theme.js 耀黑/瓷白/跟随系统
 *   · 设置窗   改的就是这份东西
 */
(function (I) {
  const DEFAULTS = {
    theme: null,
    bar: { left: [], right: ["calendar", "weather", "quota", "tray"] },
    window: { edge: "top", anchor: 0.5, monitor: null, cx: null, cy: null },
    weather: {
      lat: 46.75,
      lon: 82.98,
      place: "塔城",
      source: "qweather",
      qweather: { enabled: true, kid: "TCWHB4R3N5", sub: "", host: "" },
    },
    appearance: { font: "system", font_size: 14, scale: 1.0, radius: "round" },
    ui: {
      lang: "system",
      autostart: false,
      hover_close_ms: 1500,
      fullscreen_avoid: true,
      hover_expand_ms: 180,
      hover_switch_ms: 70,
    },
    agents: { hidden: [], order: [] },
    modules: {},
    privacy: true,
    clip: {},
    search: {},
  };

  let cfg = null;
  let loaded = false;
  const subs = new Set();

  const clone = (o) => JSON.parse(JSON.stringify(o));

  function merge(base, patch) {
    const out = clone(base);
    for (const [k, v] of Object.entries(patch || {})) {
      if (v && typeof v === "object" && !Array.isArray(v) && out[k] && typeof out[k] === "object") {
        out[k] = merge(out[k], v);
      } else {
        out[k] = clone(v);
      }
    }
    return out;
  }

  function fire() {
    for (const fn of subs) {
      try {
        fn(cfg);
      } catch (e) {
        I.log(`配置订阅者异常 ${e && e.message}`);
      }
    }
  }

  async function load() {
    try {
      const got = await I.invoke("get_config");
      cfg = merge(DEFAULTS, got || {});
    } catch (e) {
      I.log(`读配置失败（用默认值）：${e}`);
      cfg = clone(DEFAULTS);
    }
    loaded = true;
    fire();
    return cfg;
  }

  function get() {
    return cfg || (cfg = clone(DEFAULTS));
  }

  /** 深合并 patch 后落盘；apply=true 时后端同时应用模块开关。
   *  日志只记改了哪些键名：patch 里可能带 zen_key，不能把整份值写进调试日志。 */
  async function save(patch, apply) {
    cfg = merge(get(), patch || {});
    try {
      await I.invoke("save_config", { next: cfg });
      const keys = Object.keys(patch || {}).join(",") || "(无)";
      I.log(`配置已保存 keys=${keys}${apply === false ? "（不动模块开关）" : ""}`);
    } catch (e) {
      I.log(`保存配置失败：${e}`);
    }
    fire();
    return cfg;
  }

  I.cfg = {
    load,
    get,
    save,
    isLoaded: () => loaded,
    subscribe: (fn) => (subs.add(fn), () => subs.delete(fn)),
    DEFAULTS,
  };
})(window.Atoll);