/* 统一卡片外壳 + 四种标准状态
 *
 * 任何模块只负责「数据到 HTML 的那一段」，下面这些由框架统一画：
 *   · 头部：徽章 + 标题 + 角标（示例 / 还没接）+ 右侧 ⋯
 *   · loading：骨架条
 *   · todo：空态 + 说明 + 后续步骤
 *   · error 且从没成功：降级卡片（这是「不崩不空白」的兜底）
 *   · error 但有旧数据：照常画旧数据 + 底部「数据源异常 · 显示 HH:MM 的快照」
 */
(function (I) {
  const skel = () => `<div class="sk"><i></i><i></i><i class="s"></i></div>`;

  function head(spec, snap) {
    const tags = [];
    if (snap.data && snap.data.stub) tags.push(`<span class="tag">示例</span>`);
    if (snap.status === "todo") tags.push(`<span class="tag dim">未接入</span>`);
    return `<div class="phead">
      ${I.badge(spec.tint, spec.icon)}
      <span class="ttl">${I.esc(spec.title)}</span>
      ${tags.join("")}
      <button class="more" data-mod-more="${I.esc(spec.id)}" title="模块菜单：刷新 / 隐藏 / 设置">⋯</button>
    </div>`;
  }

  function errorCard(snap) {
    const why = snap.error ? I.esc(snap.error) : "没有可用的数据源";
    return `<div class="state err">
      ${I.badge("", I.icons.warn, "bad")}
      <div class="state-txt">
        <b>取不到数据</b>
        <span>${why}</span>
      </div>
    </div>`;
  }

  function todoCard(snap) {
    const hint = (snap.data && snap.data.hint) || "还没接";
    const step = (snap.data && snap.data.step) || "";
    return `<div class="state todo">
      <div class="state-txt">
        <b>${I.esc(hint)}</b>
        ${step ? `<span>排期：${I.esc(step)}</span>` : ""}
        <span class="dim">数据源接进来后这个面板不用改结构</span>
      </div>
    </div>`;
  }

  function foot(spec, snap) {
    if (snap.status === "error") {
      const when = snap.updated_at ? `显示 ${I.hhmm(snap.updated_at)} 的快照 · ` : "";
      const why = snap.error ? I.esc(snap.error) : "刷新失败";
      return `<div class="pfoot warn">
        <span title="数据源异常：${why}">${when}数据源异常：${why}</span>
        <button class="retry" data-act="retry" data-id="${spec.id}">重试</button>
      </div>`;
    }
    if (snap.status === "todo") return "";
    // 还没数据（loading / 首次失败）时 data 是 null，footer 不能硬读字段
    const extra = snap.data && spec.footer ? spec.footer(snap.data, snap) : "";
    return extra ? `<div class="pfoot"><span>${extra}</span></div>` : "";
  }

  function card(spec) {
    const snap = I.store.get(spec.id);
    const leds = head(spec, snap);

    if (snap.status === "loading") return leds + skel() + foot(spec, snap);
    if (snap.status === "todo") return leds + todoCard(snap) + foot(spec, snap);
    if (snap.status === "error" && !I.store.hasData(spec.id)) {
      return leds + errorCard(snap) + foot(spec, snap);
    }
    if (!I.store.hasData(spec.id)) return leds + skel() + foot(spec, snap);

    const body = spec.render({ data: snap.data, snap, esc: I.esc, hhmm: I.hhmm });
    return leds + body + foot(spec, snap);
  }

  I.frame = { card };
})(window.Atoll);
