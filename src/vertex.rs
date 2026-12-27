//! 压缩顶点格式：世界层（mesher）生成的几何与渲染层上传的字节完全一致。
//!
//! 这个模块**不依赖 wgpu**，所以 `world` 可以在纯 CPU 环境里生成顶点，
//! 只需要 GPU 描述时再由 [`crate::gpu::buffer::vertex_layout`] 翻译一次。
//!
//! # 为什么能压这么狠
//!
//! 原来的顶点是「什么方便存什么」：
//!
//! ```text
//! position: 3 × f32 = 12 B   ← 特殊模型还带格内偏移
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
//! packed: Uint32   = 4 B   bit0-2 面序号 / bit3-5 AO 档 / bit8-23 方块 ID / bit24-31 面积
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
//! 格内偏移单独编码，保持局部精度。

use bytemuck::{Pod, Zeroable};

/// 压缩后的顶点：12 字节。
///
/// `#[repr(C)]` + `Pod` 是硬性要求：GPU 按连续字节解释内存。
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    /// 局部坐标（方块单位），第 4 个分量为树冠覆盖率或带高位标识的网格角点索引
    pub pos: [u16; 4],
    /// 打包字段：
    /// - bit 0..3   : 面序号 0..5（+X,-X,+Y,-Y,+Z,-Z）
    /// - bit 3..6   : AO 档位 0..4
    /// - bit 8..24  : 方块 ID，网格顶点为完整状态编号
    /// - bit 24..32 : 四边形面积或网格角点索引高位
    pub packed: u32,
}

impl Vertex {
    /// UV corners already identify their material, leaving all 16 ID bits for placement.
    pub fn model_corner(local: [u16; 3], state: crate::world::block::StateId, index: u32) -> Self {
        debug_assert!(index < (1 << 22));
        let mut vertex = Self::new(local, 0, 0, state.slot() as u16, (index >> 14) as u8);
        vertex.pos[3] = 0xc000 | (index as u16 & 0x3fff);
        vertex
    }

    pub fn is_model_corner(&self) -> bool {
        self.pos[3] & 0xc000 == 0xc000
    }

    /// 打包容器的偏移量
    pub const FACE_SHIFT: u32 = 0;
    pub const AO_SHIFT: u32 = 3;
    pub const BLOCK_SHIFT: u32 = 8;
    pub const AREA_SHIFT: u32 = 24;

    pub fn new(local: [u16; 3], face: u32, ao_level: u8, block: u16, area: u8) -> Self {
        let packed = ((face & 0x7) << Self::FACE_SHIFT)
            | (((ao_level as u32) & 0x7) << Self::AO_SHIFT)
            | ((block as u32) << Self::BLOCK_SHIFT)
            | (((area as u32) & 0xFF) << Self::AREA_SHIFT);

        Self {
            pos: [local[0], local[1], local[2], 0],
            packed,
        }
    }
}

#[test]
fn mesh_corner_indices_preserve_material_and_placement() {
    assert_eq!(size_of::<Vertex>(), 12);
    for index in [0, 0x3fff, 0x4000, 0x3fffff] {
        for state in crate::world::block::StateId::all() {
            let v = Vertex::model_corner([3, 1, 7], state, index);
            assert!(v.is_model_corner());
            assert_eq!((v.packed >> 24) << 14 | u32::from(v.pos[3] & 0x3fff), index);
            assert_eq!((v.packed >> 8) as u16, state.slot() as u16);
        }
    }
}
