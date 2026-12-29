# 自动化装置：控制信号怎样跨越运动和休眠

**资料收集** · [外部资料与技术参考](README.md) · 相关：[按需模拟](../design/simulation-scheduling.md) · [红石](../design/redstone.md) · [局部格网](../design/voxel-spaces.md)

要回答的问题：一台可移动机器在何时接收命令、报告实际结果、唤醒相关对象？这里只提炼公开文档描述的机制，不移植源码或资产，不选物理库，不推断外部项目的内部调度顺序。以下均为**备选收集**，没有实验结论。

## Create（机械动力）：控制端、传动端与测量端

来源：[项目说明与许可](https://modrinth.com/mod/create)（Create Mod License）。旧版项目 Wiki 用于了解玩法，官方 Wiki 的外设页用于核对可观测量，不将外设接口当成普通红石线能直接承载的数据。

| 文档 | 可核对的机制 | 对本项目提出的问题 |
| --- | --- | --- |
| [Generate and Convey](https://github.com/Creators-of-Create/Create/wiki/Generate-and-Convey) · [Changing Gears](https://github.com/Creators-of-Create/Create/wiki/Changing-Gears) | 同样是接收红石，离合器切断旋转传递，换向器改变方向，可调传动能用模拟量改变传动比 | 假如把控制值直接当转速，切断动力源后，什么在驱动负载？ |
| [Rotational Speed Controller](https://wiki.createmod.net/users/cc-tweaked-integration/rotational-speed-controller) · [Speedometer](https://wiki.createmod.net/users/cc-tweaked-integration/speedometer) | 目标转速和实际转速可分别读取，单位是 RPM；实际转速改变可产生通知 | 目标不变而轴速越过阈值时，能否只唤醒接收检测信号的设备？ |
| [Stress Units, Capacity and Impact](https://github.com/Creators-of-Create/Create/wiki/Stress-Units,-Capacity-and-Impact) · [Stressometer](https://wiki.createmod.net/users/cc-tweaked-integration/stressometer) | 用简化的容量与负载描述网络，超载会影响整个网络；仪表能报告负载、容量和过载变化 | 从轴上卸掉一台机器，远端机器可能恢复；不相连的同段机器不必参与。这里不采用其应力单位或平衡表 |
| [Moving Contraptions](https://github.com/Creators-of-Create/Create/wiki/Moving-Contraptions) · [Sequenced Gearshift](https://wiki.createmod.net/users/cc-tweaked-integration/sequenced-gearshift) | 动力活塞能有多格行程；定角转动、定距移动与运行状态分开表达 | 收到一次命令不等于已经到位。中途失去动力、搬运、存档时，剩余行程不能丢失 |

最小对照：保持激活信号不变，先断轴再接回。分别记录端口状态、实测转速、到位信号和被唤醒的设备。再把普通接收端的输入从 15 降到 1，确认不重复触发、不改变机械能力。

## Create Aeronautics（航空学）与 Sable：载具上的反馈

- [Simulated Team 项目说明](https://modrinth.com/mod/create-aeronautics)（Simulated Project License）区分组装、红石与交互工具，以及热气、螺旋桨等飞行部件。由此可分别检验激活信号与运动结果，不要求先确定完整气动模型。
- [1.3.0 发布说明](https://modrinth.com/mod/create-aeronautics/version/w7zlLnea)涉及高度、速度、光学传感器，列出解体后仍更新轴承目标、刹车读取错误方向以及活动部件被不当搬运的问题。[1.3.3 发布说明](https://modrinth.com/mod/create-aeronautics/version/demX2roU)还记录了重载时轴承约束丢失的修复。由此选取转向、解体和重开作为反例，不能据此推断其采样频率、控制律或传感器量程。
- [RyanHCode · Sable 项目说明](https://github.com/ryanhcode/sable/blob/main/README.md)（PolyForm Shield 1.0.0）描述了保有区块、实体和方块实体、同时有独立位置和朝向的子空间。对应本项目的局部格网：内部接线用局部坐标，传感器按声明的参考系测量。

最小对照：保持世界速度方向不变，旋转载具，让前向速度读数改变而接线不变；然后只移动船内触点，接线应变。对接、脱离、换船后，旧连接的未达信号不能串到新船。

## 何时可以不算

- [SimPy · Time and Scheduling](https://simpy.readthedocs.io/en/latest/topical_guides/time_and_scheduling.html)：按事件时间取最早工作，同一时刻按递增事件号排队。只借鉴按期唤醒；本项目同一时刻的多源变化要先合并再采样，不让队列先后决定哪台活塞抢到方块。
- [Dimforge · Rapier 的休眠](https://rapier.rs/docs/user_guides/rust/rigid_body_sleeping/)与[活动刚体管理](https://www.rapier.rs/docs/user_guides/rust/simulation_structures/)：静止刚体可以退出逐步积分，接触、关节或明确施力可唤醒它。刚体休眠不表示所在格网的定时器也停走。

最小对照：静止平台上的到期事件只点亮指示灯时，船体仍可休眠；同一步若改为启动推进器，物理更新必须能被唤醒。对照持续逐步计算得到的事件序列，不能仅比较最终位置。
