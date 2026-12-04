//! Buffer 封装与顶点数据布局。
//!
//! 概念清单：
//! - `BufferUsages`：VERTEX / INDEX / UNIFORM / COPY_DST …，用错了校验层会直接报错
//! - `MappedAtCreation`：最省事的初始化方式（写完 unmap）
//! - **对齐陷阱**：
//!     * uniform buffer 的绑定偏移需 256 字节对齐（`min_uniform_buffer_offset_alignment`）
//!     * WGSL 里 `vec3<f32>` 对齐是 16 字节，Rust 侧 `[f32;3]` 是 12 字节 → 要么补 padding，要么用 vec4
//! - 顶点格式 `VertexBufferLayout` 必须和 WGSL 的 `@location(n)` 严格对应
//! - 索引类型：区块网格会超过 u16 上限（65535），要么分片，要么用 u32
//!
//! TODO(第 3 步)：定义 `Vertex { position: [f32;3], ... }` + `Vertex::layout()`。
