/* 配置（前后端唯一一份「这台机器的习惯」）
 *
 * 存在 %APPDATA%\atoll\config.json，由 Rust 读写；前端只持有一份副本，
 * 改完整份回传（save_config），避免两边各改一半互相覆盖。
 *
 * 谁在用它：
 *   · app.js   长条左右显示哪些条目、位置锚点
 *   · theme.js 耀黑/瓷白
 *   · 设置页   改的就是这份东西
 */
(function (I) {
  const DEFAULTS = {
    theme: null,
    bar: { left: [], right: ["calendar", "weather", "quota", "tray"] },
    window: { cx: null, cy: 0 },
    weather: { lat: 46.75, lon: 82.98, place: "塔城" },
    agents: { hidden: [], order: [] },
    modules: {},
  };

  let cfg = null;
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
    fire();
    return cfg;
  }

  function get() {
    return cfg || (cfg = clone(DEFAULTS));
  }

  /** 深合并 patch 后落盘；apply=true 时后端同时应用模块开关 */
  async function save(patch, apply) {
    cfg = merge(get(), patch || {});
    try {
      await I.invoke("save_config", { next: cfg });
      I.log(`配置已保存 ${JSON.stringify(patch)}${apply === false ? "（不动模块开关）" : ""}`);
    } catch (e) {
      I.log(`保存配置失败：${e}`);
    }
    fire();
    return cfg;
  }

  I.cfg = { load, get, save, subscribe: (fn) => (subs.add(fn), () => subs.delete(fn)), DEFAULTS };
})(window.Atoll);
