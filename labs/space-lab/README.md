# Space Lab · 独立表现算法试验台

[实验方法与迁移](../../docs/tools/space-lab.md) · [技术参考](../../docs/research/README.md) · [组装工厂](../../docs/tools/factory.md)

| 实验 | 研究的问题 | 固定或省略的条件 |
| --- | --- | --- |
| [terrain](docs/terrain.md) | 平滑与脊线噪声混合怎样改变山脊 | 单值高度场、固定光源；省略区块、洞穴与群系 |
| [skybox](docs/skybox.md) | 观察方向和太阳时刻怎样驱动天空 | 简化太阳轨迹；省略天气、云与后处理 |
| [far-cloud](docs/far-cloud.md) | 同一片低空体积云的三个截面能否表现纵深 | 固定海天背景；可单独去掉第二层对照 |
| [block-cloud](docs/block-cloud.md) | 方块风格云簇怎样铺满到远处天际线 | 云块只取四个正交朝向；省略平移视差与地面云影 |

## 代码入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 登记或删除实验 | [experiments/mod.rs](src/experiments/mod.rs) 的 `register!` |
| 改实验公共接口（输出条件、相机、视口、经过时间） | [space/mod.rs](src/space/mod.rs) |
| 改交互窗口 / 离屏截图 | [view.rs](src/view.rs) · [capture.rs](src/capture.rs) |
| 检查 lab 的依赖边界 | [tests/boundaries.rs](tests/boundaries.rs) |

## 命令

从仓库根目录运行：

```powershell
cargo run --locked -p space-lab -- list
cargo run --locked -p space-lab -- help
cargo run --locked -p space-lab -- view far-cloud
cargo run --locked -p space-lab -- capture terrain --width 640 --height 360 --output captures/lab/terrain-a.png
```

- `view`：鼠标转向，滚轮缩放，`R` 复位相机，`Esc` 退出；专属按键见各实验页。窗口用来找机位，正式对照用 `capture`。
- `capture`：GPU 离屏绘制一帧，经过时间为零。默认写入 `captures/lab/<实验名>.png`，同名覆盖；A/B 两组分别传 `--output`，路径相对当前目录。
- `--width` / `--height` 默认 1280 × 720，范围 1–8192，单位为像素（窗口初始尺寸是逻辑单位，高 DPI 下记录实际截图尺寸）。
- 所有实验都接受角度制的 `--yaw`、`--pitch`（−85 至 85，负值为仰视）、`--fov`（垂直视场角 10 至 140）、`--distance`（0.1 至 10000）和 `--target x,y,z`。相机从目标外侧朝向目标。

## 必须保持的约定

- lab 只依赖通用库，不引用游戏源码、着色器、存档或设置；游戏也不能依赖 lab。实验之间不互相导入，公式相似也各留一份，避免一次调参改变别的实验的基线。
- 公共接口只传输出条件、相机、视口和经过时间；窗口和离屏捕获走同一个实验渲染入口。昼夜、随机、计时和专属按键归实验自己。
- 同一套输入只换观察阶段时在原实验内扩展；前提、变量和判断标准都不同时另建实验。改公共 GPU 或窗口代码要检查所有实验。
- `boundaries.rs` 只检查 Cargo 直接依赖；跨目录引用源码和 WGSL 仍要在评审时检查。

## 增删实验

1. 在 `labs/space-lab/src/experiments/<模块>/` 放 `mod.rs`、算法、资源和测试；在 `labs/space-lab/docs/<实验名>.md` 写问题、固定条件和复现命令，并加进本页索引。
2. 模块提供 `NAME`、`DESCRIPTION`、`HELP` 和配置类型。配置的 `parse` 在创建设备前拒绝无效参数，`create` 返回实现 `Space` 的对象。
3. 在 `experiments/mod.rs` 声明模块，并在 `register!` 中登记 `模块 => 变体(配置类型)`；列表、帮助、解析和创建都由这组条目驱动。
4. 验证默认捕获、专属选项、错误输入和交互。删除实验时反向删除目录、声明、登记和索引。

```powershell
cargo fmt -p space-lab -- --check
cargo test --locked -p space-lab
cargo test --locked --workspace
```
