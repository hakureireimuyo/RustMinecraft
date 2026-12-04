//! 玩家：位置、朝向、运动与碰撞。
//!
//! 概念清单：
//! - 玩家是一个 **AABB**（宽 0.6、高 1.8、眼高 1.62），不是点
//! - 碰撞检测：逐轴分离（先 X，再 Y，再 Z）比一次性解算简单且稳定；
//!   或者 swept-AABB（把移动拆成子步，防止高速穿墙）
//! - 重力 + 着地判定（`on_ground`）；飞行模式（创造）直接去掉重力
//! - 视角：`yaw/pitch` → 前向量；移动方向要与水平面投影后的前向量一致（否则上坡会加速）
//! - 掉出世界 / 进入未加载区块的处理
//!
//! TODO(第 9 步)：`Player::update(dt, input, world)`、`aabb()`、`eye_position()`。

pub struct Player {
    // position: glam::Vec3, velocity: Vec3, yaw: f32, pitch: f32, on_ground: bool,
}
