# 资产制作、资源包与发行

[文档导航](../README.md) · [资产协议](../design/assets.md) · [方块与模型](../design/blocks.md)

游戏不依赖外部资源包也能启动：普通方块显示回退色，门、火把等特殊模型使用内置资源。资源包是一个 SQLite 文件，里面存放标准 glTF 模型（`.glb`）、PNG 贴图和面绑定关系。协议细节见[资产协议](../design/assets.md)。

## 资源包从哪里加载

- 自动加载：`assets/pbr/` 下的包。
- 手动指定：环境变量 `MC_RESOURCE_PACK=<路径>`，这个包最后加载、优先级最高。修改包之后需要重启游戏。
- 旧版（v1）包：自动发现时报警并跳过；手动指定或对它写入时报错。旧库请按[资产协议](../design/assets.md)重新发布。

## 用命令行制作资源包

```bash
cargo run --locked -- roster --output door.sqlite          # 创建或同步方块名单
cargo run --locked -- pack import door.sqlite crates/content/models/door.glb --as models/blocks/door.glb
cargo run --locked -- pack check --combine door.sqlite      # 校验（可传入多个包，按优先级从低到高排列）
cargo run --locked -- pack export-model exported models/blocks/door.glb door.sqlite
MC_RESOURCE_PACK=door.sqlite cargo run --locked -- play --map door-study
```

- `pack import <包> <目录>` 批量导入，目录按 `models/blocks/`、`textures/<材质名>/` 组织。
- `models [文件.glb]` 校验内置模型或单个导出文件。**校验不会安装模型。**
- 内置模型在 [crates/content/models/](../../crates/content/models/)。

## 用 Blender 制作

独立插件 `MinecraftPbrBlenderExpand`（MC PBR 6.0.1，要求 Blender 5.1+）可以直接发布 v2 包。游戏运行不依赖插件。在 Blender 的插件偏好设置中从磁盘安装 `mc_pbr_manager-6.0.1.zip`，启用后把「游戏校验程序」设为本机可信的 `minecraft` 可执行文件绝对路径。

- **用配套工程**：另行解压 `mc_pbr_projects-6.0.1.zip`，打开 `examples/examples.blend`（示例）或 `blocks/blocks.blend`（完整名单）。移动工程时保留各自的 `library.sqlite`、`assets/` 和已有的 `drafts/`，不要混用两套母库。游戏读取的是各自的 `assets/pbr/materials.sqlite`。
- **从空工程开始**：运行 `cargo run --locked -- roster --output work/materials.sqlite`。在 3D 视图按 N 打开「MC PBR」面板：「v2 游戏包」指向新包，「内置 GLB 目录」指向 `crates/content/models/`。
- **绘制与保存**：打开未固定的空白 `Image Editor`。切换材质时保留可用通道，否则回到新材质的 `Color`。材质预览模式下，刷新名单、保存再重开不应改变仍有效的绘制目标。固定的编辑器和无关图像不会被替换。
- **发布**：保存 `.blend` 和母库不会更新游戏包。使用「发布材质」或「发布当前定义」，游戏校验完整候选包后才提交。重启游戏查看结果。

建模约定：方块的占格按游戏的 XYZ 填写（门是 `(1,2,1)`）；门板物体的原点放在铰链轴上。每种方块只做一份几何，朝向由游戏在放置时变换。

从旧版插件升级前，请先备份 `.blend`、`library.sqlite` 和旧游戏库。

## 示例包截图对照

在游戏仓库根目录运行，按实际解压位置修改 `pack`。将程序和固定场景复制到新目录，避免自动发现的本地包混入无包对照。

```bash
cargo build --release --locked
pack="$PWD/dist/asset-6.0.1/examples/assets/pbr/materials.sqlite"
run=$(mktemp -d)
mkdir -p "$run/assets" captures
cp target/release/minecraft "$run/"
cp -R assets/scenes "$run/assets/"
"$run/minecraft" pack check --combine "$pack"
compare_scene() {
  local map=$1 camera=$2
  local args=(capture --map "$map" --camera "$camera" --seed 42 --time noon
              --resolution 960x540 --wait 3 --no-post)
  env -u MC_RESOURCE_PACK MC_LIGHTING=enhanced "$run/minecraft" "${args[@]}" --output "captures/$map-builtin.png"
  MC_RESOURCE_PACK="$pack" MC_LIGHTING=enhanced "$run/minecraft" "${args[@]}" --output "captures/$map-examples.png"
}
compare_scene door-study 8.5,16.62,12.5,0,-7.5
compare_scene grass-parallax 8,33,17,14,-27
```

核对日志中实际加载的包和模型：示例包应覆盖门，不覆盖草地。固定等待只用于近景对照，不能证明远景收敛；像素差异判定见[测试方法](../dev/testing.md#截图对照)。

## 发行包与 GitHub 发布

```bash
python tools/package_release.py                                       # 自动收集 assets/pbr/*.sqlite，在 dist/releases/<版本>/ 生成全部本机产物
python tools/package_release.py --pack door.sqlite --output dist/minecraft.zip  # 仅生成单个便携 ZIP（多个 --pack 按优先级从低到高）
python tools/package_release.py --publish v0.1.0                      # 通过 gh 发布到 GitHub Releases 并触发三端构建（支持 --notes / --notes-file 与 --wait）
```

完整发行模式使用 `--profile dist --features dist`（启用跨包 Thin-LTO、符号剥离、Windows 无黑框 GUI 子系统及程序同目录便携存储）在 `dist/releases/<版本>/` 下同时生成（每次构建自动清理 `dist/releases/` 下的旧版本目录，`--publish` 上传成功后默认自动清理本地打包产物，传 `--keep-local` 可保留；不会触碰 `dist/` 下无关的插件文件）：

- **单文件可执行程序**（`minecraft-<版本>-<平台>[.exe]`）：已内嵌资源包快照、固定场景、着色器、字体及开源许可声明，不依赖外部 `assets/` 目录即可直接运行，可用 `pack check --embedded` 自检。
- **便携归档**（Windows / macOS 为 `*-portable.zip`，Linux 为 `*-portable.tar.gz`，根目录均附带 [LICENSE](../../LICENSE)）及 macOS **`.dmg` 应用镜像**（含 `RustMinecraft.app`）。
- **资产数据库包**（`*-assets.zip`）与**完整源码 + 资产数据库包**（`*-source-with-assets.zip`，解压后可直接 `cargo run --release`）。

使用 `--publish` 前需安装 GitHub CLI 并执行 `gh auth login` 登录，且提交当前工作区的源码改动。脚本会先在本机完成快照与 `pack check` 校验，再推送标签、上传资产包与本机产物到 GitHub Releases，并自动触发 GitHub Actions 构建其余平台（macOS `arm64`/`x86_64`、Linux `x86_64`、Windows `x86_64`）挂回同一 Release。

## 固定场景

`assets/scenes/<名称>.scene` 是由脚本离线生成、运行时只读的地图，例如 `grass-parallax`、`occlusion-test`、`door-study`。

- 打开场景：`play --map <名称>`，或用 `new <世界名> --map <名称>` 保存为世界。
- 新建场景：参考 [grass_platform.py](../../tools/scenes/grass_platform.py)，调用 [scene_file.py](../../tools/scenes/scene_file.py) 写入。需要提供名称、尺寸、相机，以及每一列的 `(起始 Y, 结束 Y, 方块名)` 区间（左闭右开、升序）。
- 文件格式（魔数 `MCSN`，版本 2）以 [scene.rs](../../src/world/scene.rs) 为准。调色板保存的是方块名，所以调整方块表顺序不会让旧场景失效。
