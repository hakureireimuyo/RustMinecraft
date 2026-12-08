# 纹理资源与材质映射

纹理数组层由**数字材质编号**决定，清单负责把编号映射到文件；方块和网格只保存编号，不依赖文件名。

## 内置材质

仓库不包含 PNG 文件。每个编号独立按**外置资源包 PNG → 本地 PNG → 程序内置纯色**的顺序加载。默认映射见 `materials.json`；下表是放入 `assets/textures/` 后可自动识别的文件名：

| 编号 | 默认贴图 |
|---:|---|
| 0 | `石头.png` |
| 1 | `泥土.png` |
| 2 | `草方块_顶部.png` |
| 3 | `草方块_侧面.png` |
| 4 | `丛林原木.png` |
| 5 | `丛林原木_顶部.png` |
| 6 | `橡树树叶.png` |
| 7 | `玻璃.png` |

方块面引用的数字编号定义在 `src/world/block.rs`。更换贴图时可以只改映射文件，不改地形、方块或网格代码。

## 外置资源包

创建一个目录，放入 `materials.json` 和对应贴图。清单中的路径相对于资源包目录：

```json
{
  "materials": {
    "0": "textures/stone.png",
    "4": "textures/log_side.png",
    "5": "textures/log_top.png"
  }
}
```

设置环境变量 `MC_RESOURCE_PACK` 指向该目录后启动程序。只写需要替换的编号；其他编号继续使用本地 PNG 或内置纯色。例如：

```powershell
$env:MC_RESOURCE_PACK = "resourcepacks\my-pack"
cargo run --release
```

清单中的贴图路径必须是相对路径且不能通过 `..` 跳出资源包目录。外置贴图加载失败会记录警告，不影响其他材质。

## 贴图处理

所有贴图会统一缩放为 64×64，按材质编号作为 `texture_2d_array` 图层上传，并为每层单独生成 mipmap（64→32→…→1）。叶片使用 alpha cutout；玻璃贴图已映射，但半透明玻璃渲染尚未实现。
