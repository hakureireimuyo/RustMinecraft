# mc-nature

**基础骨架** · [文档导航](../README.md) · [项目架构](../architecture.md) · [高倍观测台](../factory/README.md)

世界真实性的最底层纯计算骨架。它不依赖任何外部库，不触碰体素区块、文件系统、环境变量、窗口或 GPU，通过明确的数据结构协议向地形和天空渲染提供底层因果状态。需要时可按[依赖策略](../architecture.md#自研与第三方库的分工)引入纯计算库。

## 依赖位置与协议边界

```text
minecraft（游戏运行时）  /  mc-factory（高倍观测与局部试调台）
  ├──▶ mc-terrain（消费静态自然基底，物化为高程、岩层、洞穴、水域与植被）
  └──▶ mc-nature（自然属性基础分布 + 限定空间动态环境演化）
```

1. **自然属性基础分布（`foundation`）**：纯空间连续函数。由世界种子、`FoundationParams` 与坐标 `(x, z)` 求值构造扭曲、大陆与褶皱隆起、周期纬度带、盛行风偏转、上风向山障与雨影、海洋水汽暴露、基底均温、长期降水、有效土壤湿度、岩性/火山省及九类群系连续权重。`FoundationSample` 完整保留全因果链中间量，可通过 `FoundationChannel` 按通道独立观测。
2. **限定空间动态环境系统（`dynamic`）**：有界空间 × 时间演化函数。以下垫面状态 `EnvironmentSite` 为协议边界，结合 `DynamicParams`、`DynamicOverride`、累计时间（昼夜相位 + 32 日季节相位）与天气模式，计算移动锋面、实时气温、湿度、静风度、降水率、冬晨辐射雾、饱和浓雾，以及**分层保留**的低层层云（`low_stratus`）、中层对流积云（`mid_cumulus`）与高层锋前卷云（`high_cirrus`）潜势（`DynamicSample`）。渲染层只消费该协议做光学呈现，不再自行计算气象规则。
3. **限定空间观测域与差值计算（`domain`）**：提供 `BoundedDomain`、`FieldGrid` 与 `NatureModel`，支持在任意空间窗口与时间切片上批量采样通道、提取剖面、统计分位数，并计算局部试调前后的差值场 `Δ`。

## 验证

```powershell
cargo test --locked -p mc-nature
cargo test --locked --workspace
```
