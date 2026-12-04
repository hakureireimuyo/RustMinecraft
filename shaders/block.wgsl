// 方块渲染着色器（占位，第 3 步开始填充）
//
// 计划结构：
//
//   struct Camera {
//       view_proj: mat4x4<f32>,
//       camera_pos: vec3<f32>,
//       _pad: f32,
//   };
//   @group(0) @binding(0) var<uniform> camera: Camera;
//   @group(1) @binding(0) var atlas: texture_2d<f32>;
//   @group(1) @binding(1) var atlas_sampler: sampler;
//
//   struct VsIn {
//       @location(0) position: vec3<f32>,
//       @location(1) normal:   vec3<f32>,   // 或打包成 u32 节省带宽
//       @location(2) uv:       vec2<f32>,
//       @location(3) ao:       f32,
//   };
//
//   struct VsOut {
//       @builtin(position) clip_pos: vec4<f32>,
//       @location(0) normal: vec3<f32>,
//       @location(1) uv:     vec2<f32>,
//       @location(2) ao:     f32,
//   };
//
// 注意点：
// - `clip_pos.z` 落在 [0, 1]（不是 GL 的 [-1, 1]）
// - 三角形正面判定与 pipeline 的 front_face 必须一致（CCW + cull back）
