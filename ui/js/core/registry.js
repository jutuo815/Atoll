/* 模块注册表
 *
 * 加一个前端模块 = 调一次 defineModule({...})。最少只需要四个字段：
 *
 *   Atoll.registry.defineModule({
 *     id: "weather",                 // 必须和后端 Module::id() 一致
 *     title: "天气",
 *     icon: Atoll.icons.sun,        // 徽章图标（13px 线条）
 *     render: (ctx) => "<html>",     // ctx = { data, snap, esc, hhmm }
 *   });
 *
 * 可选字段（默认值见下）：
 *   tint       徽章图标色 token（clock/wx/quota/search/feed/tray/clip），默认不变色
 *   order      面板翻页顺序（后端 catalog 也带顺序，两边以 catalog 为准），默认 100
 *   onMount    (root, ctx) => void  DOM 落地后的钩子，需幂等
 *   barItem    (ctx) => html        放在长条上时画什么（不定义就上不了长条）
 *   tickBar    (el, now) => void    长条条目的秒级更新（只改自己那块）
 *   noMeasure  true                 不参与「面板高度取最大值」（设置页这种长页面用）
 *   patch      (pbody, ctx) => void  同模块刷新时复用 DOM 的局部补丁（保留动画相位）
 *   syncBar    (bi, ctx) => void    长条条目局部同步（不重建旋转 SVG）
 *   refreshRoutes () => Promise|void 手动刷新翻译路由清单
 *
 * 遗留兼容（旧契约声明、当前无模块使用；保留默认值与透传，不建议新模块再用）：
 *   interval   期望刷新周期，只用来算「多久没更新算过期」
 *   bar        (data) => { icon, text } | null  长条摘要（实际长条摘要走 barItem）
 *   footer     (data) => string                 面板底部说明（实际由 frame.foot 统一画）
 *   tick       (ctx) => void                    每秒回调（秒级更新走 tickBar / clockbus）
 *
 * 别在 render 里做 IO：render 会为了量高度被反复调用。
 */
(function (I) {
  const REQUIRED = ["id", "title", "icon", "render"];

  /* 已知契约字段；不在表内的键会 console.warn，便于及早发现拼写错误 / 契约漂移。 */
  const KNOWN = new Set([
    "id",
    "title",
    "icon",
    "render",
    "tint",
    "order",
    "interval",
    "bar",
    "footer",
    "tick",
    "onMount",
    "noMeasure",
    "barItem",
    "tickBar",
    "patch",
    "syncBar",
    "refreshRoutes",
  ]);

  /* 遗留可选兼容字段（见文件头注释）：出现时给一条降级提示，不报错。 */
  const LEGACY = new Set(["interval", "bar", "footer", "tick"]);

  const all = [];
  const byId = new Map();

  function defineModule(spec) {
    if (!spec || typeof spec !== "object") throw new Error("[模块] defineModule 需要一个对象");
    for (const k of REQUIRED) {
      if (spec[k] == null) throw new Error(`[模块] 缺少必填字段 ${k}`);
    }
    if (byId.has(spec.id)) throw new Error(`[模块] id 重复：${spec.id}`);

    for (const k of Object.keys(spec)) {
      if (!KNOWN.has(k)) {
        console.warn(`[模块 ${spec.id}] 未知字段 "${k}"（不在注册表契约内，请核对拼写）`);
      } else if (LEGACY.has(k)) {
        console.warn(`[模块 ${spec.id}] 字段 "${k}" 为遗留兼容字段，新模块请改用对应现行契约`);
      }
    }

    const m = {
      order: 100,
      tint: "",
      interval: 0,
      bar: null,
      footer: null,
      tick: null,
      onMount: null,
      noMeasure: false,
      patch: null,
      syncBar: null,
      refreshRoutes: null,
      ...spec,
    };
    all.push(m);
    byId.set(m.id, m);
    return m;
  }

  /** 按面板顺序给出全部模块（后端 catalog 的顺序优先，见 app.js） */
  const list = () => all.slice();
  const get = (id) => byId.get(id) || null;

  I.registry = { defineModule, list, get };
})(window.Atoll);
