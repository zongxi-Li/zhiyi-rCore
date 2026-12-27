# 2026 Agent-OS 调研与实验入口

检索日期：2026-12-24。项目基线：`1399d03`。本文区分官方标准、往届获奖实现、项目自测和历史实验，不将它们混为同一成绩。

## 首要结论：确认赛道和赛题编号

官方 [2026 信息仓库](https://github.com/oscomp/os-competition-info) 将比赛分为内核实现与功能设计两个赛道。当前项目描述的六项任务是 Agent 进程、结构化交互、Context Path、属性与内容查询、Agent Loop、管理员综合场景；目前本仓库没有保存其官方题目编号和原始任务书。

官方 [2026 内核决赛测例](https://github.com/oscomp/testsuits-for-oskernel/tree/final-2026) 则为 **CAgent + BuildStorm**。它要求 glibc 用户态、动态链接、复杂 Linux 兼容软件和多核编译环境。当前单 hart / Easy-FS / 自有 Guest ABI 的 rCore 扩展不能据六项自测宣称满足该赛道。应先确认报名的是哪一道功能挑战题，或明确计划向内核赛道迁移。

功能赛道的[官方入口](https://github.com/oscomp/oscomp-track2)将评分方式链接到[技术方案](https://shimo.im/docs/Wr3DVevExDc8wDkJ)，报名与奖项链接到[章程](https://shimo.im/docs/N2A1M8vV47cJP5AD/)。在取得可读的当前版本前，不杜撰评分权重。未核实到 2026 同题获奖名单；以下对标作品来自官方 2021—2025 获奖汇总。

## 已核实的相关获奖实现

获奖身份来源：[功能赛道清单](https://github.com/oscomp/os-competition-info/blob/main/os-funtion-winners.md)、[内核赛道清单](https://github.com/oscomp/os-competition-info/blob/main/os-kernel-winners.md)。清单用于证明奖项，项目 README 用于理解实现；两者不是独立性能复现实验。

| 项目 | 已核实奖项 | 实现、数据与评测 | 可借鉴内容及边界 |
|---|---|---|---|
| [KFC-agent](https://github.com/oscomp/first-prize-osf2025-LLM-based-kdump-analysis) | 2025 功能赛道一等奖，黑天鹅，proj352 | Linux 源码环境、多轮工具工作流、调用关系、planner、memory；279 条 kbench 数据；评估定位、编译、执行正确率及 pass@k、成本 | 借鉴执行验证、消融、轨迹归档。不是裸机 Agent-OS，不能直接搬用其分数比较。本次已下载 README、evaluation/readme.md 及完整 kbench，并核验上游哈希。 |
| [BoesFS](https://github.com/oscomp/first-prize-osf2023-BoesFS) | 2023 功能赛道一等奖，proj201 | eBPF + 堆叠文件系统 + 细粒度访问控制；项目 Code/test；filebench 和源码压缩/解压/编译负载 | 借鉴权限矩阵、策略变化、隔离与开销同时报告。README 自报约 5%—7% 开销，依赖 Linux，不是本项目的测量值。 |
| [Eunomia](https://github.com/oscomp/first-prize-osf2022-Eunomia) | 2022 功能赛道一等奖，对应 proj118 的归档 | eBPF 容器监控、Prometheus/Grafana；OpenResty 请求负载 | 借鉴内核过滤、事件身份关联和观测开销。不能直接在当前 rCore 运行 Linux eBPF 工具链。 |
| [Titanix](https://github.com/greenhandzpx/Titanix) | 2023 内核赛道一等奖 | Rust/RV64、多核、动态链接、FAT32/VFS；busybox、libc、lmbench、unixbench 等 | 如果目标是 CAgent/BuildStorm，借鉴兼容层、文件系统、动态链接及多核路线，而非单纯增加 Agent 演示。 |
| [Maturin](https://github.com/scPointer/maturin) | 2022 内核赛道一等奖 | Rust 多核内核；libc、busybox、lua、lmbench 测例；依赖与离线镜像组织 | 借鉴离线构建、测试镜像切换、兼容性修复日志与文档组织。 |

## 已获取的公开测试材料与使用方式

`sources/` 为本机归档，默认不提交二进制、网页和第三方源码。清单 JSON 中记录完整 URL；`collect_sources.py` 为每个成功下载记录 UTC 时间、SHA-256 和字节数，失败记录保留状态。远程默认分支可能变化，正式实验还需冻结 commit SHA 与许可证。

| 材料 | 本次已获取 | 评估口径 | 对当前 rCore 的适用性 |
|---|---|---|---|
| 官方 `final-2026` | README、CAgent 测试脚本及 judge、BuildStorm 测试脚本 | CAgent 成功验证及时间奖励；BuildStorm 编译成功、相对 Linux 基线时间、设计文档 | 官方内核赛道；当前尚不兼容所需 glibc/Debian 用户态。 |
| [AgentBench OS](https://github.com/THUDM/AgentBench) | README、OS 配置、评估器、`data/os_interaction/data/dev.json`（26 项）、LICENSE | 独立评估器验证最终答案或环境状态，按任务成功比例汇总 | 可在 Linux Host 参考运行；移植子集必须单独命名，不可称原版 AgentBench 成绩。Dev 含期望结果，不得暴露给模型作为测试答案。 |
| [Terminal-Bench](https://github.com/laude-institute/terminal-bench) | 官方 README 与任务格式说明；未宣称已下载完整任务集 | 每题 instruction、环境、oracle solution、独立 tests；冻结数据集版本与 harness | 参考独立验收和任务封装；当前 Guest 缺 Bash/Linux 软件栈。2.0 使用 Harbor，不能混用旧版榜单。 |
| [AIOS](https://github.com/agiresearch/AIOS) | 官方 README | 上层 Agent 资源管理/调度参考 | 是技术对照，不是已核实的本赛事获奖实现，也不是裸机 OS。 |
| [OSWorld](https://github.com/xlang-ai/OSWorld) | 官方 README | 桌面环境的状态验收 | GUI 评测与本项目内核机制距离较远，暂不作为主要指标。 |
| 本项目原有实验 | [固定归档](https://github.com/zongxi-Li/zhiyi-AgentOS-2026/tree/a9dfaeb51c1397f0adfe5cd3d11e0924552dd1b7/papers/architecture/rcore_experiments) README 已获取 | QEMU 内核计时、权限负向矩阵、上下文校验、多 Agent 报告正文回读 | 属历史证据；不能写成本次当前版本实测。完整 CSV/日志应按文件清单下载后再计算。 |

KFC-agent 整理的数据入口：[kbench.parquet](https://huggingface.co/datasets/qyh-qyh-qyh/kbench/blob/main/kbench.parquet)。它是 Linux 内核崩溃修复数据，不是本项目六项任务的官方测试集。本次已下载完整文件：**171,394,091 字节**，SHA-256 `b976436ffde19f2a11aac4b5bda19313fe26f63622d4476485455e48ea69de9b`，与上游 LFS 一致。数据卡许可 **CC-BY-SA-4.0**。另外取得 10 行公开预览，包含 base_commit、crash report、讨论、patch、修改文件、reproducer、kernel config 等字段。含参考补丁，必须与测试时模型可见输入分离。下载成功不代表完成数据全量评测。

## 官方内核赛道评分的已知事实

- CAgent 与 BuildStorm 名义各 200 分，各折算占决赛 50 分。
- CAgent：4 个 Easy、5 个 Medium、1 个 Hard；成功才给基础分，用时严格小于超时一半且大于 0 时增加基础分 10%。测试会启动本地 `simple_llm_server` 与 `agent_lite`，不等同于自行选择外部模型的自然语言巡检。
- 已下载 CAgent judge 的基础权重合计 181，全时间奖励时合计 **199.1**；README 有 Hard 总分与名义 200 分不一致之处。应冻结 judge、保存原始记录并向主办方核对，不能自行改成满分 200。
- BuildStorm：环境验证 20 分，主编译成功 40 分、时间分最高 120 分、设计文档 20 分。时间分公式 `120 * clamp((2B - t) / B, 0, 1)`，B 为同机同镜像同 QEMU 配置 Linux 基线。README 要求 `-smp 8 -m 8G` 与不少于 8 个物理核，计时只覆盖规定编译命令。
- 参考 judge 核数常量实际为 RV64=8、LoongArch64=12，与 README 泛称 8 核存在差异。judge 自检基线为 1616.09s / 1985.21s，并注明正式平台可不同；不能用 README 示例 400s 代替实测基线。
- 两架构为 RISC-V64 与 LoongArch64；沿用通过初赛的要求。当前项目并未满足这些兼容性与硬件覆盖要求。

## 后续入口

- [实验组织与结论口径](EXPERIMENT_PLAN.md)
- [本地完整运行路线](LOCAL_RUN.md)
- 下载：`python docs/research/2026-agent-os/collect_sources.py docs/research/2026-agent-os/official.json --proxy http://127.0.0.1:7897`；其他清单同理。

本调研的公开搜索结果曾出现明显不相关页面，已排除其内容作为事实依据；仅使用可核对的官方仓库、项目原始文档和实际取得的测例文件。部分 GitHub API 请求返回 403，部分网页/TLS 请求失败，这些均应保留在下载记录中。

## 本次历史日志重算

已下载 `extended-monitor.log`，独立统计器核对 **224 轮、56 组、6,496 份报告**的输入/输出关联、分组和调度计数。缺失报告、重复报告和缺失成功退出标记的损坏日志均被拒绝。

16 Agent、每批 20 次额外写入：

| 方法 | 调度/报告中位数 | 报告 P95 | 有效报告/秒中位数 |
|---|---:|---:|---:|
| 同域订阅、各自过滤 | 21.8984 | 172 ms | 66.3706 |
| 同域订阅、集中分发 | 2.4766 | 179 ms | 74.0553 |
| 内核按文件过滤 | 1.0781 | 136 ms | 73.9147 |

此档内核过滤相对集中分发减少约 **56.5% 调度**，P95 下降约 **24.0%**，吞吐基本持平。其他负载请同时阅读 [56 组 CSV](archived-inspection-summary.csv)。本次为**历史日志重算**，不是当前源码重新执行 Guest；正文正确性依赖旧 Guest 的 verified 记录，没有重建旧磁盘独立回读每份报告。见 [重算摘要](archived-inspection-summary.json)、[上游版本](upstream-revisions.json)、[来源索引](evidence-index.json)。
