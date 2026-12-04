//! 管线创建辅助。
//!
//! 概念清单：
//! - `ShaderModule` ← `include_wgsl!` / `include_str!`（后者在运行时解析，错误更易读）
//! - `PipelineLayout` + `BindGroupLayout`：shader 能看到什么资源，由这里说了算
//! - `VertexState` / `FragmentState`：entry point 名必须和 .wgsl 里一致，否则运行时报错
//! - `PrimitiveState`：topology（triangle-list）、front_face（Ccw/Cw）、cull_mode
//! - `DepthStencilState`：depth_write_enabled + compare（Less / LessEqual）
//!
//! TODO(第 3 步)：`create_block_pipeline(...)`。
