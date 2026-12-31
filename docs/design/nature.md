# 自然基底与动态环境的使用方

**现行设计** · [文档导航](../README.md) · 相关：[架构](../architecture.md) · [地形](terrain.md) · [天空与云](sky.md) · [观测台](../../factory/nature/README.md)

## 核心协议

[自然基底模块](../../crates/nature-core/README.md)统一提供静态环境与随时间变化的天气。地貌分布以静态结果为输入，天气在已知地点和时刻上计算。

| 使用方 | 从哪里取值 | 怎样检查 |
| --- | --- | --- |
| [群系与地表](biomes.md) | [静态采样与群系权重](../../crates/nature-core/README.md#群系权重) | 对照同一坐标的构造、土壤含水、主导群系和最终高程 |
| [游戏环境](../../crates/terrain/src/terrain.rs) | [地点与动态环境](../../crates/nature-core/src/dynamic.rs) | 固定地点改变时刻，分别核对地面气温、降水与云层潜势 |
| [天空与云](sky.md) | [渲染端天气映射](../../src/render/sky.rs) | 固定时刻和地点，检查天气输入怎样作用于天空、雾和能见距离 |
| [自然工位](../../factory/nature/README.md) | [观测域](../../crates/nature-core/src/domain.rs) | 切换静态、动态与地表视图，在同一窗口内查看基线和试调差值 |

## 从现象定位

如果火山太常见，先核对火山省覆盖，再看区内独立山体的数量。两者的判据见[生成概率讨论](../../crates/terrain/docs/distribution.md)。如果只有画面中的山体随天气消失，先检查大气透视和[远景覆盖](lod.md)。
