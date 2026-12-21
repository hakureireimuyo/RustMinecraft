# 方块身份与材质包

**局部设计** · [文档导航](README.md)

仓库附带[草地示例包](../assets/assets/pbr/exports/)。[资源定位器](../src/assets.rs)分别查找场景和材质。开发时优先读取 `assets/pbr/`，该目录缺失时才读取 `assets/assets/pbr/`。若本地已创建前者，可用 `MC_RESOURCE_PACK` 显式加载示例包。未绑定或解码失败的面使用无高度回退材质，着色器按方块 ID 显示纯色。

程序和包唯一共享的材质标识是**稳定字符串方块 ID**，例如 `grass` 或干草原的 `dry_grass`。它来自[方块注册表](../src/world/block.rs)，不是内部整数、文件名、材质名或 GPU 层号。`dry_grass` 未绑定时按顶面/侧面显示不同的纯色回退。在 MC PBR v2 的 `blocks.json` 中，优先读 `blocks[].id`；旧 Blender 导出没有这个字段时，直接把原来的 `name` 当作 ID。提供 `id` 后，`name` 可以改为显示名。未知 ID 不参与绑定；包内六面的 `faces`、`face_exports` 和材质清单按导出规范互相引用即可。

开发时可用 `MC_RESOURCE_PACK` 指向任意外部导出目录，不必为每个工作树复制一份。游戏也会发现 `assets/pbr/` 下含有 `blocks.json` 的直接子目录；兼容已有的 base → local → exports 顺序，其他目录按名称排序，环境变量指定的包最后覆盖。未声明的面保留此前绑定，显式 null 显示回退色。启动日志和 `MaterialReport` 会列出实际资源根、已加载/跳过的包、绑定与回退面数及回退原因；默认发现与显式指定同一包应得到相同绑定。

[发行脚本](../tools/package_release.py)只携带命令行明确选入的包：两个 JSON 和清单声明的 PNG，不扫描并打包整套美术工程。ZIP 中包目录的数字仅用于覆盖顺序，不是材质版本。原有 `format_version: 2` 表示 JSON 和贴图的读取格式，与材质发布版本无关。

- **P：高度视差**。使用线性的 normal.A；128 为零，0/255 是向内/向外各 1/16 方块。没有高度的面不追踪。此效果不改变轮廓、碰撞和阴影贴图几何。
- **O：表面光照**。解码 normal.RG、材质 AO、粗糙度、金属/F0 和自发光。关闭不会关掉地形日照、阴影或顶点 AO。当前透明度沿用方块裁切，不做半透明排序；金属高光来自太阳，没有环境反射探针。
- 宏观色差：近景和远景共用绝对世界坐标与地形种子，4～32 方块范围做轻微色差，64～512 方块范围按海拔与坡度在湿润绿、干燥暖色和裸岩色之间过渡，跨瓦片相位一致。
- 16/32/64/128 的源材质可混用。颜色按 sRGB，另外两张按线性数据；同一 GPU 数组用最近邻对齐分辨率，高度仍按原始像素格追踪。近景用最近邻放大保持像素边缘，屏幕纹素足迹增大后在过渡带混入全线性各向异性采样；`MC_ANISOTROPY=1|4|8|16` 可对照各向异性倍数（默认 4）。

旧数字映射不再作为运行时格式。如有旧包，安装 Pillow 后可用 `python tools/import_legacy_pack.py <旧目录> assets/pbr/local` 转换已注册方块的旧颜色图；转换不会修改源目录。若使用 uv，可运行 `uv run --no-project --with pillow python tools/import_legacy_pack.py <旧目录> assets/pbr/local`。此次迁移不需要重新从 Blender 导出。
