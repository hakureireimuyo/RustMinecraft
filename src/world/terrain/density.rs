//! 地形曲线原语：把「气候 → 高度」的形状抽成表，求值留在手写代码里。
//!
//! 结构对齐 Minecraft 1.18+ 的 density function，但只保留用到的三种形状：
//!
//! | 本模块 | MC 里的等价物 | 用途 |
//! | --- | --- | --- |
//! | [`curve`] | `spline`（所有控制点导数为 0） | 一串控制点，段间 smoothstep |
//! | [`ramp`] | `lerp` + `spline`（嵌套样条展开） | 端点值由别的量算出来的缓动 |
//! | [`smoothstep`] | 两点、零导数样条 | 阈值过渡 |
//!
//! # 为什么不做成一棵可递归求值的算符树
//!
//! 试过：把整张地形写成 `Fn` 节点树，再编译成后序指令流（顺带消子表达式）。
//! 结果在「每列只求一个高度」的场景下比手写慢 1.7 倍 —— 每列几十条指令，
//! 指令流意味着每个中间值都要落栈再读回，调度和访存的开销远大于算式本身。
//! 而按下面的顺序手写，每个中间量正好算一次，既不重复也没有分派。
//!
//! 真正的复用要等到密度场按粗网格采样（阶段 2）：那时一个值会被上千个体素共享，
//! 采样次数被插值摊薄，树/指令流才划算。

/// 一列位置上的气候采样结果，是塑形阶段唯一的输入。
///
/// `ridges` 与 `valleys` 存原始噪声，取绝对值由塑形代码完成（MC 的 `abs` 节点）。
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Climate {
    pub continents: f32,
    pub erosion: f32,
    pub ridges: f32,
    pub valleys: f32,
    pub detail: f32,
}

/// 分段缓动曲线：控制点之间做 smoothstep，范围外取端点值。
///
/// 等价于 MC 样条里「所有控制点导数为 0」的特例。控制点必须按 `location` 升序排列。
pub(super) fn curve(points: &[(f32, f32)], t: f32) -> f32 {
    let first = points[0];
    if t <= first.0 {
        return first.1;
    }
    let last = points[points.len() - 1];
    if t >= last.0 {
        return last.1;
    }
    let index = points.partition_point(|point| point.0 <= t) - 1;
    let (low, high) = (points[index], points[index + 1]);
    ramp(t, low.0, high.0, low.1, high.1)
}

/// 端点值由别的量算出来时的缓动：`at_lo` 与 `at_hi` 之间按 smoothstep 过渡。
///
/// 这是 MC 嵌套样条展开后的样子：外层样条在 `lo..hi` 上缓动，
/// 两个控制点的值分别是「外层为 0」和「外层为 1」时的完整表达式。
pub(super) fn ramp(t: f32, lo: f32, hi: f32, at_lo: f32, at_hi: f32) -> f32 {
    at_lo + smoothstep(t, lo, hi) * (at_hi - at_lo)
}

/// `t` 在 `lo..hi` 之间做三次缓动，范围外取 0 / 1。
#[inline]
pub(super) fn smoothstep(t: f32, lo: f32, hi: f32) -> f32 {
    let x = ((t - lo) / (hi - lo)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothstep_matches_the_polynomial_it_replaces() {
        for step in -10..=20 {
            let t = step as f32 / 10.0;
            let clamped = t.clamp(0.0, 1.0);
            let expected = clamped * clamped * (3.0 - 2.0 * clamped);
            assert!((smoothstep(t, 0.0, 1.0) - expected).abs() < 1e-6, "t={t}");
        }
    }

    /// 两点零导数曲线就是 smoothstep，范围外取端点值。
    #[test]
    fn two_point_curve_is_a_clamped_smoothstep() {
        let points = [(-0.5, 0.0), (0.5, 1.0)];
        assert_eq!(curve(&points, -2.0), 0.0);
        assert_eq!(curve(&points, 2.0), 1.0);
        assert!((curve(&points, 0.0) - 0.5).abs() < 1e-6);
        assert!((curve(&points, 0.25) - smoothstep(0.25, -0.5, 0.5)).abs() < 1e-6);
    }

    /// 多段控制点：每段单独缓动，接缝处值命中控制点。
    #[test]
    fn multi_point_curve_hits_every_control_point() {
        let points = [(0.0, 3.0), (1.0, 0.0), (2.0, 5.0)];
        assert_eq!(curve(&points, 0.0), 3.0);
        assert_eq!(curve(&points, 1.0), 0.0);
        assert_eq!(curve(&points, 2.0), 5.0);
        // 第二段中间夹在 0 与 5 之间，且不会越过两端。
        let middle = curve(&points, 1.5);
        assert!((0.0..=5.0).contains(&middle), "{middle}");
        assert!((middle - 2.5).abs() < 1e-6, "{middle}");
    }

    /// `ramp` 的端点值是算出来的，所以同一段曲线会随端点值整体缩放。
    #[test]
    fn ramp_scales_with_computed_endpoints() {
        assert!((ramp(0.0, 0.0, 1.0, 0.0, 40.0) - 0.0).abs() < 1e-6);
        assert!((ramp(0.5, 0.0, 1.0, 0.0, 40.0) - 20.0).abs() < 1e-6);
        assert!((ramp(1.0, 0.0, 1.0, 0.0, 40.0) - 40.0).abs() < 1e-6);
        assert!((ramp(2.0, 0.0, 1.0, 0.0, 40.0) - 40.0).abs() < 1e-6);
        assert!((ramp(-1.0, 0.0, 1.0, 40.0, 60.0) - 40.0).abs() < 1e-6);
        assert!((ramp(0.5, 0.0, 1.0, 40.0, 60.0) - 50.0).abs() < 1e-6);
    }
}
