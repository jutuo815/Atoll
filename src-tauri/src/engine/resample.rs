// 高质量等比缩图（Lanczos3，预乘 alpha）
//
// 之前 tray.rs / shot.rs 用的是最近邻抽点，托盘 16~32px 和截图缩略图都会锯齿发糊。
// 这里给一份零依赖的纯 Rust 实现：先横向再纵向两趟可分离卷积，缩放时按比例放大
// 核半径（下采样抗锯齿）。颜色按预乘 alpha 计算，避免透明边缘出现黑边。

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        let px = std::f64::consts::PI * x;
        px.sin() / px
    }
}

/// Lanczos3 核（a = 3）
fn lanczos3(x: f64) -> f64 {
    let x = x.abs();
    if x >= 3.0 {
        0.0
    } else {
        sinc(x) * sinc(x / 3.0)
    }
}

/// 计算一趟一维重采样的「目的像素 → 源像素权重表」
fn contrib(src_len: usize, dst_len: usize) -> Vec<Vec<(usize, f64)>> {
    let scale = src_len as f64 / dst_len.max(1) as f64;
    // 下采样（scale > 1）时把核放宽到 scale 倍，等价于带抗锯齿的低通
    let support = 3.0 * scale.max(1.0);
    let mut out = Vec::with_capacity(dst_len);
    for i in 0..dst_len {
        let center = (i as f64 + 0.5) * scale - 0.5;
        let left = (center - support).floor().max(0.0) as usize;
        let right = (center + support).ceil().min(src_len as f64 - 1.0) as isize;
        let mut w: Vec<(usize, f64)> = Vec::new();
        let mut sum = 0.0;
        if right >= left as isize {
            for s in left..=(right as usize) {
                let weight = lanczos3((s as f64 - center) / scale.max(1.0));
                if weight.abs() > 1e-9 {
                    w.push((s, weight));
                    sum += weight;
                }
            }
        }
        if sum.abs() < 1e-9 {
            // 极端情况下退化成最近邻，保证不出现全黑像素
            let s = center.round().clamp(0.0, src_len as f64 - 1.0) as usize;
            w.clear();
            w.push((s, 1.0));
            sum = 1.0;
        }
        for (_, weight) in w.iter_mut() {
            *weight /= sum;
        }
        out.push(w);
    }
    out
}

/// RGBA8 → RGBA8 的 Lanczos3 缩放。`src` 长度必须是 `sw*sh*4`。
pub fn resize_rgba(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let (sw, sh, dw, dh) = (sw as usize, sh as usize, dw.max(1) as usize, dh.max(1) as usize);
    if sw == 0 || sh == 0 || src.len() < sw * sh * 4 {
        return vec![0; dw * dh * 4];
    }
    if sw == dw && sh == dh {
        return src[..sw * sh * 4].to_vec();
    }

    // 预乘 alpha 的浮点源
    let mut pre = vec![0f32; sw * sh * 4];
    for i in 0..sw * sh {
        let a = src[i * 4 + 3] as f32 / 255.0;
        pre[i * 4] = src[i * 4] as f32 * a;
        pre[i * 4 + 1] = src[i * 4 + 1] as f32 * a;
        pre[i * 4 + 2] = src[i * 4 + 2] as f32 * a;
        pre[i * 4 + 3] = src[i * 4 + 3] as f32;
    }

    // 横向：sw x sh → dw x sh
    let hw = contrib(sw, dw);
    let mut mid = vec![0f32; dw * sh * 4];
    for y in 0..sh {
        for (x, list) in hw.iter().enumerate() {
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;
            for &(sx, weight) in list {
                let si = (y * sw + sx) * 4;
                let w = weight as f32;
                r += pre[si] * w;
                g += pre[si + 1] * w;
                b += pre[si + 2] * w;
                a += pre[si + 3] * w;
            }
            let di = (y * dw + x) * 4;
            mid[di] = r;
            mid[di + 1] = g;
            mid[di + 2] = b;
            mid[di + 3] = a;
        }
    }

    // 纵向：dw x sh → dw x dh
    let vw = contrib(sh, dh);
    let mut out = vec![0u8; dw * dh * 4];
    for (y, list) in vw.iter().enumerate() {
        for x in 0..dw {
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;
            for &(sy, weight) in list {
                let si = (sy * dw + x) * 4;
                let w = weight as f32;
                r += mid[si] * w;
                g += mid[si + 1] * w;
                b += mid[si + 2] * w;
                a += mid[si + 3] * w;
            }
            let a255 = a.clamp(0.0, 255.0);
            let di = (y * dw + x) * 4;
            if a255 > 0.5 {
                // 反预乘
                let inv = 255.0 / a255;
                out[di] = (r * inv).clamp(0.0, 255.0).round() as u8;
                out[di + 1] = (g * inv).clamp(0.0, 255.0).round() as u8;
                out[di + 2] = (b * inv).clamp(0.0, 255.0).round() as u8;
                out[di + 3] = a255.round() as u8;
            } else {
                out[di] = 0;
                out[di + 1] = 0;
                out[di + 2] = 0;
                out[di + 3] = 0;
            }
        }
    }
    out
}

/// 等比缩到最长边不超过 `max_side`
/// 等比缩到 max_side 以内（截图缩略图 / 托盘用；当前主流程直接用 resize_rgba，这里保留给后续复用）
#[allow(dead_code)]
pub fn fit_within(src: &[u8], sw: u32, sh: u32, max_side: u32) -> (Vec<u8>, u32, u32) {
    let m = sw.max(sh).max(1);
    if m <= max_side {
        return (src.to_vec(), sw, sh);
    }
    let dw = ((sw as f64 * max_side as f64 / m as f64).round() as u32).max(1);
    let dh = ((sh as f64 * max_side as f64 / m as f64).round() as u32).max(1);
    (resize_rgba(src, sw, sh, dw, dh), dw, dh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_color_survives_downscale() {
        let mut src = Vec::new();
        for _ in 0..64 * 64 {
            src.extend_from_slice(&[10, 200, 30, 255]);
        }
        let out = resize_rgba(&src, 64, 64, 16, 16);
        assert_eq!(out.len(), 16 * 16 * 4);
        for px in out.chunks_exact(4) {
            assert!((px[0] as i32 - 10).abs() <= 1);
            assert!((px[1] as i32 - 200).abs() <= 1);
            assert!((px[2] as i32 - 30).abs() <= 1);
            assert_eq!(px[3], 255);
        }
    }

    #[test]
    fn transparent_edges_stay_clean() {
        // 左半透明、右半不透明红，缩放后透明区域 RGB 应该是 0（不预乘会渗成黑/红）
        let mut src = Vec::new();
        for _y in 0..32 {
            for x in 0..32 {
                if x < 16 {
                    src.extend_from_slice(&[0, 0, 0, 0]);
                } else {
                    src.extend_from_slice(&[255, 0, 0, 255]);
                }
            }
        }
        let out = resize_rgba(&src, 32, 32, 8, 8);
        let first = &out[0..4];
        assert_eq!(first[3], 0);
        assert_eq!(first[0], 0);
        let last = &out[(7 * 4)..(7 * 4 + 4)];
        assert_eq!(last[3], 255);
        assert!(last[0] > 240);
    }

    #[test]
    fn no_upscale_when_fitting() {
        let src = vec![1u8; 8 * 8 * 4];
        let (out, w, h) = fit_within(&src, 8, 8, 32);
        assert_eq!((w, h), (8, 8));
        assert_eq!(out.len(), src.len());
    }
}