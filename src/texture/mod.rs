//! 纹理与图集（atlas）。
//!
//! 为什么要图集：MC 里每个面都是一张小图。如果每种方块一张贴图 = 大量 bind group 切换 + draw call，
//! 所以把几百张小图拼成一张大图，所有方块共用一次绘制。
//!
//! 概念清单：
//! - `TextureFormat`（sRGB 与否直接影响颜色是否正确）、`TextureView`、`Sampler`
//! - `SamplerDescriptor`：`mag_filter/min_filter`（Nearest = 像素风）、`address_mode`
//! - mipmap：远处不闪烁，但要防「图集相邻块渗色」→ 通常配合 padding 或手动 mip
//! - UV 计算：格子在图集中的偏移与半像素内缩（避免采样到邻居）
//! - sRGB 与线性空间的转换（颜色算错了 90% 是这里）
//!
//! TODO(第 6 步)：`TextureAtlas::load(device, queue, path)` + `uv_of(block, face)`。

pub struct TextureAtlas {
    // texture, view, sampler, 以及每格在 atlas 中的归一化坐标
}
