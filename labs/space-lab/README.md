# space-lab

独立的表现实验区。它从仓库的 Rust 工具链与工作区构建环境启动，但不链接 `minecraft` 游戏二进制，也不使用游戏的渲染器、场景缓存、设置或世界存档。每个空间自己决定算法、数据、相机和 GPU 管线。

## 依赖方向

```text
                 ┌──────────────────────────┐
                 │ crates/mc-terrain        │
                 │ 纯 CPU 确定性地形基础层 │
                 └────────┬─────────────────┘
                          │ 单向向下依赖
              ┌───────────┴───────────┐
              ▼                       ▼
     minecraft 游戏运行时       labs/space-lab 实验区
     （瓦片、存档、渲染）       （独立空间、预览、截图）
```

- `space-lab` 只依赖 `mc-terrain` 这一项仓库内基础代码，以及 `wgpu`、`winit`、`glam` 等通用平台库。
- `minecraft` 不依赖 `space-lab`。`space-lab` 也不能引用游戏模块。
- 两者共享地形算法，是为了让实验看到真实生成结果而不是第二份简化实现；GPU、相机、LOD、缓存和呈现仍各自独立。
- `space-lab/tests/boundaries.rs` 会读取 Cargo 元数据并阻止依赖方向被无意破坏。

## 快速使用

从仓库根目录运行：

```powershell
# 查看已注册空间
cargo run -p space-lab --locked -- list

# 离屏生成固定参数截图，默认写入 captures/lab/<space>.png
cargo run -p space-lab --locked -- capture skybox
cargo run -p space-lab --locked -- capture terrain --seed 42 --size 1x --generation-step 4

# 打开独立交互窗口
cargo run -p space-lab --locked -- view skybox
cargo run -p space-lab --locked -- view terrain --seed 42 --size 1x --generation-step 4
```

`view` 的控制：按住左键拖动环绕，滚轮缩放，`R` 恢复初始机位，`Esc` 退出。

## 已有空间

### `skybox`

全屏光线方向映射的程序化天空穹顶，不读取游戏材质或着色器。用于控制变量验证方向重建、太阳光晕、昼夜天空配色、地平线 Twilight 过渡和夜间星空。

- 默认 `--time 30600`、`--yaw 58`、`--pitch -20`、`--fov 65`。
- `--time` 是一天内的秒数：`0` 日出、`21600` 正午、`43200` 日落、`64800` 午夜。
- 这是新建的验证样品，用于确认实验区能完全独立搭建渲染空间，并非游戏现有天空着色器的移植版本。

### `terrain`

直接调用 `mc_terrain::terrain::Terrain::generate_far_surface` 的真实生成器预览。相同参数与游戏共享同一套群系、气候、高度、水体、洞穴筛选、空岛与树木选址代码。

```powershell
cargo run -p space-lab --locked -- capture terrain `
  --seed 42 --size 1x --generation-step 4 `
  --width 1280 --height 720 --output captures/lab/terrain-42.png
```

| 选项 | 默认 | 作用 |
| --- | --- | --- |
| `--seed <u32>` | `20261208` | 生成种子 |
| `--height-limit 512\|1024\|2048` | `2048` | 世界高度上限；`--height` 是 PNG 高度，二者分开 |
| `--biome <名字>` | `none` | 强制群系或恢复自然气候；支持 `plains`、`desert`、`karst`、`alpine`、`volcanic`、`steppe`、`forest`、`marsh`、`badlands` |
| `--persistence <0..1>` | `0.5` | 群系地形噪声的持久度 |
| `--wobble on\|off` | `on` | 是否使用三维岩层扰动 |
| `--size <1x..8x>` | `1x` | 预览边长；`1x` 是 16×16 区块、256 方块宽 |
| `--generation-step 1\|2\|4\|8` | `4` | 生成列采样步长；越小越细，耗时和顶点数越高 |
| `--yaw/--pitch/--distance/--fov/--target` | 空间自选 | 固定相机，用于可复现截图 |

当前 lab 地形呈现器将实际生成列的最后实心区间画成顶面，并在相邻列高度下降处补出断面；颜色来自 `mc-terrain` 的方块表。它在截图后打印种子、高度范围、采样列数、顶点数、三角形数以及生成/建网耗时。

它目前是**地表算法预览**：洞穴和空岛会影响真实采样结果与顶端高度，但 lab 的简化网格尚不绘制地下洞穴壁、空岛底面、游戏材质贴图、植被实例和增强光影。需要这些完整画面时仍使用游戏的 `preview`/`capture`；需要独立验证生成参数或搭建新表现算法时使用这里。

## 固定参数与输出

`capture` 是离屏、无窗口流程，使用 `Rgba8UnormSrgb` 目标并直接读回 PNG。天空时间、相机和地形参数都来自命令行，不读取环境变量或用户设置；相同 GPU 和驱动下重复捕获会得到相同像素。

默认输出位于 `captures/lab/`，该目录被仓库忽略。`RUST_LOG` 可以调高 `space-lab` 或 wgpu 日志级别。

## 添加一个独立空间

1. 在 `src/spaces/<名字>/mod.rs` 实现 `Space`：自己持有数据、管线和资源。
2. 在 `src/space/mod.rs` 的 `SpaceKind` 和 `create` 注册入口；需要新选项时在 `cli.rs` 显式解析并验证。
3. 只依赖 `camera`、`gpu`、`space` 等薄公共层和允许的底层库；不要引用另一个空间或 `minecraft`。
4. 给纯算法增加确定性单元测试，再用固定命令捕获一张参考 PNG。若只是新增渲染空间，先让开发者观察参考图，不要自动调参。

若某个效果已被判定值得写入游戏，按明确步骤移植到游戏或提取为 `crates/` 下的共享基础库；不要通过让游戏依赖 `space-lab` 来“直接复用”。这样实验区始终可以自由改动和废弃，而游戏运行时保持稳定。

## 验证

```powershell
cargo test --locked -p space-lab
cargo fmt -p space-lab -- --check
```

测试包含 CLI 校验、相机基、真实生成器预览的确定性与种子差异，以及 Cargo 依赖方向边界。
