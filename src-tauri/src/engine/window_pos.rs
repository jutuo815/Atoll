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

/// 给定窗口左上角，反推沿停靠边的归一化中心锚点（0~1）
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

/// 拖拽中的窗口左上角：夹在工作区内（松手前也绝不丢出屏幕）
pub fn clamp_origin(x: f64, y: f64, win_w: f64, win_h: f64, work: &Work) -> (f64, f64) {
    let nx = x.clamp(work.x, (work.x + work.w - win_w).max(work.x));
    let ny = y.clamp(work.y, (work.y + work.h - win_h).max(work.y));
    (nx, ny)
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
    fn drag_clamp_keeps_window_inside_work_area() {
        let w = work();
        assert_eq!(clamp_origin(-200.0, -50.0, 400.0, 60.0, &w), (0.0, 0.0));
        assert_eq!(clamp_origin(5000.0, 5000.0, 400.0, 60.0, &w), (1520.0, 980.0));
        assert_eq!(clamp_origin(300.0, 200.0, 400.0, 60.0, &w), (300.0, 200.0));
    }
}