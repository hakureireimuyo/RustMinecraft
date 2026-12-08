//! 顶点数据的 **定点压缩**（44 字节 → 12 字节）。
//!
//! # 为什么能压这么狠
//!
//! 原来的顶点是「什么方便存什么」：
//!
//! ```text
//! position: 3 × f32 = 12 B   ← 但坐标永远是整数！
//! normal:   3 × f32 = 12 B   ← 但只有 6 种取值
//! uv:       2 × f32 =  8 B   ← 但完全由 (面朝向, 世界坐标) 推出来
//! ao:       1 × f32 =  4 B   ← 但只有 4 档
//! layer:    1 × u32 =  4 B   ← 实际只需要 8 位
//! tint:     4 × u8  =  4 B   ← 调试用
//! ```
//!
//! 方块世界的顶点属性全都有**很窄的取值域**，所以可以压成这样：
//!
//! ```text
//! pos:    Uint16x4 = 8 B   簇内局部坐标（0..64, 0..512, 0..64）
//! packed: Uint32   = 4 B   bit0-2 面序号 / bit3-5 AO 档 / bit8-15 贴图层 / bit16-23 面积
//! ```
//!
//! 12 字节，是原来的 **1/3.7**。
//!
//! # 代价：坐标变成「局部」的
//!
//! 顶点里不再有世界坐标，只有相对**聚簇原点**的偏移。原点通过每条聚簇一个小
//! uniform 传给 shader（`@group(2)`），着色器里 `world = local + origin`。
//!
//! 这顺带解决了一个老问题：当世界坐标涨到几十万时，f32 精度会崩（顶点抖动）。
//! 现在顶点永远是 0..64 的小整数，精度恒定。

use bytemuck::{Pod, Zeroable};

/// 压缩后的顶点：12 字节。
///
/// `#[repr(C)]` + `Pod` 是硬性要求：GPU 按连续字节解释内存。
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    /// 簇内局部坐标（方块单位），第 4 个分量未使用（对齐用）
    pub pos: [u16; 4],
    /// 打包字段：
    /// - bit 0..3   : 面序号 0..5（+X,-X,+Y,-Y,+Z,-Z）
    /// - bit 3..6   : AO 档位 0..4
    /// - bit 8..16  : 贴图层
    /// - bit 16..24 : 四边形面积（调试模式用）
    pub packed: u32,
}

impl Vertex {
    /// 打包容器的偏移量
    pub const FACE_SHIFT: u32 = 0;
    pub const AO_SHIFT: u32 = 3;
    pub const LAYER_SHIFT: u32 = 8;
    pub const AREA_SHIFT: u32 = 16;

    pub fn new(local: [u16; 3], face: u32, ao_level: u8, layer: u8, area: u8) -> Self {
        let packed = ((face & 0x7) << Self::FACE_SHIFT)
            | (((ao_level as u32) & 0x7) << Self::AO_SHIFT)
            | (((layer as u32) & 0xFF) << Self::LAYER_SHIFT)
            | (((area as u32) & 0xFF) << Self::AREA_SHIFT);

        Self {
            pos: [local[0], local[1], local[2], 0],
            packed,
        }
    }

    const ATTRS: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![0 => Uint16x4, 1 => Uint32];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            // 8 + 4 = 12 字节
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}
