//! 方块定义与属性表。
//!
//! 概念清单：
//! - `BlockId(u16)` newtype：区分「方块 ID」与「随机 u16」；高 4 位可留给「朝向/变体」
//! - 属性用静态表（`&'static [BlockInfo]`）而不是每方块一个 enum 分支 —— 查表 O(1) 且缓存友好
//! - 关键属性：
//!     * `is_solid`    : 会不会挡住邻居的面（面剔除靠它）
//!     * `is_opaque`   : 是否完全不透光（决定 AO / 光照传播）
//!     * `is_air`      : 空气特判
//!     * `texture`     : 每个面（+X/-X/+Y/-Y/+Z/-Z）在图集中的格子
//! - 常见优化：`Option<NonZeroU16>` 表示空气（0 值优化）
//!
//! TODO(第 7 步)：`BlockId::AIR`、`BlockId::GRASS`…+ `info(id) -> &'static BlockInfo`。

pub type BlockId = u16;
