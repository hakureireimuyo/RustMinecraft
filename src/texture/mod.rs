//! 纹理系统 —— 对外门面。
//!
//! # 分层
//!
//! ```text
//! source.rs  : 磁盘 → Vec<RgbaImage>       （纯 CPU：读图、缩放、纯色回退）
//! mipmap.rs  : 单张图 → mip 链            （纯 CPU：盒式滤波逐级减半）
//! gpu.rs     : Vec<RgbaImage> → 纹理数组   （wgpu：上传、采样器、视图）
//! mod.rs     : 组装 + 文档
//! ```
//!
//! 这样拆的好处：`source` / `mipmap` 都是纯函数，可以直接写单元测试；
//! GPU 相关的代码只集中在 `gpu.rs`，换渲染后端时不用动前两层。
//!
//! # 为什么用纹理数组（texture_2d_array）
//!
//! 见 `gpu.rs` 顶部表格：图集 + mipmap 会渗色，纹理数组不会。
//! 代价是 mesher 需要给每个顶点一个 `layer` 索引（也就是方块面的贴图编号）。
//!
//! # 使用方式
//!
//! ```ignore
//! let textures = BlockTextures::load(&device, &queue);
//! // 绑定到 group 1：binding 0 = 纹理视图，binding 1 = 采样器
//! ```

pub mod gpu;
pub mod mipmap;
pub mod source;

use image::RgbaImage;

/// 组装好的方块纹理，渲染层只需要它的 `view` 和 `sampler`。
pub struct BlockTextures {
    pub texture: gpu::AtlasTexture,
}

impl BlockTextures {
    /// `tiles` 是已经处理好的方块贴图（见 `source::load_tiles`）。
    /// 拆开两个步骤是为了让调用方能在「创建窗口之前」先把 CPU 密集的
    /// 读图/缩放做完，避免窗口已经出现却还是白屏。
    pub fn load(device: &wgpu::Device, queue: &wgpu::Queue, tiles: Vec<RgbaImage>) -> Self {
        let texture = gpu::upload(device, queue, &tiles);
        Self { texture }
    }

    pub fn layers(&self) -> u32 {
        self.texture.layers
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.texture.view
    }

    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.texture.sampler
    }
}
