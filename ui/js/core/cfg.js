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
    bar: { left: [], right: ["calendar", "weather", "quota", "clip", "search", "clipboard", "assistant"] },
    window: { edge: "top", anchor: 0.5, monitor: null, cx: null, cy: null },
    weather: {
      lat: 39.9042,
      lon: 116.4074,
      place: "北京",
      source: "open-meteo",
      unit: "c",
      alert_notify: true,
      refresh_min: 60,
      qweather: { enabled: true, developer_id: "", kid: "", sub: "", host: "" },
    },
    appearance: { font: "system", font_size: 14, scale: 1.0, radius: "round" },
    ui: {
      lang: "system",
      autostart: false,
      hover_close_ms: 1500,
      fullscreen_avoid: "hide",
      hover_expand_ms: 180,
      hover_switch_ms: 70,
      paused: false,
      remember_last_page: true,
      wheel_speed: "normal",
    },
    agents: {
      hidden: [],
      order: [],
      inline_approval: false,
      sound_notify: false,
      sound_min_secs: 30,
      bridge_port: 17850,
      quota_show_all: true,
      notify_events: ["done", "wait", "error"],
      quiet_hours: false,
      quiet_start: "22:00",
      quiet_end: "08:00",
      sound_mode: "chime",
      tts_voice: "zh-CN-XiaoxiaoNeural",
      tts_rate: 0,
    },
    modules: {},
    privacy: true,
    log_level: "info",
    proxy_url: "",
    updates: { enabled: false, manifest_url: "", auto_check: false },
    calendar: { week_start: "mon", show_lunar: true, show_terms: true, show_holidays: true, view: "month" },
    assistant: { provider: "magpie", base_url: "http://127.0.0.1:3425/v1", api_key: "", model: "", voice_remind: false },
    quota: { refresh_secs: 30, display_mode: "remaining", alert_enabled: false, alert_percent: 20, forecast_warn: false },
    clip: {
      hotkey: "Alt+Shift+S",
      route: "off",
      gw_base: "",
      gw_model: "",
      api_key: "",
      zen_key: "",
      to: "中文",
      zen_model: "gpt-5-mini",
      save_dir: "",
      format: "png",
      auto_save: true,
      keep_count: 60,
      ocr_lang: "zh-en",
    },
    search: { hotkey: "Alt+Space", scope: ["files", "apps", "stash", "ocr"], exclude_dirs: [], max_results: 20, app_action: "focus" },
    stash: {
      hotkey: "Alt+V",
      auto_capture: true,
      max_items: 200,
      max_days: 30,
      blacklist: [],
      capture_types: ["text", "image", "file"],
      max_text_mb: 4,
      max_image_mb: 10,
      max_storage_gb: 2,
    },
    hotkeys: { clip: "Ctrl+Alt+S", search: "Ctrl+Alt+F", stash: "Ctrl+Alt+V", assistant: "Ctrl+Alt+A", toggle_island: "", toggle_pause: "", open_prefs: "" },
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

  /** 深合并 patch 后落盘（后端 save_config 会同时应用模块开关/热键等）。
   *  串行排队，且基于上一份成功提交的 cfg 合并：快速连续改多处时既不互相丢字段，也不乱序覆盖后端。
   *  保存失败不改本地 cfg 并向上抛错，由设置页统一提示「没改成」，绝不静默假报成功。
   *  日志只记改了哪些键名：patch 里可能带 zen_key，不能把整份值写进调试日志。 */
  let saveQueue = Promise.resolve();
  function save(patch, apply) {
    void apply; // 后端统一按 cfg.modules 应用开关，此处保留形参兼容旧调用
    const keys = Object.keys(patch || {}).join(",") || "(无)";
    const run = saveQueue.then(async () => {
      const next = merge(get(), patch || {});
      try {
        await I.invoke("save_config", { next });
      } catch (e) {
        I.log(`保存配置失败：${e}`);
        throw e;
      }
      cfg = next;
      I.log(`配置已保存 keys=${keys}`);
      fire();
      return cfg;
    });
    // 链本身吞掉 rejection 继续跑后续排队任务；返回给调用方的 promise 仍保留失败 rejection
    saveQueue = run.catch(() => {});
    return run;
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