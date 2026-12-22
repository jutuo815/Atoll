// 停靠布局的纯计算（不碰系统 API，可单测）
//
// 岛只有三种停靠形态：top（顶边横条）/ left（左边竖条）/ right（右边竖条）。
// 位置用「归一化锚点 anchor」表达窗口中心沿停靠边的位置（0.0 ~ 1.0），
// 所以换分辨率、换缩放、多屏都不会跑偏。

use serde::Serialize;

pub const HYSTERESIS: f64 = 48.0; // 拖拽切边迟滞（逻辑像素）：角部不抖

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Work {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// 按停靠边 + 锚点算窗口左上角（逻辑像素）。窗口完整落在工作区内（不压任务栏）。
pub fn dock_position(win_w: f64, win_h: f64, edge: &str, anchor: f64, work: &Work) -> (f64, f64) {
    let a = if anchor.is_finite() { anchor.clamp(0.0, 1.0) } else { 0.5 };
    let clamp = |v: f64, lo: f64, hi: f64| v.clamp(lo, hi.max(lo));
    match edge {
        "left" => (
            work.x,
            clamp(work.y + a * work.h - win_h / 2.0, work.y, work.y + work.h - win_h),
        ),
        "right" => (
            work.x + work.w - win_w,
            clamp(work.y + a * work.h - win_h / 2.0, work.y, work.y + work.h - win_h),
        ),
        _ => (
            clamp(work.x + a * work.w - win_w / 2.0, work.x, work.x + work.w - win_w),
            work.y,
        ),
    }
}

fn dist_to_edge(edge: &str, cx: f64, cy: f64, work: &Work) -> f64 {
    match edge {
        "left" => (cx - work.x).abs(),
        "right" => (work.x + work.w - cx).abs(),
        _ => (cy - work.y).abs(),
    }
}

/// 光标在 (cx, cy) 时最近的可停靠边；带 48px 迟滞：当前边还在「最近边 + 48px」之内就不切，
/// 防止在屏幕角落两个方向距离接近时来回抖。
pub fn pick_edge(cx: f64, cy: f64, work: &Work, current: Option<&str>) -> String {
    let mut best = "top";
    let mut best_d = dist_to_edge("top", cx, cy, work);
    for e in ["left", "right"] {
        let d = dist_to_edge(e, cx, cy, work);
        if d < best_d {
            best = e;
            best_d = d;
        }
    }
    if let Some(cur) = current {
        let cur = crate::engine::config::normalize_edge(cur);
        let d_cur = dist_to_edge(&cur, cx, cy, work);
        if d_cur <= best_d + HYSTERESIS {
            return cur;
        }
    }
    best.to_string()
}

/// 给定窗口左上角，反推沿停靠边的归一化中心锚点（0~1）；现主流程由 rail_position 直接从光标算，这里留给单测。
#[cfg(test)]
pub fn anchor_for(edge: &str, origin: (f64, f64), win_w: f64, win_h: f64, work: &Work) -> f64 {
    let raw = match edge {
        "left" | "right" => ((origin.1 + win_h / 2.0) - work.y) / work.h.max(1.0),
        _ => ((origin.0 + win_w / 2.0) - work.x) / work.w.max(1.0),
    };
    if raw.is_finite() {
        raw.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// 滑轨式贴边拖拽的一步：不管光标在屏幕哪里，窗口永远贴着 top / left / right 某一条边。
/// 光标在停靠边方向上的位置直接当窗口中心（归一化 anchor），再经 dock_position 夹回工作区。
/// 返回 (edge, anchor, (x, y))。
pub fn rail_position(
    win_w: f64,
    win_h: f64,
    cursor_x: f64,
    cursor_y: f64,
    work: &Work,
    current: Option<&str>,
) -> (String, f64, (f64, f64)) {
    let edge = pick_edge(cursor_x, cursor_y, work, current);
    let anchor = match edge.as_str() {
        "left" | "right" => {
            let raw = (cursor_y - work.y) / work.h.max(1.0);
            if raw.is_finite() { raw.clamp(0.0, 1.0) } else { 0.5 }
        }
        _ => {
            let raw = (cursor_x - work.x) / work.w.max(1.0);
            if raw.is_finite() { raw.clamp(0.0, 1.0) } else { 0.5 }
        }
    };
    let pos = dock_position(win_w, win_h, &edge, anchor, work);
    (edge, anchor, pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> Work {
        Work {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1040.0,
        }
    }

    #[test]
    fn top_center_and_clamp() {
        let w = work();
        assert_eq!(dock_position(400.0, 60.0, "top", 0.5, &w), (760.0, 0.0));
        // 锚点 0 → 贴左边；锚点 1 → 贴右边，不超出工作区
        assert_eq!(dock_position(400.0, 60.0, "top", 0.0, &w), (0.0, 0.0));
        assert_eq!(dock_position(400.0, 60.0, "top", 1.0, &w), (1520.0, 0.0));
    }

    #[test]
    fn left_and_right_edges_are_flush() {
        let w = work();
        assert_eq!(dock_position(64.0, 320.0, "left", 0.5, &w), (0.0, 360.0));
        assert_eq!(dock_position(64.0, 320.0, "right", 0.5, &w), (1856.0, 360.0));
        // 锚点 0/1 时上下夹住，不会跑出工作区
        assert_eq!(dock_position(64.0, 320.0, "left", 0.0, &w), (0.0, 0.0));
        assert_eq!(dock_position(64.0, 320.0, "left", 1.0, &w), (0.0, 720.0));
    }

    #[test]
    fn work_area_offset_is_respected() {
        // 任务栏在左侧/副屏偏移时，工作区原点是 (100, 40)
        let w = Work {
            x: 100.0,
            y: 40.0,
            w: 1000.0,
            h: 800.0,
        };
        assert_eq!(dock_position(200.0, 50.0, "top", 0.5, &w), (500.0, 40.0));
        assert_eq!(dock_position(64.0, 200.0, "left", 0.5, &w), (100.0, 340.0));
        assert_eq!(dock_position(64.0, 200.0, "right", 0.5, &w), (1036.0, 340.0));
    }

    #[test]
    fn hysteresis_keeps_current_edge_near_corners() {
        let w = work();
        // 光标在左上角：到顶 20px、到左 10px → 最近是左，但当前是 top 且 20 ≤ 10+48 → 保持 top
        assert_eq!(pick_edge(10.0, 20.0, &w, Some("top")), "top");
        // 光标贴着左边往下走远了 → 切 left
        assert_eq!(pick_edge(5.0, 300.0, &w, Some("top")), "left");
        // 光标跑到右边 → right
        assert_eq!(pick_edge(1910.0, 500.0, &w, Some("left")), "right");
        // 没有当前边（刚开始拖）→ 直接取最近
        assert_eq!(pick_edge(1910.0, 500.0, &w, None), "right");
        assert_eq!(pick_edge(960.0, 3.0, &w, None), "top");
    }

    #[test]
    fn anchor_is_derived_from_center() {
        let w = work();
        // 窗口左上角 (760, 0)，宽 400 → 中心 x=960 → 0.5
        assert!((anchor_for("top", (760.0, 0.0), 400.0, 60.0, &w) - 0.5).abs() < 1e-9);
        // 竖排：窗口左上角 (0, 360)，高 320 → 中心 y=520 → 0.5
        assert!((anchor_for("left", (0.0, 360.0), 64.0, 320.0, &w) - 0.5).abs() < 1e-9);
        // 拖到左上角 → 锚点 0
        assert_eq!(anchor_for("top", (-300.0, 0.0), 400.0, 60.0, &w), 0.0);
    }

    #[test]
    fn rail_drag_never_leaves_window_floating() {
        let w = work();
        // 路径：顶边 → 屏幕中心 → 左边 → 右边 → 顶边。每一帧都必须至少一条边贴住工作区
        let path = [
            (960.0, 6.0, Some("top")),
            (960.0, 500.0, Some("top")), // 屏幕中心：迟滞保持顶边
            (120.0, 300.0, Some("top")), // 靠近左边 → 切 left
            (4.0, 700.0, Some("left")),
            (1900.0, 500.0, Some("left")), // 跨到右边 → right
            (1916.0, 80.0, Some("right")),
            (960.0, 2.0, Some("right")), // 回到顶边 → top
        ];
        let (ww, wh) = (400.0, 60.0);
        for (cx, cy, cur) in path {
            let (edge, anchor, (x, y)) = rail_position(ww, wh, cx, cy, &w, cur);
            let on_edge = (x - w.x).abs() < 1e-6
                || ((x + ww) - (w.x + w.w)).abs() < 1e-6
                || (y - w.y).abs() < 1e-6;
            assert!(on_edge, "cursor=({cx},{cy}) edge={edge} anchor={anchor} origin=({x},{y}) 悬空了");
            // 始终完整在工作区内
            assert!(x >= w.x - 1e-6 && x + ww <= w.x + w.w + 1e-6);
            assert!(y >= w.y - 1e-6 && y + wh <= w.y + w.h + 1e-6);
            match edge.as_str() {
                "top" => assert_eq!(y, w.y),
                "left" => assert_eq!(x, w.x),
                "right" => assert_eq!(x + ww, w.x + w.w),
                _ => unreachable!(),
            }
        }
        // 顶边左右滑动：y 永远锁死，x 随光标
        let (e1, _, (x1, y1)) = rail_position(400.0, 60.0, 400.0, 20.0, &w, Some("top"));
        assert_eq!(e1, "top");
        assert_eq!(y1, 0.0);
        assert!((x1 - 200.0).abs() < 1e-6);
        // 切到左边后垂直滑动：x 永远锁死
        let (e2, _, (x2, y2)) = rail_position(60.0, 300.0, 3.0, 520.0, &w, Some("top"));
        assert_eq!(e2, "left");
        assert_eq!(x2, 0.0);
        assert!((y2 - 370.0).abs() < 1e-6);
        // 右边：x + w == work.x + work.w
        let (e3, _, (x3, _)) = rail_position(60.0, 300.0, 1918.0, 520.0, &w, Some("top"));
        assert_eq!(e3, "right");
        assert_eq!(x3 + 60.0, w.w);
    }
}