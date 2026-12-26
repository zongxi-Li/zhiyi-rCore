<p align="center">
  <img src="docs/assets/wreath-logo.webp" width="192" alt="知弈花环标志">
</p>

<h1 align="center">知弈 rCore</h1>

<p align="center">
  <strong>面向 Agent 的 RISC-V 教学操作系统扩展</strong><br>
  Agent 在 QEMU Guest 内运行，通过结构化接口使用内核管理的进程、文件、上下文与事件。
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Kernel-rCore-6658dc?style=for-the-badge" alt="Kernel rCore">
  <img src="https://img.shields.io/badge/Platform-RISC--V%2064-1565c0?style=for-the-badge" alt="Platform RISC-V 64">
  <a href="#验收与实验"><img src="https://img.shields.io/badge/Verification-QEMU-168354?style=for-the-badge" alt="Verification QEMU"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPLv3-0078ae?style=for-the-badge" alt="License GNU GPL v3"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-stable-994b30?style=flat-square&amp;logo=rust" alt="Rust stable">
  <img src="https://img.shields.io/badge/QEMU-7%2B-bf590e?style=flat-square" alt="QEMU 7+">
  <a href="#接入知弈"><img src="https://img.shields.io/badge/Bridge-AOB%20RPC%20v1-176d86?style=flat-square" alt="Bridge AOB RPC v1"></a>
  <a href="#内核机制"><img src="https://img.shields.io/badge/Access-Capability-8445a8?style=flat-square" alt="Access via Capability"></a>
</p>

<p align="center">
  <a href="#快速开始">快速开始</a> ·
  <a href="#内核机制">内核机制</a> ·
  <a href="#系统架构">系统架构</a> ·
  <a href="#接入知弈">接入知弈</a> ·
  <a href="#验收与实验">验收与实验</a> ·
  <a href="#文档">文档</a>
</p>

知弈 rCore 基于 rCore-Tutorial-v3，在 RISC-V 64 位 Guest 中为 Agent 增加进程身份、结构化工具调用、受配额约束的记忆路径、按属性查找文件以及事件驱动的等待。Guest 用户程序负责选择工具和制定任务策略，内核负责权限、配额、调度和操作记录。项目对应教学操作系统赛题中的 Agent-OS 内核扩展，提供可离线运行的 Guest 程序和可复现的性能对照。

## 快速开始

需要 Linux 或 WSL2、Rustup、GNU Make 和 `qemu-system-riscv64` 7.0 或更新版本。Python 3 用于自动验收和开发时热重载。仓库的 `rust-toolchain.toml` 声明 Rust stable、RV64 编译目标和所需组件，Makefile 会按需准备工具链组件和 `cargo-binutils`。

~~~sh
git clone https://github.com/zongxi-Li/zhiyi-rCore.git
cd zhiyi-rCore
make -C os run QEMU_FORWARD=
~~~

看到 `Rust user shell` 和 `>>` 后，在 **Guest Shell** 中输入程序名。以下演示可以独立运行，无需模型账号或 API 密钥。

| Guest 命令 | 观察什么 |
| --- | --- |
| `agent_demo incident` | 故障订阅、共享分支、指定回复、依赖环拒绝与溢出恢复。核对 `COLLAB_VERIFY` 和域释放状态。 |
| `agent_fair` | 两个不同规模的 AgentDomain 和普通进程组竞争 CPU，运行中调整权重。 |
| `agent_demo snapshot` | 历史 Path 分支、跨域只读视图、租约失效与主动撤销。 |
| `agent_demo scale` | 1–64 个观察者、最多 16 个同条件订阅及退出清理。 |
| `agent_demo knowledge` | Explorer 通过属性和内容关键词查找文件，Worker 读取并处理内容，Auditor 回读报告，Coordinator 汇总结果。 |
| `agent_demo loop` | Monitor 等待指定文件的变更并接收心跳。关注 `LOOP_IDLE_COMPARE`、`LOOP_TRACE file_changed` 与 `LOOP_TRACE heartbeat`。 |
| `agent_demo lease` | 跨 Domain Worker 通过限时只读授权读取文件。比较有效读取、写入拒绝和到期拒绝。 |

每个演示正常结束时，检查 `exit=0 domain_release=0`。日常开发可以使用 `make -C os watch` 自动构建和重启。`run` 会重新打包文件系统，`watch` 使用临时磁盘，需要复用同一份磁盘时使用 `make -C os run-existing`。

## 独立 OScode 工作台

