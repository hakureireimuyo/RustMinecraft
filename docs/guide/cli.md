# 命令行与存档管理

[文档导航](../README.md) · [游玩](play.md) · [调试与截图](debugging.md) · [资产](assets.md)

## 结构

```text
minecraft [<命令> [<世界名>] [选项]]
```

不带参数时打开标题界面。`new` 会把生成参数写入 `worlds/<名字>.world`，之后 `play`、`open`、`bake`、`capture`、`export` 和标题界面都读取这份文件。写在命令后面的选项只对本次运行生效。开发时用 `cargo run --release -- <命令> ...`。`minecraft help` 打印完整帮助。

## 命令

| 命令 | 作用 |
| --- | --- |
| `new <名字>` | 创建世界并固定种子；同名世界已存在时报错 |
| `set <名字>` | 修改世界参数（已经生成体素的世界不能再改生成参数） |
| `show <名字>` / `list` / `delete <名字>` | 查看 / 列出 / 删除世界（`delete` 会同时删除体素和缓存） |
| `maps` | 列出生成算法和 `assets/scenes` 中的固定场景 |
| `play [<名字>]` | 进入游戏；省略名字时使用临时世界 |
| `open <名字>` | 加载命名世界 |
| `bake <名字>` | 预生成地形缓存 |
| `backup` / `storage` / `restore` / `clear-cache` | 存档维护，见下文 |
| `capture [<名字>]` | 不开窗口渲染一帧 PNG，见[调试](debugging.md) |
| `export rerun [<名字>]` | 把地形导出到 Rerun，见[调试](debugging.md) |
| `roster` / `pack ...` / `models` | 资源包与模型工具，见[资产](assets.md) |

## 世界参数

这些参数可用于 `new`、`set`、`play`、`open`、`export`、`bake`、`capture`：

| 参数 | 取值 |
| --- | --- |
| `--seed` | 整数或 `random` |
| `--algorithm` | `natural`（默认）或 `superflat` |
| `--map` | 固定场景名或 `none`。指定后优先于 `--algorithm` |
| `--height` | `512`、`1024`、`2048`（默认 2048） |
| `--biome` | `plains`、`desert`、`karst`、`alpine`、`volcanic`、`steppe` 或 `none` |

常用环境变量：`MC_BIOME`（强制单一群系）、`MC_FAR_RADIUS`（远景覆盖半径，单位为方块）、`RAYON_NUM_THREADS`（生成线程数）、`MC_LIGHTING`、`MC_RESOURCE_PACK`。全部环境变量都在 [config.rs](../../src/config.rs) 中读取。

```bash
cargo run --release -- new hills --seed 999
cargo run --release -- bake hills --detail 16 --distance 96
cargo run --release -- play hills
```

## 存档

命名世界的文件：

| 文件 | 内容 | 能否删除 |
| --- | --- | --- |
| `worlds/<名字>.world` | 生成参数（种子、算法、高度、群系、场景） | 否 |
| `worlds/<名字>/world.sqlite` | 正式数据：体素、游戏时间、背包、方块实体 | 否 |
| `worlds/<名字>/cache.sqlite` | 远景缓存，可重建 | 可以，用 `clear-cache` |
| `worlds/<名字>/seed-*/regions/` | `bake` 的预生成结果 | 可以 |

存档格式不向后兼容。版本不匹配时会报错，需要换个名字重新创建世界。首次游玩建库之后，如果想换种子、高度或群系，也需要另建世界。设计细节见[存档](../design/persistence.md)。

### 备份与恢复

执行前请先退出该世界。

```bash
minecraft backup hills                      # 快照保存到 backups/<世界身份>/，并做校验
minecraft storage hills                     # 列出世界库、缓存和快照的大小
minecraft restore hills --snapshot <编号>    # 恢复前会自动保存当前状态
minecraft clear-cache hills                 # 只删除 cache.sqlite
```

快照不包含 `.world` 文件。跨机器迁移时，请把这个文件一起复制。

### 预生成

```bash
cargo run --release -- bake hills --detail 16 --distance 96
```

`--detail` 半径内生成完整精度数据，外圈只缓存地表。省略参数时使用 `settings.json` 中的值。预生成不会覆盖玩家的改动。
