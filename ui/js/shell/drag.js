/* Atoll 壳 · 拖拽：跟着光标走，松手必吸附三条边之一（永不悬空） */
(function (I) {
  const B = I.__shell;
  const S = B.S;
  const R = B.refs;
  const f = B.f;
  const { island, bar } = R;

  function endDrag() {
    const d = B.flags.drag;
    B.flags.drag = null;
    if (!d) return;
    if (d.raf) {
      cancelAnimationFrame(d.raf);
      d.raf = 0;
    }
    if (d.el && d.el.hasPointerCapture && d.el.hasPointerCapture(d.id)) {
      try {
        d.el.releasePointerCapture(d.id);
      } catch (_) {}
    }
    delete island.dataset.dragging;
    if (!d.moved) {
      S.lastClickTarget = d.tg || null;
      return;
    }
    S.suppressClick = true;
    setTimeout(() => {
      S.suppressClick = false;
    }, 0);
    const cur = d.lastCursor || { x: d.sx, y: d.sy };
    I.log(`drag end at ${Math.round(cur.x)},${Math.round(cur.y)} → ${d.edge}`);
    I.invoke("snap_atoll", {
      cursorX: cur.x,
      cursorY: cur.y,
      curEdge: d.edge,
    })
      .then(async (r) => {
        const landed = r && r.edge ? r.edge : d.edge;
        f.applyEdge(landed, "snap");
        await I.cfg.load();
      })
      .catch((e) => {
        I.log(`snap_atoll 失败：${e}`);
        f.syncSize();
      });
  }

  bar.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    S.lastClickTarget = null;
    if (e.target.closest("[data-no-drag]")) return;
    const tg = e.target.closest(".agb, .agn, [data-item]");
    B.flags.drag = {
      id: e.pointerId,
      sx: e.screenX,
      sy: e.screenY,
      grabDx: 0,
      grabDy: 0,
      edge: f.edge(),
      ready: false,
      moved: false,
      lastCursor: { x: e.screenX, y: e.screenY },
      pending: null,
      raf: 0,
      el: bar,
      tg,
    };
    try {
      bar.setPointerCapture(e.pointerId);
    } catch (_) {}
    I.invoke("atoll_rect")
      .then((r) => {
        const drag = B.flags.drag;
        if (!drag || !r) return;
        let ox = 0;
        let oy = 0;
        if (Array.isArray(r)) {
          ox = Number(r[0]) || 0;
          oy = Number(r[1]) || 0;
          if (r.length > 4 && Number(r[4]) <= 0.5 && drag.edge === "top") drag.edge = "left";
        } else {
          ox = Number(r.x) || 0;
          oy = Number(r.y) || 0;
          drag.edge = f.normalizeEdge(r.edge || drag.edge);
        }
        drag.grabDx = drag.sx - ox;
        drag.grabDy = drag.sy - oy;
        drag.ready = true;
      })
      .catch((err) => I.log(`atoll_rect 失败 ${err}`));
  });

  bar.addEventListener("pointermove", (e) => {
    const drag = B.flags.drag;
    if (!drag || e.pointerId !== drag.id || !drag.ready) return;
    const dx = e.screenX - drag.sx;
    const dy = e.screenY - drag.sy;
    if (!drag.moved && Math.abs(dx) + Math.abs(dy) < 5) return;
    if (!drag.moved) {
      drag.moved = true;
      island.dataset.dragging = "1";
      clearTimeout(S.hoverTimer);
      S.hoverTimer = 0;
      clearTimeout(S.leaveTimer);
      if (S.expanded) f.setExpanded(false, "drag");
      I.log(`drag start（grab ${Math.round(drag.grabDx)},${Math.round(drag.grabDy)}）`);
    }
    drag.lastCursor = { x: e.screenX, y: e.screenY };
    drag.pending = { x: e.screenX, y: e.screenY };
    if (drag.raf) return;
    drag.raf = requestAnimationFrame(() => {
      const d = B.flags.drag;
      if (!d || !d.pending) return;
      d.raf = 0;
      const p = d.pending;
      d.pending = null;
      I.invoke("drag_atoll", {
        cursorX: p.x,
        cursorY: p.y,
        curEdge: d.edge,
      })
        .then((r) => {
          if (!r || !r.edge) return;
          d.anchor = r.anchor;
          if (r.edge !== d.edge) {
            d.edge = r.edge;
            f.applyEdge(d.edge, "drag", { edge: d.edge, anchor: r.anchor });
          }
        })
        .catch(() => {});
    });
  });

  bar.addEventListener("pointerup", endDrag);
  bar.addEventListener("pointercancel", endDrag);
  bar.addEventListener("lostpointercapture", endDrag);
})(window.Atoll);