本仓库提供共用的 Web 和 Electron 界面。Windows 便携包启动本地宿主服务与独立的 rCore Guest，提供 Guest 终端、文件预览、巡检和内核轨迹。配置模型后可在对话中调用 Guest 工具。[OScode 运行与构建](host/oscode/README.md)

## 内核机制

| 机制 | rCore 内核承担的职责 |
| --- | --- |
| **Agent 进程与 AgentDomain** | 管理进程身份、实例、Domain 代次、Context 映射及终态回收。 |
| **结构化工具调用** | 内核注册工具并校验请求参数，返回结构化结果、错误码和 Context Path 序号。 |
| **Context Path 与 Working Context** | 内核维护受配额约束的审计路径、版本、回溯和 FIFO。Guest 用户态可直接读取路径映射，并在独立可写的 Working Context 中管理缓存。Path 可从历史快照分支，也可按租约授权跨域只读访问。 |
| **受保护文件与 Capability** | 文件支持属性与有界内容摘要查询。租约和撤销由内核检查，授权绑定具体文件及 Agent 实例。 |
| **Agent Loop 与 IPC** | 心跳、消息和指定文件变更可以唤醒阻塞中的 Agent。默认按域权重分配 CPU，同组内交替调度普通和优先队列。 |
| **内核执行凭证** | 关联进程实例、Domain 代次、文件版本、工具记录和唤醒轨迹，支持按授权范围核查实际操作。 |

## 系统架构

```mermaid
flowchart TB
    HOST["Windows 宿主 · 知弈 OScode<br/>聊天、审批、模型交互与结果展示"]

    subgraph VM["QEMU · RISC-V 64 Guest"]
        subgraph USER["Guest 用户态"]
            BRIDGE["AOB Bridge<br/>请求解析与结果回传"]
            SHELL["Guest Shell<br/>命令执行"]
            AGENT["Guest Agent<br/>任务策略与 Working Context"]
            BRIDGE <-->|"Guest 管道"| SHELL
        end

        subgraph KERNEL["rCore 内核态"]
            ABI["系统调用与结构化工具入口"]
            PROC["进程与调度<br/>AgentDomain、IPC、事件等待与唤醒"]
            DATA["文件与权限<br/>Easy-FS、属性索引、Capability"]
            CTX["上下文与凭证<br/>Context Path、配额、操作记录"]
            ABI --> PROC
            ABI --> DATA
            ABI --> CTX
        end

        BRIDGE <-->|"工具请求与回执"| ABI
        SHELL -->|"进程与文件系统调用"| ABI
        AGENT <-->|"工具结果与事件通知"| ABI
    end

    HOST <-->|"AOB RPC v1 · TCP 串口"| BRIDGE

    classDef host fill:#e0eaff,stroke:#4667a6,color:#142943,stroke-width:2px
    classDef guest fill:#dff3ec,stroke:#327e69,color:#123d33,stroke-width:1.5px
    classDef api fill:#fff0d2,stroke:#a8681b,color:#4a2c06,stroke-width:2px
    classDef kernel fill:#efe6fa,stroke:#76559c,color:#302046,stroke-width:1.5px
    class HOST host
    class BRIDGE,SHELL,AGENT guest
    class ABI api
    class PROC,DATA,CTX kernel
    style VM fill:#f3f6fb,stroke:#77859a,color:#23354e
    style USER fill:#edf8f3,stroke:#71a08e,color:#163e33
    style KERNEL fill:#f7f1fb,stroke:#a78abf,color:#39264e
```

知弈宿主侧的 ACG 负责语义规划和工作流编排，rCore 提供 Guest Agent 的操作系统机制。Guest Shell、文件读写和本仓库的演示程序都在 Guest 中执行。详细的信任边界、内存映射和内核接口见架构文档。[AgentOS 内核架构](docs/AGENT_OS_ARCHITECTURE.md)

## 接入知弈

在 rCore 仓库根目录启动专用的 AOB Bridge 模式：

~~~sh
make -C os run OSCODE=1 QEMU_FORWARD=
~~~

Bridge 模式默认在 QEMU 所在环境监听 `127.0.0.1:4321`，监听开发模式 `make -C os watch OSCODE=1` 默认使用 `4322`。将知弈的 `RCORE_KERNEL_BRIDGE_ENABLED` 设为 `true`，并按实际可访问的地址设置 `RCORE_KERNEL_BRIDGE_HOST` 和 `RCORE_KERNEL_BRIDGE_PORT`。在知弈 OScode 选择 **rCore Guest**。若从另一环境访问，例如 Windows 到容器，请按集成文档配置本地端口映射。

