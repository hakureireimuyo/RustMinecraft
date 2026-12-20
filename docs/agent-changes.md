# Agent 改动与提交台账

每次独立改动对应一个提交；本文件记录提交标题、范围、行为变化和验证结果。

## 2026-12-21

### 新增独立空间实验区 space-lab — `4f74287`

- 范围：新增 `labs/space-lab` 独立包、窗口与离屏渲染器、CLI、边界测试和说明文档；根工作区登记新成员，根 README 增加入口，游戏运行时代码不变。
- 行为：`space-lab list` 列出 `skybox` 与 `terrain`；`capture` 无窗口输出 PNG，`view` 提供独立环绕相机；`skybox` 用光线映射验证太阳、昼夜配色、地平线和星空；`terrain` 直接调用 `mc_terrain::Terrain::generate_far_surface`，支持种子、世界高度、群系、持久度、扰动、尺寸和生成步长，并报告生成与建网耗时。
- 边界：`space-lab` 仅依赖 `mc-terrain` 与平台基础库，不依赖 `minecraft`；游戏也不依赖 `space-lab`。自动测试检查两边 Cargo 元数据，禁止新增向上或反向依赖。
- 验证：`cargo fmt -p space-lab -- --check`；`cargo test --locked --workspace` 共 296 通过、13 个原有基准/GPU 用例忽略，其中 `mc-terrain` 42、游戏 244、lab 单元 8、边界 2。NVIDIA RTX 3050 / Vulkan 固定 640×360 捕获成功：`skybox.png` 两轮 SHA-256 前缀均为 `fb9cbb281177c273`，午夜 `skybox-night.png` 为 `137f82ab23771d0b`；`terrain --seed 42 --size 1x --generation-step 4` 两轮均为 `fb7154ef3bb6d045`，4096 采样列、43964 顶点、21982 三角形。`view skybox` 与 `view terrain` 隐藏窗口启动 3 秒均保持运行并输出 GPU/控件日志。

### 提取确定性地形生成基础层 — `4b2bf96`

- 范围：新增零依赖库 `crates/mc-terrain`；迁移 `src/world/terrain` 的纯生成模块、噪声、方块表、坐标、列表面与二进制读写原语；游戏侧改为兼容门面和瓦片扩展 trait。
- 行为：生成算法、参数、列数据和缓存格式保持不变；`mc-terrain` 不访问 GPU、窗口、环境变量或文件系统，供游戏和后续独立实验区共同向下引用。
- 验证：`cargo check --offline --tests` 无警告；`cargo test --locked -p mc-terrain` 42 通过、2 个基准忽略；`cargo test --locked` 244 通过、11 个原有 GPU/基准用例忽略；冻结地形真值、区块体素、洞穴 LOD、植被与瓦片摘要测试均通过。

## 2026-12-20

### 天空盒远景云与近景 LOD — `407754b`

- 范围：`shaders/cloud.wgsl`、云系统渲染模块、着色器入口与捕获统计。
- 变化：最远云层进入天空盒片元；近景云团使用粗块 LOD 与云影，但通过 `NEAR_CLOUD_LOD_ENABLED = false` 暂时关闭。
- 验证：release 构建和固定机位离屏捕获；近景关闭时 `clusters=0`、`backdrop=true`、`draw_clusters=0`。

### 天气分级的大气透视与开关 — `507b311`

- 范围：远景大气参数、距离雾着色器、设置菜单、标题页设置与环境变量覆盖。
- 变化：移除地形高度密度；晴好天气只做远距离着色，恶劣天气增强消光与地平线软化；新增 `AERIAL PERSPECTIVE` 与 `MC_AERIAL_PERSPECTIVE`。
- 验证：`cargo test --locked render::sky::tests` 9 项通过；默认、关闭、薄雾三种固定机位捕获成功。

### 真实 24 小时昼夜与分钟步进 — `12271a2`

- 范围：昼夜时钟、渲染视觉时间、天气锋面速率、时间命令和说明文档。
- 变化：一天改为 86,400 秒；太阳、天空色、天气与云层周转每 60 秒取一次新状态；天气锋面按同一比例放慢；水面与植被继续使用连续时间。
- 验证：`cargo check --locked --tests`；时钟 2 项、时间命令 2 项、天空天气 9 项、太阳与阴影 6 项通过；release `--time noon` 实际捕获成功。

### 提交与协作规则 — `d90c90e`

- 范围：`AGENT.md`、本台账与云系统进度文档。
- 变化：要求每个独立改动立即单独提交，并记录范围、行为、验证和提交对应关系。

### 本地工具目录 — `392c403`

- 范围：`.gitignore`。
- 变化：忽略本机 `.serena/` 工作目录，避免工具元数据进入版本库。

### 远景云独立垂直结构与随机尺度云泡 — `adbffc1`

- 范围：仅 `shaders/cloud.wgsl` 远景云生成及对应云重构文档。
- 变化：用三组独立周期一维场生成宏观云团、底高和厚度；使用局部归一化高度实现底部宽羽化、顶部窄收边的非对称密度；Worley 特征点在完整格内随机偏移，半径按 0.55～1.65 缩放并带独立横纵比例；保留原有颜色、光照、遮挡/透射和 Rust 管线。
- 验证：`cargo build --release --locked`；晴空、关闭全局大气透视、仅天空盒远景的固定机位捕获成功；正午机位 `gpu_main_ms = 0.499`，近景云实例为 0。

### 说明文档与提交台账 — `b9854b5`

- 范围：`README.md`、`docs/agent-changes.md`。
- 变化：同步天气分级大气透视、24 小时昼夜与分钟步进的使用说明，并补记对应提交哈希。
