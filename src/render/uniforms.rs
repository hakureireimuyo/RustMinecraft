//! uniform 数据的 Rust 侧布局 —— 必须和 WGSL 结构体「逐字节」一致。
//!
//! WGSL 的对齐规则（`uniform` 地址空间）：
//! - `f32`         → align 4
//! - `vec3<f32>`   → align 16（**最大的坑**：3 个 float 却占 16 字节）
//! - `vec4<f32>`   → align 16, size 16
//! - `mat4x4<f32>` → 4 个 `vec4`，align 16, size 64
//!
//! 相机、天空、昼夜与太阳投影共用每帧 uniform。

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Globals {
    /// 投影 × 视图（每帧变）
    pub view_proj: [[f32; 4]; 4],
    /// xyz = 相机相对整数锚点的位置，w = 远裁剪距离。
    pub camera_pos_far: [f32; 4],
    /// xyz = 相机世界整数锚点，w = 谷雾基准海拔。
    pub camera_anchor: [i32; 4],
    /// F4 快照源相机相对当前渲染锚点的位置；w=1 时固定该相机的背面判定，实时帧为 0。
    pub snapshot_face_camera: [f32; 4],
    /// x = 谷雾强度，y = 远景地平线遮盖强度，z = 阴天程度，w 保留。
    pub weather: [f32; 4],
    /// 低、中、高方块云层：xyz = 基准海拔、覆盖率、高度跨度（方块），w 保留给各层风格。
    pub cloud_layers: [[f32; 4]; 3],
    /// xyz = 局地水汽、对流潜势、碎云倾向；w = 本帧天空盒是否绘制二维云层远景。
    pub cloud_environment: [f32; 4],
    /// 低分辨率世界空间云影：xy = 缓存中心（相对锚点），z = 1 / 直径，w = 是否有效。
    pub cloud_shadow: [f32; 4],
    /// xyz = 天空环境光颜色，w = 地面反弹光强度 0..1。
    pub sky_light: [f32; 4],
    /// xyz = 直射光颜色，w = 直射光强度（太阳在地平线下为 0）。
    pub sun_light: [f32; 4],
    /// 天空渐变的地平线颜色（线性空间）。
    pub horizon_color: [f32; 4],
    /// 天空渐变的天顶颜色（线性空间）。
    pub zenith_color: [f32; 4],
    /// 每级太阳光空间的视图投影矩阵。
    pub light_view_proj: [[[f32; 4]; 4]; super::shadow::CASCADES],
    /// xyz = 朝向太阳的单位向量，w = 是否启用阴影。
    pub sun: [f32; 4],
    /// 天空像素重建用的逆视图投影矩阵。
    pub inv_view_proj: [[f32; 4]; 4],
    /// viewport 宽高、天空动画时间、日照强度。
    pub sky_params: [f32; 4],
    /// x = 星空可见度，y = 霞光强度，z = 昼夜相位，w = 降雨强度。
    pub sky_phase: [f32; 4],
    /// xy = 远端淡出区间（方块），z = 每方块消光系数，w = 浓雾覆盖率。
    pub fog: [f32; 4],
    /// xyz = 三级级联的结束距离，w = 级联混合宽度（方块）。
    pub shadow_splits: [f32; 4],
    /// x 为视差，y 为 PBR 表面效果，z 为增强光影。
    pub material_flags: [u32; 4],
    /// x = 地形种子，用于宏观材质的确定性相位。
    pub terrain_seed: [u32; 4],
    /// xyz = 三级阴影深度图的深度跨度（方块），用于世界尺度深度偏移。
    pub shadow_depth: [f32; 4],
    /// xyz = 三级阴影贴图单个纹素的世界宽度（方块）。
    pub shadow_texel: [f32; 4],
}

impl Globals {
    pub const SIZE: u64 = std::mem::size_of::<Globals>() as u64;
}
