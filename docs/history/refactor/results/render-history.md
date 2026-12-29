# 材质、光场与接触遮蔽记录

**历史记录** · [历史索引](../../README.md) · [当前进度](../../../status/progress.md)

截至 2026-12-15。以下参数、版本和测量结果对应各次实验。后续工作见[当前进度](../../../status/progress.md)。

## S7 已完成内容

- `c59691e` 语义 Mip：
  - 颜色 RGB 在 sRGB→线性域按 alpha 预乘平均，透明边不染黑；
  - alpha 按 0.5 裁剪阈值尽量保持覆盖比例；
  - 法线 RG 恢复正 Z 平均后归一化，AO/高度/表面参数按线性标量过滤；
  - 测试文件：[mipmap/tests.rs](../../../../src/texture/mipmap/tests.rs)。
- `ee676cd` 斜视各向异性采样：
  - 近景保留最近邻放大采样器，屏幕纹素足迹增大后过渡到全线性三线性采样器；
  - 过渡带仅双采样，其他区间单次采样；
  - `MC_ANISOTROPY=1|4|8|16` 可比较，默认 4；
  - 高度读取独立，梯度在视差偏移前取得；主通道与 `fs_shadow` 共用 `ALPHA_CUTOFF = 0.5`。
- `9291e32` 世界尺度宏观材质：
  - 全局 uniform 增加 `terrain_seed`；
  - 绝对世界坐标驱动 4～32 方块轻微色差和 64～512 方块海拔/坡度调色；
  - 近景聚簇与远景瓦片共用 `macro_tint`。
- `ffe4fba` 植被 LOD 与批次规划：
  - 距离档位 `Single ≤64`、`CrossQuad ≤160`、`ClusterProxy ≤512`、`Coverage ≤2048`、`MacroColor ≤8192`；
  - 保守包围盒包含花冠、高度和风摆；
  - 代理按固定 8×8 世界格和最小稳定 ID 抽稀，输入顺序无关；
  - 规划结果包含上传字节、绘制批次数、覆盖摘要块和宏色块；覆盖档实例字节恒为 0。
- `ae55cf3` 植被实例渲染：
  - `app`/`capture` 推进植被调度器；实例地面高度从已加载地形查询；
  - 48 字节 `PlantGpu` 写入 storage buffer；
  - 新增 `vegetation.wgsl` 与植被管线：单株、交叉面片、代理放大、风摆；
  - `capture` 增加 `capture veg` 统计日志；
  - 实测自然世界种子 42、相机 `(-256,90,-256)`：`instances=2158 draws=9 upload_bytes=103584 coverage_tiles=53 macro_tiles=447`。

### S7 尚未实现

- 32×32 覆盖摘要纹理（`RG16Uint` 物种 ID、`RGBA8Unorm` 覆盖率/高度/方差）及上传；
- 地表颜色补偿 `clamp((C-G)/(1-G), 0, 1)` 和代理切换稳定抖动/滞回；
- 植被作为投影物参与阴影绘制；
- S7 距离矩阵（32～8192）画面验收与待编写的 `s7-results.md`；
- 覆盖档“实例缓冲占用为零”的完整渲染链路验证（当前仅规划器单测）。

## S9 已完成内容

提交 `fd0f502`：

- 新增 [light.rs](../../../../src/world/light.rs)：
  - 天空光/方块光各 4 bit 打包，32³ 完全展开 32 KiB；
  - 常量 Y 层压缩为 1 字节，变化层展开；
  - `solve(origin, voxels)` 逐列计算垂直天空光，再用有界队列向 6 邻格传播；
  - 输出 `LightBuildStats`（队列峰值、传播次数、受光格数）和版本号。
- `block.rs` 增加光照属性：
  - `light_attenuation`：air 0、leaves 1、实心 15；
  - `light_emission`：新增 `glowstone`（15）。
- 测试覆盖常量层压缩、封闭洞顶、竖井侧向天空光、负坐标光源、加光/去光确定性。

### S9 尚未实现

- 增量失效、未加载边界待补依赖、跨块任务版本与缓存；
- 光场接入区块加载/卸载与渲染（顶点光照或局部光照纹理）；
- 天空漫反射辐照度、预过滤镜面环境、BRDF LUT；
- 环境高光能量补偿、远景金属连续亮度、夜间无白天反射残留；
- S9 验收场景（露天、封闭洞、侧窗、两层洞顶、跨区块光源、金属度梯度）。

## 增强光影接触遮蔽

[后处理](../../../../shaders/post.wgsl)新增屏幕空间接触遮蔽：主 pass 在增强光照且开启后处理时保留深度，后处理按像素重建相机相对位置和法线，沿 8 个屏幕方向 × 3 个距离采样邻域深度；凹角和物体根部按半球遮挡压暗，强度 2.8、半径 2.5 方块，60～180 方块淡出。调试直通和关闭后处理时自动跳过；深度贴图随分辨率在 `Post::rebuild` 中重新绑定。

验证使用 Release、种子 42、增强光照、正午、640×360、`MC_VIEW_RADIUS=4`、`MC_LOAD_RADIUS=10`、`MC_FAR_RADIUS=1024`。沙丘与裸岩机位 `-6500,330,-8192,-35,-22` 收敛 506/506 摘要，输出 `target/dunes-noon.png` 和 `target/ao-tuned.png`；同一机位开启/关闭接触遮蔽的差异为平均 0.20/0.22/0.17（R/G/B，0～255），超过 2 级的像素 7011/230400，最大差值 28/26/22。高空机位因 180 方块淡出保持原画。后台机位 `3456,520,-7360,0,-42` 收敛 370/370 摘要，输出 `target/volcano-noon.png`。

## 阶段验证基线

```powershell
cargo test --locked
cargo check --locked --features rerun
```

当时的测试结果如下。

- `cargo test --locked`：**231 passed / 0 failed / 8 ignored**，其中离屏 GPU 上传失败回归已单独执行通过。
- `cargo check --locked --features rerun`：通过
- S6 release capture 4096/8192 收敛通过；S7 植被 capture 冒烟通过；2026-12-15 新增区域地貌与接触遮蔽 capture 冒烟通过（沙丘 `506/506`、火山 `370/370` 摘要就绪）。
