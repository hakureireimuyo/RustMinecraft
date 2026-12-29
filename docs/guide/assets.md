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
cargo run --locked -- pack import door.sqlite crates/mc-content/models/door.glb --as models/blocks/door.glb
cargo run --locked -- pack check --combine door.sqlite      # 校验（可传入多个包，按优先级从低到高排列）
cargo run --locked -- pack export-model exported models/blocks/door.glb door.sqlite
MC_RESOURCE_PACK=door.sqlite cargo run --locked -- play --map door-study
```

- `pack import <包> <目录>` 批量导入，目录按 `models/blocks/`、`textures/<材质名>/` 组织。
- `models [文件.glb]` 校验内置模型或单个导出文件。**校验不会安装模型。**
- 内置模型在 [crates/mc-content/models/](../../crates/mc-content/models/)。

## 用 Blender 制作

独立插件 `MinecraftPbrBlenderExpand`（6.0，要求 Blender 5.1+）可以直接发布 v2 包。插件不在本仓库，游戏运行也不依赖它。

1. 运行 `cargo run --locked -- roster --output work/materials.sqlite`。在插件偏好设置中，把「游戏校验程序」设为 `target/debug/minecraft` 的绝对路径。
2. 在 3D 视图按 N 打开「MC PBR」面板：「v2 游戏包」指向新包，「内置 GLB 目录」指向 `crates/mc-content/models/`。
3. 使用「发布材质」或「发布当前定义」。每次发布前，游戏会先校验完整的候选包，通过后才写入。

建模约定：方块的占格按游戏的 XYZ 填写（门是 `(1,2,1)`）；门板物体的原点放在铰链轴上。每种方块只做一份几何，朝向由游戏在放置时变换。

从旧版插件升级前，请先备份 `.blend`、`library.sqlite` 和旧游戏库。

## 发行包

```bash
python tools/package_release.py --pack door.sqlite --output dist/minecraft.zip
```

多个包按优先级从低到高重复传 `--pack`。脚本会用本次构建的游戏校验全部快照，失败时不会覆盖旧的 ZIP。解压后保留程序旁边的 `assets/` 目录即可运行。

## 固定场景

`assets/scenes/<名称>.scene` 是由脚本离线生成、运行时只读的地图，例如 `grass-parallax`、`occlusion-test`、`door-study`。

- 打开场景：`play --map <名称>`，或用 `new <世界名> --map <名称>` 保存为世界。
- 新建场景：参考 [grass_platform.py](../../tools/scenes/grass_platform.py)，调用 [scene_file.py](../../tools/scenes/scene_file.py) 写入。需要提供名称、尺寸、相机，以及每一列的 `(起始 Y, 结束 Y, 方块名)` 区间（左闭右开、升序）。
- 文件格式（魔数 `MCSN`，版本 2）以 [scene.rs](../../src/world/scene.rs) 为准。调色板保存的是方块名，所以调整方块表顺序不会让旧场景失效。