也可以在 QEMU 所在环境使用 `nc 127.0.0.1 4321`，按协议依次执行 `system.hello` 和 `agent.bind`。一个 Guest 启动周期绑定一个 AOB Session。重启后重新握手和绑定。模型 API 与密钥由宿主运行时管理。[知弈 AgentOS](https://github.com/zongxi-Li/zhiyi-AgentOS-2026) · [运行与集成](docs/AGENT_OS_INTEGRATION.md) · [AOB 协议与联调示例](docs/bridge/GUEST_BRIDGE_IMPLEMENTATION.md)

## 验收与实验

先运行结构化工具和 Context Path 定向回归。命令在宿主终端执行，脚本自动启动 QEMU 并保存日志。

~~~sh
python3 os/scripts/agent-phase1-verify.py --mode foundation --repeats 3
python3 os/scripts/agent-phase1-verify.py --mode context --repeats 3
~~~

| 实验 | QEMU 实测结果 | 条件 |
| --- | --- | --- |
| 文件属性索引 | 内核全量扫描 **0.650 ms**，索引查询 **0.075 ms** | 1,024 个文件，命中 1 条，完整查询的中位数 |
| Context Path 读取 | 按序号查询 **36.45 μs/节点**，直接读取稳定映射 **0.34 μs/节点** | 128 节点，计时期间路径无写入 |
| 按文件唤醒 | 用户态集中分发 **2.48 次调度/报告**，内核按文件过滤 **1.08 次/报告** | 16 个巡检 Agent，每批 20 次额外写入 |
| 文件 Capability | 同一进程持只读句柄读取的配对开销中位数 **+1.95 μs/次** | 同一文件、同一工具，每组各 1,024 次读取，共 12 对 |
| 结构化 IPC | 等待队列管道 **1.00 次调度/消息、P95 4 ms**，Agent IPC **1.02 次/消息、P95 5 ms** | 16 个接收 Agent，同域、有间隔的点对点消息 |

管理员综合演示的实验程序通过文件事件和心跳触发巡检，每轮完成系统查询、文件检索、报告写入及上一轮上下文回读。独立启动 3 次，共 18 轮全部通过。实验程序、原始日志、数据和边界随知弈仓库归档。[六项赛题验收与完整实验](https://github.com/zongxi-Li/zhiyi-AgentOS-2026/blob/a9dfaeb51c1397f0adfe5cd3d11e0924552dd1b7/papers/architecture/rcore_experiments/README.md)

当前主线的 Bridge 集成验收曾出现授权创建无应答、后续对账超时，以及监视恢复调度计数偶发波动。内核独立实验与宿主集成验收使用各自的测试入口。Loop 脚本已改为核对空闲对照、无关写入过滤和两类唤醒。[验收矩阵](docs/ACCEPTANCE_MATRIX_2026-12-06.md)

## 文档

| 主题 | 入口 |
| --- | --- |
| 架构与安全边界 | [内核架构](docs/AGENT_OS_ARCHITECTURE.md) · [安全模型](docs/AGENT_SECURITY_MODEL.md) |
| 进程与上下文 | [AgentDomain](docs/AGENT_DOMAIN_PHASE2.md) · [Context 地址空间](docs/AGENT_CONTEXT_DESIGN.md) · [Context Path](docs/CONTEXT_PATH_DESIGN.md) |
| 工具与文件 | [结构化工具 ABI](docs/KERNEL_TOOL_RUNTIME.md) · [Agent 文件系统](docs/AGENT_FILE_SYSTEM.md) · [Capability](docs/AGENT_CAPABILITY_P3.md) |
| 多智能体协作 | [域调度、快照授权与规模实验](docs/AGENT_COLLABORATION_V2.md) · [第一阶段 ABI 与对照](docs/AGENT_COLLABORATION_RUNTIME.md) · [分阶段方案](docs/AGENT_COLLABORATION_PLAN.md) |
| 事件与调度 | [Agent Loop、IPC 与优先级](docs/AGENT_LOOP_RUNTIME.md) |
| 开发入口 | [内核源码](os/src/) · [用户态程序](user/src/bin/) · [共享 ABI](abi/) · [开发容器](Dockerfile) |

## 许可证与致谢

本仓库使用 [GNU GPL v3](LICENSE)。项目基于 [rCore-Tutorial-v3](https://github.com/rcore-os/rCore-Tutorial-v3)，感谢 rCore 社区提供教学内核、章节代码和教程。[rCore-Tutorial 中文教程](https://rcore-os.github.io/rCore-Tutorial-Book-v3/)
