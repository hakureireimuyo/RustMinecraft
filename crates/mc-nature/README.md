# mc-nature

**基础骨架** · [文档导航](../../docs/README.md) · [项目架构](../../docs/architecture.md)

世界真实性的最底层纯计算骨架。它只依赖标准库，不触碰体素区块、文件系统、环境变量、窗口或 GPU。地形生成与天空天气都是这套不可见物理机制的下游表象。

## 依赖位置与职责分工

```text
minecraft（游戏运行时总装）  /  专用母机工位（高精度观测、测量与调参）
  ├──▶ mc-terrain（将静态自然基底物化为高程、岩层、洞穴、水域与植被）
  └──▶ mc-nature（自然属性基础分布 + 限定空间动态环境演化）
```

1. **自然属性基础分布（`foundation`）**：纯空间连续函数。由世界种子、`FoundationParams` 与坐标 `(x, z)` 依次求值构造扭曲、大陆与褶皱隆起、周期纬度带、盛行风偏转、上风向山障与雨影、海洋水汽暴露、基底均温、长期降水、有效土壤湿度、岩性/火山省及九类群系连续权重。`FoundationSample` 完整保留全因果链中间量，可通过 `FoundationChannel` 按通道独立观测与统计。
2. **限定空间动态环境系统（`dynamic`）**：有界空间 × 时间演化函数。以下垫面状态（海拔、长期水热与火山热源）为边界，结合 `DynamicParams`、`DynamicOverride`、累计时间（昼夜相位 + 32 日季节相位）与天气模式，计算移动锋面、实时气温、湿度、静风度、降水率、冬晨辐射雾、饱和浓雾，以及**分层保留**的低层层云（`low_stratus`）、中层对流积云（`mid_cumulus`）与高层锋前卷云（`high_cirrus`）潜势。渲染层只消费这些环境状态做光学呈现，不再自行计算气象规则。
3. **限定空间观测域与差值量具（`domain`）**：提供 `BoundedDomain`、`FieldGrid` 与 `NatureModel`，支持在任意空间窗口与时间切片上批量采样任意静态/动态通道、提取一维剖面、统计分位数（Min/P10/P50/P90/Max），并计算参数修改或时间推进前后的差值场 `Δ`。
4. **标准部件二进制规格与插槽契约（`part`）**：定义工厂定型产出的版本化小端二进制标准件 `FoundationPart`（魔数 `MCFD v1`）与 `DynamicPart`（魔数 `MCDY v1`），提供插槽契约门禁 `validate_contract()` 与内容指纹 `digest()`，使部件独立打磨与游戏持续总装解耦。

## 验证

```powershell
cargo test --locked -p mc-nature
cargo test --locked --workspace
```
