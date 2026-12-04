//! GPU 侧网格：一对 vertex/index buffer + 绘制范围。
//!
//! 设计要点：
//! - 一个区块 = 一个 `GpuMesh`（或按材质分几个），逐区块 draw call
//! - 后续进阶：把多个区块的几何合并进一个大 buffer，用「base_vertex + draw(offset…)」减少绑定次数
//! - 实例化渲染（第 5 步）会引入 per-instance 数据，走单独的 vertex buffer + step_mode = Instance
//!
//! TODO(第 3 步)：`GpuMesh { vertex_buffer, index_buffer, index_count }` + `draw(&self, pass)`。
