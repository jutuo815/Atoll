/* 国际化（V3）：简体中文 / English / 跟随系统
 *
 * 用法：
 *   <span data-i18n="set.theme">主题</span>
 *   <button data-i18n-title="set.close">…</button>
 *   <input data-i18n-placeholder="set.qw_host_ph">
 *   I.t("set.close");
 *   I.i18n.apply(document);   // 重扫当前 DOM；切换语言时窗口内立即生效
 *
 * 规则：默认（zh）文案写在 HTML 里，切到 en 时按 data-i18n 覆盖；
 * 切回 zh 从词典回填，不依赖重新加载页面。
 */
(function (I) {
  const ZH = {
    "app.title": "Atoll 设置",
    "app.hint": "改完立刻生效",
    "app.close": "关闭（Esc）",
    "app.name": "Atoll",
    "btn.save": "保存",
    "btn.apply_hk": "应用并重新注册",
    "bar.add_left": "+ 左 / 上段",
    "bar.add_right": "+ 右 / 下段",
    "msg.saved": "已保存",
    "msg.save_failed": "没改成：",

    "g.general": "通用",
    "g.appearance": "外观与排版",
    "g.dock": "停靠与长条",
    "g.modules": "模块管理",
    "g.weather": "天气",
    "g.agents": "Agent 接入",
    "g.quota": "额度",
    "g.hotkeys": "翻译与热键",
    "g.about": "关于",

    "set.quota.desc": "免登优先：本机 Agent 的本地用量自动读取；需要官网精准余额时在此按需连接或填 API Key，完全可选",
    "set.quota.loading": "正在读取…",
    "set.quota.empty": "暂无可用 Agent",
    "set.quota.on_island": "已上岛",
    "set.quota.installed": "已安装",
    "set.quota.connect": "连接账号",
    "set.quota.finish": "完成连接",
    "set.quota.disconnect": "断开连接",
    "set.quota.clear": "清除",
    "set.quota.configured": "已配置",
    "set.quota.unconfigured": "未配置",
    "set.quota.connected": "已连接",
    "set.quota.disconnected": "未连接",
    "set.quota.saved": "已配置 ••••••（留空不改）",
    "set.quota.local_note": "本地用量统计，无需登录",
    "set.quota.opened": "已打开官方登录窗口，登录完成后回来点“完成连接”",
    "set.quota.key_saved": "API Key 已保存",
    "set.quota.key_cleared": "API Key 已清除",
    "set.quota.connected_done": "连接完成",
    "set.quota.disconnected": "已断开连接",
    "set.quota.key_empty": "没填 key（不改）",
    "quota.empty": "暂无数据",

    "set.theme": "主题",
    "set.theme.desc": "曜黑 / 瓷白 / 跟随系统深浅色自动切换",
    "set.theme.ink": "曜黑",
    "set.theme.porcelain": "瓷白",
    "set.theme.auto": "跟随系统",
    "set.lang": "语言",
    "set.lang.desc": "界面语言，切换后所有窗口立即生效",
    "set.lang.zh": "简体中文",
    "set.lang.en": "English",
    "set.lang.system": "跟随系统",
    "set.autostart": "开机自动启动",
    "set.autostart.desc": "登录 Windows 后自动拉起 Atoll（写入当前用户启动项，不需要管理员权限）",
    "set.fullscreen": "全屏应用 / 游戏时自动隐藏",
    "set.fullscreen.desc": "检测到前台全屏窗口时自动收起岛并停用边缘悬停，退出全屏后自动恢复",
    "set.hover_close": "离开后自动合上延迟",
    "set.hover_close.desc": "鼠标离开岛后多久收回去；收起前会再确认一次光标位置",
    "set.hover_close.800": "0.8 秒",
    "set.hover_close.1500": "1.5 秒",
    "set.hover_close.3000": "3 秒",
    "set.hover_sens": "悬停展开灵敏度",
    "set.hover_sens.desc": "鼠标停在长条上多久展开；越灵敏越快，越从容越防误触",
    "set.hover_sens.quick": "灵敏",
    "set.hover_sens.normal": "标准",
    "set.hover_sens.calm": "从容",
    "set.privacy": "额度备注里隐藏账号",
    "set.privacy.desc": "把邮箱 / 手机号自动脱敏成 a***@b.com / 138****1234",

    "set.font": "全局字体",
    "set.font.desc": "改了马上生效（岛、设置窗、搜索窗共用）",
    "set.font.system": "系统默认",
    "set.font.harmony": "HarmonyOS Sans",
    "set.font.sourcehan": "思源黑体",
    "set.font.yahei": "微软雅黑",
    "set.font.mono": "等宽极客",
    "set.font.custom": "自定义…",
    "set.font.custom_ph": "填一个本机已安装的字体名",
    "set.font_size": "字号",
    "set.font_size.desc": "基础字号 12 ~ 16 px",
    "set.scale": "界面缩放",
    "set.scale.desc": "整体放大 / 缩小，小屏或高分屏都合适",
    "set.radius": "面板圆角",
    "set.radius.desc": "灵动圆润 或 克制方正",
    "set.radius.round": "圆润",
    "set.radius.square": "方正",
    "set.live_hint": "外观改动实时生效，不用重启",

    "set.dock_edge": "停靠位置",
    "set.dock_edge.desc": "岛永远吸附在屏幕的一条边上，不会悬空；拖到别的边松手也会自动吸附",
    "set.dock_edge.top": "顶边",
    "set.dock_edge.left": "左边竖排",
    "set.dock_edge.right": "右边竖排",
    "set.recenter": "一键复位",
    "set.recenter.desc": "回到主屏顶边正中（换过显示器 / 分辨率后点这个）",
    "set.recenter.btn": "复位到顶边正中",
    "set.bar_left": "长条上半段 / 左段",
    "set.bar_left.desc": "顶边时显示在右侧组前面 / 竖排时显示在 Agent 下方；可上下调整顺序",
    "set.bar_right": "长条下半段 / 右段",
    "set.bar_right.desc": "顶边时显示在右侧 / 竖排时显示在最下方；可上下调整顺序",
    "set.bar_note": "提示：取消固定后，鼠标悬停即展开、离开自动合上；收起键 / Esc 可立即收起",
    "set.bar_empty": "暂时没有可用条目",

    "set.modules.desc": "关掉的模块从长条和面板一起消失，也不再起后台线程",
    "set.modules.threads": "线程",

    "set.place": "城市",
    "set.place.desc": "支持中文名搜索（和风 GeoAPI）；选一个就会更新经纬度",
    "set.place.ph": "输入城市名，例如：塔城",
    "set.place.search": "搜索",
    "set.place.searching": "搜索中…",
    "set.place.found": "选择城市",
    "set.place.none": "没搜到，换个写法试试",
    "set.latlon": "经纬度",
    "set.latlon.desc": "纬度 / 经度（十进制度，北纬、东经为正）",
    "set.source": "天气数据源",
    "set.source.desc": "和风天气官方（含中国气象台预警 + AQI）；不可用时自动回退 Open-Meteo",
    "set.source.qweather": "和风天气",
    "set.source.open": "Open-Meteo",
    "set.qw_enabled": "启用和风天气",
    "set.qw_enabled.desc": "关闭后直接用 Open-Meteo",
    "set.qw_dev": "开发者 ID（iss）",
    "set.qw_dev.desc": "和风控制台 → 设置 → 开发者 ID（Q 开头），写进 JWT payload.iss，JWT 鉴权必填",
    "set.qw_kid": "凭据 ID（kid）",
    "set.qw_kid.desc": "和风控制台 → 项目管理 → 凭据 ID，写进 JWT header",
    "set.qw_sub": "项目 ID（sub）",
    "set.qw_sub.desc": "和风控制台 → 项目管理 → 项目 ID，写进 JWT payload",
    "set.qw_host": "API Host",
    "set.qw_host.desc": "项目专属 API Host（例如 xxxx.re.qweatherapi.com）",
    "set.qw_host_ph": "xxxx.re.qweatherapi.com",
    "set.qw_key": "Ed25519 私钥",
    "set.qw_key.desc": "只从本机文件读取并签发 JWT，不会写进配置、也不会发给界面",
    "set.qw_key.found": "已找到",
    "set.qw_key.missing": "未找到",
    "set.qw_test": "测试连接",
    "set.qw_test.desc": "用当前保存的凭据实际请求一次和风实时天气",
    "set.qw_test.btn": "开始测试",
    "set.qw_test.running": "测试中…",
    "set.qw_test.ok": "连接正常",
    "set.qw_test.fail": "连接失败",
    "set.qw_refresh": "刷新天气",
    "set.qw_note": "私钥只留在本机；签发用纯 Rust Ed25519，不经过系统证书库 / Windows Hello。",

    "set.clip_hotkey": "截图热键",
    "set.clip_hotkey.desc": "默认 Alt+Shift+S；保存后立即重新注册",
    "set.search_hotkey": "搜索窗热键",
    "set.search_hotkey.desc": "默认 Alt+Space；叫出能打字的本地搜索小窗",
    "set.stash_hotkey": "中转站浮层热键",
    "set.stash_hotkey.desc": "默认 Alt+V；叫出剪贴板历史浮层，数字键 1–9 直接取前 9 条",
    "set.stash_auto": "复制即收录",
    "set.stash_auto.desc": "关掉后不再自动记新复制的内容（拖入 / 截图存中转不受影响）",
    "set.stash_auto.on": "开",
    "set.stash_auto.off": "关",
    "set.stash_max_items": "最多保留条数",
    "set.stash_max_items.desc": "默认 200 条；钉住的不计入清理",
    "set.stash_max_days": "最多保留天数",
    "set.stash_max_days.desc": "默认 30 天；钉住的不清理",
    "set.stash_blacklist": "应用黑名单",
    "set.stash_blacklist.desc": "每行一个进程名（不带 .exe），来自这些应用的复制不收录",
    "set.stash_save": "保存中转站策略",
    "set.tr_route": "翻译通道",
    "set.tr_route.desc": "截图「译」按钮走哪条路：本机 Magpie 网关免 key，或 OpenCode Zen（要 key）",
    "set.tr_route.magpie": "Magpie 网关",
    "set.tr_route.zen": "OpenCode Zen",
    "set.gw_base": "Magpie 网关地址",
    "set.gw_base.desc": "到 /v1 为止，例如 http://127.0.0.1:3425/v1",
    "set.gw_model": "Magpie 模型 / 路由组",
    "set.gw_model.desc": "从网关拉到的可用列表里选，或手填 group/xxx、auto/xxx",
    "set.zen_key": "OpenCode Zen Key",
    "set.zen_key.desc": "留空则只截图不翻译（不会假装能翻）；key 只存在本机配置里",
    "set.zen_key.ph": "sk-…",
    "set.zen_key.saved_ph": "已保存，留空不改",
    "set.zen_model": "OCR 翻译模型",
    "set.zen_model.desc": "走 Zen 通道时送多模态模型做翻译",
    "set.tr_to": "译文语言",
    "set.tr_to.desc": "截图翻译的目标语言",
    "set.tr_to.zh": "中文",
    "set.tr_to.en": "English",

    "set.about.tagline": "永远贴边的 AI 仪表盘 · 只展示、不派活",
    "set.about.version": "版本",
    "set.about.config": "配置文件",
    "set.about.preview": "开发预览",
    "set.about.preview.desc": "不启动真窗口也能看界面：ui/preview.html?theme=ink&page=weather&edge=left",
  };

  const EN = {
    "app.title": "Atoll Settings",
    "app.hint": "Changes apply instantly",
    "app.close": "Close (Esc)",
    "app.name": "Atoll",
    "btn.save": "Save",
    "btn.apply_hk": "Apply & re-register",
    "bar.add_left": "+ Leading",
    "bar.add_right": "+ Trailing",
    "msg.saved": "Saved",
    "msg.save_failed": "Failed: ",

    "g.general": "General",
    "g.appearance": "Appearance",
    "g.dock": "Dock & Bar",
    "g.modules": "Modules",
    "g.weather": "Weather",
    "g.agents": "Agent Bridge",
    "g.quota": "Quota",
    "g.hotkeys": "Translation & Hotkeys",
    "g.about": "About",

    "set.quota.desc": "Sign-in first: local usage of on-island agents is read automatically. Connect an account or paste an API Key only if you want precise official balance — entirely optional.",
    "set.quota.loading": "Reading…",
    "set.quota.empty": "No agents detected",
    "set.quota.on_island": "On island",
    "set.quota.installed": "Installed",
    "set.quota.connect": "Connect account",
    "set.quota.finish": "Finish connecting",
    "set.quota.disconnect": "Disconnect",
    "set.quota.clear": "Clear",
    "set.quota.configured": "Configured",
    "set.quota.unconfigured": "Not configured",
    "set.quota.connected": "Connected",
    "set.quota.disconnected": "Not connected",
    "set.quota.saved": "Configured •••••• (leave blank to keep)",
    "set.quota.local_note": "Local usage only, no sign-in needed",
    "set.quota.opened": "Official sign-in window opened; once you've logged in, come back and tap “Finish connecting”.",
    "set.quota.key_saved": "API key saved",
    "set.quota.key_cleared": "API key cleared",
    "set.quota.connected_done": "Connected",
    "set.quota.disconnected": "Disconnected",
    "set.quota.key_empty": "Empty — key unchanged",
    "quota.empty": "No data",

    "set.theme": "Theme",
    "set.theme.desc": "Ink / Porcelain / follow Windows light & dark automatically",
    "set.theme.ink": "Ink",
    "set.theme.porcelain": "Porcelain",
    "set.theme.auto": "System",
    "set.lang": "Language",
    "set.lang.desc": "Interface language; all windows switch instantly",
    "set.lang.zh": "简体中文",
    "set.lang.en": "English",
    "set.lang.system": "System",
    "set.autostart": "Launch at sign-in",
    "set.autostart.desc": "Starts Atoll after you log in to Windows (current-user Run key, no admin needed)",
    "set.fullscreen": "Hide during fullscreen apps / games",
    "set.fullscreen.desc": "Auto-collapses the island and pauses edge hover while a fullscreen window is in front; restores afterwards",
    "set.hover_close": "Auto-collapse delay",
    "set.hover_close.desc": "How long to wait after the pointer leaves before collapsing (cursor is re-checked first)",
    "set.hover_close.800": "0.8 s",
    "set.hover_close.1500": "1.5 s",
    "set.hover_close.3000": "3 s",
    "set.hover_sens": "Hover sensitivity",
    "set.hover_sens.desc": "How long the pointer must rest on the bar before it expands",
    "set.hover_sens.quick": "Quick",
    "set.hover_sens.normal": "Normal",
    "set.hover_sens.calm": "Calm",
    "set.privacy": "Mask accounts in quota notes",
    "set.privacy.desc": "Turns emails / phone numbers into a***@b.com / 138****1234",

    "set.font": "Global font",
    "set.font.desc": "Applies immediately across the island, settings and search windows",
    "set.font.system": "System default",
    "set.font.harmony": "HarmonyOS Sans",
    "set.font.sourcehan": "Source Han Sans",
    "set.font.yahei": "Microsoft YaHei",
    "set.font.mono": "Mono geek",
    "set.font.custom": "Custom…",
    "set.font.custom_ph": "Type an installed font family name",
    "set.font_size": "Font size",
    "set.font_size.desc": "Base size 12 – 16 px",
    "set.scale": "Interface scale",
    "set.scale.desc": "Zoom the whole UI up or down",
    "set.radius": "Corner style",
    "set.radius.desc": "Soft rounded or restrained square",
    "set.radius.round": "Rounded",
    "set.radius.square": "Square",
    "set.live_hint": "Appearance changes apply live — no restart needed",

    "set.dock_edge": "Docked edge",
    "set.dock_edge.desc": "The island always sticks to one screen edge and never floats; drop it near another edge to snap",
    "set.dock_edge.top": "Top",
    "set.dock_edge.left": "Left rail",
    "set.dock_edge.right": "Right rail",
    "set.recenter": "Recenter",
    "set.recenter.desc": "Back to top-center of the primary display (after switching monitors / resolutions)",
    "set.recenter.btn": "Reset to top-center",
    "set.bar_left": "Leading group",
    "set.bar_left.desc": "Shown before the trailing group on top / below the agents on a rail. Reorder with the arrows",
    "set.bar_right": "Trailing group",
    "set.bar_right.desc": "Shown at the far end on top / at the bottom on a rail. Reorder with the arrows",
    "set.bar_note": "Tip: no pinning — hover to open, leave to auto-collapse; the collapse button / Esc closes immediately",
    "set.bar_empty": "No bar items available",

    "set.modules.desc": "Disabled modules disappear from the bar and panel and stop their background thread",
    "set.modules.threads": "threads",

    "set.place": "City",
    "set.place.desc": "Search by name (QWeather GeoAPI); picking one updates latitude & longitude",
    "set.place.ph": "City name, e.g. Tacheng",
    "set.place.search": "Search",
    "set.place.searching": "Searching…",
    "set.place.found": "Pick a city",
    "set.place.none": "Nothing found — try another spelling",
    "set.latlon": "Coordinates",
    "set.latlon.desc": "Latitude / longitude in decimal degrees (N and E are positive)",
    "set.source": "Weather source",
    "set.source.desc": "QWeather official (China Meteorological Administration alerts + AQI); falls back to Open-Meteo automatically",
    "set.source.qweather": "QWeather",
    "set.source.open": "Open-Meteo",
    "set.qw_enabled": "Enable QWeather",
    "set.qw_enabled.desc": "Turn off to use Open-Meteo only",
    "set.qw_dev": "Developer ID (iss)",
    "set.qw_dev.desc": "QWeather console → Settings → Developer ID (starts with Q); goes into JWT payload.iss (required for JWT auth)",
    "set.qw_kid": "Credential ID (kid)",
    "set.qw_kid.desc": "QWeather console → Project → Credential ID, goes into the JWT header",
    "set.qw_sub": "Project ID (sub)",
    "set.qw_sub.desc": "QWeather console → Project → Project ID, goes into the JWT payload",
    "set.qw_host": "API Host",
    "set.qw_host.desc": "Your project's dedicated API host (e.g. xxxx.re.qweatherapi.com)",
    "set.qw_host_ph": "xxxx.re.qweatherapi.com",
    "set.qw_key": "Ed25519 private key",
    "set.qw_key.desc": "Read locally to sign JWTs only — never written to config or sent to the UI",
    "set.qw_key.found": "Found",
    "set.qw_key.missing": "Missing",
    "set.qw_test": "Test connection",
    "set.qw_test.desc": "Makes one real QWeather current-weather request with the saved credentials",
    "set.qw_test.btn": "Run test",
    "set.qw_test.running": "Testing…",
    "set.qw_test.ok": "Connected",
    "set.qw_test.fail": "Failed",
    "set.qw_refresh": "Refresh weather",
    "set.qw_note": "The private key stays on this machine; signing uses pure-Rust Ed25519 (no Windows cert store / Hello).",

    "set.clip_hotkey": "Screenshot hotkey",
    "set.clip_hotkey.desc": "Default Alt+Shift+S; re-registered right after saving",
    "set.search_hotkey": "Search hotkey",
    "set.search_hotkey.desc": "Default Alt+Space; opens the typeable local search window",
    "set.stash_hotkey": "Clipboard overlay hotkey",
    "set.stash_hotkey.desc": "Default Alt+V; opens clipboard history, keys 1–9 pick the first nine items",
    "set.stash_auto": "Capture on copy",
    "set.stash_auto.desc": "Turn off to stop recording new copies automatically (drag-in / save-from-screenshot still work)",
    "set.stash_auto.on": "On",
    "set.stash_auto.off": "Off",
    "set.stash_max_items": "Max items kept",
    "set.stash_max_items.desc": "Default 200; pinned items don't count toward pruning",
    "set.stash_max_days": "Max days kept",
    "set.stash_max_days.desc": "Default 30 days; pinned items are never pruned",
    "set.stash_blacklist": "App blacklist",
    "set.stash_blacklist.desc": "One process name per line (no .exe); copies from these apps are skipped",
    "set.stash_save": "Save clipboard policy",
    "set.tr_route": "Translation channel",
    "set.tr_route.desc": "Where the screenshot Translate button goes: local Magpie gateway (no key) or OpenCode Zen (needs key)",
    "set.tr_route.magpie": "Magpie gateway",
    "set.tr_route.zen": "OpenCode Zen",
    "set.gw_base": "Magpie gateway URL",
    "set.gw_base.desc": "Up to /v1, e.g. http://127.0.0.1:3425/v1",
    "set.gw_model": "Magpie model / route group",
    "set.gw_model.desc": "Pick from routes the gateway reports, or type group/xxx, auto/xxx",
    "set.zen_key": "OpenCode Zen key",
    "set.zen_key.desc": "Empty = screenshots only, no fake translation; the key stays in the local config",
    "set.zen_key.ph": "sk-…",
    "set.zen_key.saved_ph": "Saved — leave blank to keep",
    "set.zen_model": "OCR translation model",
    "set.zen_model.desc": "Multimodal model used when translating through Zen",
    "set.tr_to": "Target language",
    "set.tr_to.desc": "Language screenshots are translated into",
    "set.tr_to.zh": "中文",
    "set.tr_to.en": "English",

    "set.about.tagline": "The always-docked AI dashboard · shows, never dispatches",
    "set.about.version": "Version",
    "set.about.config": "Config file",
    "set.about.preview": "Dev preview",
    "set.about.preview.desc": "Inspect the UI without launching the app: ui/preview.html?theme=ink&page=weather&edge=left",
  };

  const DICT = { zh: ZH, en: EN };
  let lang = "zh";

  function resolve() {
    const pref = (I.cfg && I.cfg.isLoaded && I.cfg.isLoaded() ? I.cfg.get().ui && I.cfg.get().ui.lang : "") || "system";
    if (pref === "en") return "en";
    if (pref === "zh") return "zh";
    const nav = (navigator.language || "zh-CN").toLowerCase();
    return nav.startsWith("zh") ? "zh" : "en";
  }

  function t(key, vars) {
    let s = (DICT[lang] && DICT[lang][key]) || ZH[key];
    if (s == null) s = key;
    if (vars) {
      for (const [k, v] of Object.entries(vars)) s = s.split(`{${k}}`).join(String(v));
    }
    return s;
  }

  /** 把当前语言写到 DOM：textContent / title / placeholder / aria-label */
  function apply(root) {
    const scope = root || document;
    document.documentElement.lang = lang === "en" ? "en" : "zh-CN";
    scope.querySelectorAll("[data-i18n]").forEach((el) => {
      el.textContent = t(el.dataset.i18n);
    });
    scope.querySelectorAll("[data-i18n-title]").forEach((el) => {
      el.title = t(el.dataset.i18nTitle);
    });
    scope.querySelectorAll("[data-i18n-placeholder]").forEach((el) => {
      el.placeholder = t(el.dataset.i18nPlaceholder);
    });
    scope.querySelectorAll("[data-i18n-aria]").forEach((el) => {
      el.setAttribute("aria-label", t(el.dataset.i18nAria));
    });
  }

  function set(next) {
    lang = next === "en" || next === "zh" ? next : resolve();
    return lang;
  }

  I.t = t;
  I.i18n = {
    set,
    apply,
    lang: () => lang,
    resolve,
    refresh: () => {
      lang = resolve();
      apply(document);
      return lang;
    },
  };
  I.i18n.refresh();
})(window.Atoll);