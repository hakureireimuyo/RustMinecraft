# S3 世界高度、生成与存档记录

**历史记录** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

[路线图](../world-render-refactor.md) · [S3 任务](../stages/s3-height-storage.md) · [S2 记录](s2-results.md)

执行日期：2026-12-14。前置提交：`a5021fb`（S2 文档结论）。

## 实现范围

- 世界高度从编译期常量改为按世界配置传递，允许 `512`、`1024`、`2048`，默认 `512`。
  - `units.rs` 提供合法高度集合、解析和 `WorldBounds::for_height`。
  - `TerrainConfig` 带 `height`，地形高度场、3D 密度层缓存、洞穴、空岛和树木边界都使用配置高度；`DensityGrid` / `Volume` 的纵向缓存改为按高度分配。
  - 512 配置的生成公式、噪声坐标和采样相位保持不变，S0 冻结真值测试通过。
  - 本次只扩大合法 Y 范围，不调整地貌振幅和特征高度；更丰富的高空岛与深井形态留待单独改动。
- 体素、网格与渲染使用动态高度：
  - `Chunk` 按 `height / 16` 建立 `SectionColumn` 层；2048 高度为 128 层、位图 2 个字。
  - `mesher` 的分段索引改为运行时数量，`YRange` 不再依赖全局 512；`coarse_columns` 偏移从 `u16` 扩为 `u32`。
  - 渲染聚簇的可见格子维度按 `World::height()` 计算；LOD 远裁剪面按世界高度计算。
- 版本化世界存档与命令行：
  - `WorldSpec` v2 写入 `height: u16`，校验只接受 512/1024/2048；`--height` 可用于所有世界参数入口，`new/set/show/list` 摘要显示高度。
  - `Launch` 携带高度；`app`、`capture`、`bake`、`export` 使用同一高度构造世界。
  - 按维护者要求，不实现旧存档兼容迁移：v1 文件直接报“不支持的存档版本”，提示重新创建世界。
- 区域缓存 v2 与身份隔离：
  - 区域文件头改为 3 个扇区（12288 字节），偏移表和长度表均为 1024 个 `u32`，记录长度不再受 65535 字节限制。
  - 读取时校验条目版本、空条目偏移、扇区范围和文件长度；写入前校验列高不超过缓存世界高度。
  - 缓存身份包含种子、高度、生成算法、有效 `persistence` / `wobble`、页尺寸、区段尺寸和格式/语义版本；目录为 `seed-<种子>-h<高度>-<16位哈希>`，`cache.meta` 保存完整身份并在不匹配时清空重建。
  - 旧缓存不做迁移，按新身份自然落到新目录。

## 正确性与验收

```powershell
cargo test --locked
cargo check --locked --features rerun
```

结果：`137 passed; 0 failed; 4 ignored`（ignored 为 release 基准和生成实验），`cargo check --features rerun` 通过。

新增/更新的覆盖：

- 512 冻结真值：两个种子方块摘要与外露面摘要保持 S0 基线。
- 1024/2048 生成：同种子 512 以下的地形区间与 512 配置一致；所有区间不超过世界高度；新增高空为空气。
- 2048 区块：128 层状态、空层零 Dense、均匀高层保持 `Uniform`，高层查询正确；测试构造了高层实体、深井/洞穴/顶层树冠跨层场景的区间查询与分段网格。
- 2048 网格范围：范围建网只输出目标区段，跨 1500 与 2032 的面进入正确分段。
- 世界入口：`[0, H)`、`-1`、`H` 越界查询返回空气；流式完整区块层数正确。
- 存档：高度字段往返、非法高度拒绝、v1 版本明确报错。
- 缓存：种子/高度/算法/噪声任一变化产生不同身份；2048 高度交替薄层记录（>65535 字节）完整往返；截断、非法方块、超高度区间、旧区域版本和越界扇区被拒绝。
- 命令行：`--height 2048` 解析并进入 `Launch`；非法高度被拒绝。

## 真实入口冒烟

在临时世界名上执行（均无窗口）：

```powershell
cargo run --locked -- new s3-smoke-<pid> --seed 42 --height 2048 --force
cargo run --locked -- show s3-smoke-<pid>
cargo run --locked -- bake s3-smoke-<pid> --detail 1 --distance 2
cargo run --locked -- capture s3-smoke-<pid> --mode play --wait 1 --resolution 320x180 --output captures/s3-smoke.png
cargo run --locked -- delete s3-smoke-<pid>
```

观察到：

- `new/show` 显示高度 2048；`bake` 生成 29 个区块并写入 `seed-42-h2048-0a96050579e30abb`。
- 从缓存启动 `capture --mode play` 成功输出 320×180 PNG（54 帧）。
- 另跑自然预览 `capture --height 2048 --mode preview --size 1x --generation-step 8` 成功输出 320×180 PNG（176 帧）。
- 临时世界、截图和测试残留目录均已清理；未运行带窗口的 `play`，截图验证复用同一 `World` 与渲染入口。

## 剩余风险与下一阶段依赖

- 2048 高度下全高度 `mask` 临时缓冲与 128 层位图会比 512 略增工作集；S3 的稀疏层设计避免为纯空气高层分配 Dense，后续可在 S4/S5 以实际视距和高度组合测帧时间与驻留。
- 这次未调整地貌振幅，因此 1024/2048 世界中高层主要是空域，真实高空地貌和植被依赖后续 S3.5。
- 旧世界存档与缓存不迁移；用户如保留旧目录，重新 `new` 或让新身份重新生成即可。

---

下一阶段 [S3.5 分层生态生成与植被 LOD](../stages/s3-5-vegetation.md)
