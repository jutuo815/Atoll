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
 * 可选字段：
 *   tint      徽章图标色 token（clock/wx/quota/search/feed/tray/clip），默认不变色
 *   order     面板翻页顺序（后端 catalog 也带顺序，两边以 catalog 为准）
 *   interval  期望刷新周期，只用来算「多久没更新算过期」
 *   bar       (data) => { icon, text } | null   —— 长条上的摘要
 *   footer    (data) => string                  —— 面板底部那行说明
 *   tick      (ctx) => void                     —— 每秒回调（大盘/走时用）
 *   onMount   (root, ctx) => void               —— DOM 落地后的钩子
 *   barItem   (ctx) => html                     —— 放在长条上时画什么（不定义就上不了长条）
 *   tickBar   (el, now) => void                 —— 长条条目的秒级更新（只改自己那块）
 *   noMeasure true                              —— 不参与「面板高度取最大值」（设置页这种长页面用，
 *                                                  它自己在面板里滚，不把别的页一起顶高）
 *
 * 别在 render 里做 IO：render 会为了量高度被反复调用。
 */
(function (I) {
  const REQUIRED = ["id", "title", "icon", "render"];
  const all = [];
  const byId = new Map();

  function defineModule(spec) {
    for (const k of REQUIRED) {
      if (!spec || !spec[k]) throw new Error(`[模块] 缺少必填字段 ${k}`);
    }
    if (byId.has(spec.id)) throw new Error(`[模块] id 重复：${spec.id}`);

    const m = {
      order: 100,
      tint: "",
      interval: 0,
      bar: null,
      footer: null,
      tick: null,
      onMount: null,
      noMeasure: false,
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
