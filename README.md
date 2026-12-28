<p align="center"><img src="docs/assets/wreath-logo.webp" width="80" alt="知弈"></p>
<h1 align="center">知弈 rCore</h1>
<p align="center"><strong>面向多智能体协作的 RISC-V 操作系统内核</strong></p>
<p align="center">
  <a href="#核心特性">核心特性</a> · <a href="#系统架构">系统架构</a> · <a href="#快速开始">快速开始</a> · <a href="#实验结果">实验结果</a> · <a href="#开发文档">开发文档</a>
</p>

知弈 rCore 是基于 [rCore-Tutorial-v3](https://github.com/rcore-os/rCore-Tutorial-v3) 开发的 Rust 教学与研究项目。它将智能体的资源管理、权限控制、上下文共享和协作调度引入内核，在 QEMU 模拟的 64 位 RISC-V 平台上运行。

多个智能体共同执行任务时，进程数量会变化，任务之间会相互等待，部分数据需要共享。知弈用 **AgentDomain** 管理一组进程的资源，用 **Capability** 限定跨域访问，用 **Context Path** 保存可分支的执行记录。内核还能根据进程间的等待关系调整调度顺序。

仓库包含内核、用户态运行库、示例程序、OScode 工作台和实验工具。内核与示例程序可独立运行。需要大模型时，宿主机负责推理，Guest 内的用户程序通过 Bridge 获取决策并调用内核接口。

| 想做什么 | 从这里开始 |
| --- | --- |
| 本地启动系统，运行内核示例 | [快速开始](#快速开始) |
| 编写智能体程序，了解系统调用和权限 | [用户态运行库](user/src) · [共享 ABI](abi) · [工具接口](docs/KERNEL_TOOL_RUNTIME.md) |
| 接入模型，查看进程、文件和执行轨迹 | [OScode 工作台](host/oscode/README.md) |
| 复现调度、内存和查询实验 | [实验报告](docs/AGENT_P11_RESULTS.md) · [复现指南](docs/experiments/p11/RUNBOOK.md) |

## 核心特性

### 资源隔离与协作调度

- **按域分配 CPU 时间。** 调度器在域之间分配运行机会，再选择域内任务。一个团队增加工作进程时，仍按所在域的权重参与竞争。
- **跟踪等待依赖。** 进程等待指定回复时，内核可以沿依赖链传递调度优先级，让有能力解除等待的进程更早运行，并拒绝形成环路的请求。

### 受控共享与执行记录

- **细粒度授权。** 进程可以授予另一个实例对特定资源的访问权，限制操作范围和有效期，并主动撤销授权。实例标识用于区分复用同一 PID 的不同进程。
- **上下文分支。** Context Path 在配额内记录执行历史。多个分支可以共享同一份历史快照，修改时只复制涉及的页面。跨域读者可通过授权查看只读快照。
- **结构化工具调用。** 用户程序通过统一接口查询工具、提交参数和读取结果。内核校验调用权限，记录操作结果，便于追踪一次任务使用了哪些资源。

### 文件、事件与通信

- **AgentFS。** 文件支持类型、标签和关键词查询。持续查询允许订阅结果变化，版本化快照让协作进程核对它们读取的是否为同一版数据。
- **事件驱动执行。** 进程可以阻塞等待消息、文件变化或心跳。接收方可按发送实例和消息类型提取回复，避免取走其他任务的消息。

## 系统架构

```mermaid
flowchart TB
  subgraph host["宿主机 · 可选"]
    UI["OScode Web / Electron"]
    H["宿主服务 · 审批与推理路由"]
    L["模型服务"]
    UI <-->|HTTP / SSE| H
    H <-->|OpenAI API| L
  end
  subgraph guest["QEMU · RISC-V 64"]
    subgraph users["用户态"]
      SH["Shell · 示例与实验程序"]
      B["Guest Bridge · 团队管理"]
      A["智能体进程"]
      U["Rust 用户态运行库"]
      SH --> U
      B -->|创建与回收| A
      B --> U
      A --> U
    end
    subgraph kernel["rCore 内核"]
      K["系统调用与工具运行时"]
      D["AgentDomain<br/>资源管理与调度"]
      C["Capability<br/>授权与撤销"]
      P["Context Path<br/>快照与写时复制"]
      E["Agent Loop<br/>IPC 与事件等待"]
      F["AgentFS<br/>索引与持续查询"]
      K --> D
      K --> C
      K --> P
      K --> E
      K --> F
      F -->|变更通知| E
    end
    U <-->|共享 ABI| K
  end
  H <-->|AOB RPC v1 · TCP / UART| B
  classDef blue fill:#e3efff,stroke:#4176b4,color:#152f54
  classDef green fill:#ddf5ed,stroke:#22846e,color:#103e34
  classDef amber fill:#fff0da,stroke:#be7927,color:#583210
  class UI,H,L blue
  class SH,B,A,U green
  class K,D,C,P,E,F amber
```

**内核**负责调度、授权、内存与事件传递。**Guest 用户态**决定任务如何拆分和执行。**宿主机**提供交互界面和模型服务。离线示例与接入模型的任务共用同一套内核接口。

## 快速开始

### 启动内核

在 Linux 或 WSL2 中安装 Rustup、GNU Make 和 QEMU 7.0 或更高版本的 RISC-V 系统模拟器。仓库通过 [rust-toolchain.toml](rust-toolchain.toml) 声明编译目标和工具链组件。

```sh
git clone https://github.com/zongxi-Li/zhiyi-rCore.git
cd zhiyi-rCore
make -C os run QEMU_FORWARD=
```

看到 `Rust user shell` 和 `>>` 后，在 Guest 中任选一条命令运行。以下示例无需模型或 API 密钥。

| Guest 命令 | 观察重点 |
| --- | --- |
| `agent_fair` | 改变域权重，观察不同规模的进程组如何竞争 CPU |
| `agent_demo snapshot` | 创建上下文分支，验证跨域只读访问、租约到期和撤销 |
| `agent_demo incident` | 跟踪事件订阅、指定回复和依赖环检测，检查 `COLLAB_VERIFY` 与域释放结果 |

### 接入 OScode 工作台

OScode 提供 Web 和 Electron 两种界面。通过同一条 Bridge 连接，可以使用 Guest 终端、浏览文件、查看内核调用轨迹，并跟踪团队成员的创建与退出。

<details>
<summary>使用 Docker 和宿主机模型启动工作台</summary>

以下为 Windows PowerShell 示例。准备 Docker Desktop、Node.js 24 和 uv。本地模型服务应在回环地址提供免密的 OpenAI 兼容接口，且只列出一个模型。将 8080 替换为实际端口。

```powershell
docker build -t rcore-dev:latest .
docker build -t rcore-oscode-guest:patrol -f host/oscode/guest/Dockerfile .
cd host/oscode
npm ci
uv venv --python 3.14
uv pip install --require-hashes -r requirements.lock
npm run build
.\.venv\Scripts\python.exe host/main.py --team-demo 8080 --guest-image rcore-oscode-guest:patrol --browser
```

</details>

### 试用多智能体协作

Guest 根据任务目标从已注册的角色中选择成员。只读检索只需一个进程，生成报告则需要检索、复核、汇总和写入四个角色。每个角色拥有独立的权限域，管理器按依赖顺序创建进程并回收资源。

| 在 OScode 中输入 | 可观察的行为 |
| --- | --- |
| `/team 查找 scheduler 相关文件` | 检索进程返回候选文件 |
| `/team 检查 scheduler 相关文件中的告警` | 检索与复核进程通过 IPC 传递文件引用 |
| `/team-save 检查 scheduler 相关文件中的告警并保存报告` | 汇总结果，由独立进程写入新文件并回读核对 |
| `/team-watch-demo 演示 scheduler 告警巡检并保存报告` | 演示模式写入样本，观察告警触发组队、重复告警抑制和资源回收 |

![OScode 协作面板展示团队成员、消息回执和资源释放状态](host/oscode/output/playwright/patrol-2.png)

巡检演示每次最多监听 120 秒、触发两轮组队。已有文件的监听方式、记录大小限制和故障恢复策略见[团队协作指南](docs/bridge/P12_TEAM.md)。

### 自动验收

在上述 host/oscode 目录中执行。默认使用真实 QEMU 和模拟模型回复，验证时无需启动模型服务。

```powershell
.\.venv\Scripts\python.exe scripts/verify_p12.py --image rcore-oscode-guest:patrol
.\.venv\Scripts\python.exe scripts/verify_team.py --image rcore-oscode-guest:patrol
.\.venv\Scripts\python.exe scripts/verify_patrol.py
```

最后一条可加 `--local-model-port 8080` 接入真实模型，或加 `--check-expiry` 等待监听自行到期。

## 实验结果

P11 在单 hart RV64 QEMU 上使用 10 个配对启动块评估内核机制。下表记录固定负载的结果，未测量宿主模型的推理速度。

| 实验 | 结果 |
| --- | --- |
| 指定回复等待链，8 跳、8 名干扰者 | 开启调度继承后，等待时间中位数从 140.08 ms 降至 79.16 ms |
| Context Path 分支，父路径 8 页、4 分支各改 1 页 | 写时复制将占用从 40 帧降至 12 帧 |
| 单读者持续查询 | 每次更新的完整查询从 1 次降至 0 次，尚未证实总时延收益 |
| 完整巡检，三项机制同时开启 | 并行批次配对降幅 12.81%，串行复测为 3.92%，幅度受排程影响 |

[实验报告与置信区间](docs/AGENT_P11_RESULTS.md) · [复现步骤](docs/experiments/p11/RUNBOOK.md) · [数据与图表](docs/experiments/p11/results/52841a889272/REPORT.md)

## 开发文档

- [内核架构](docs/AGENT_OS_ARCHITECTURE.md) · [安全模型](docs/AGENT_SECURITY_MODEL.md) · [AgentFS](docs/AGENT_FILE_SYSTEM.md)
- [协作运行时](docs/AGENT_COLLABORATION_RUNTIME.md) · [事件循环](docs/AGENT_LOOP_RUNTIME.md) · [上下文路径](docs/AGENT_CONTEXT_DESIGN.md)
- [Guest Bridge](docs/bridge/GUEST_BRIDGE_IMPLEMENTATION.md) · [宿主推理](docs/bridge/P12_INFERENCE.md) · [组队与生命周期](docs/bridge/P12_TEAM.md)

## 许可与致谢

本项目基于 [rCore-Tutorial-v3](https://github.com/rcore-os/rCore-Tutorial-v3)，使用 [GNU GPL v3](LICENSE)。感谢 rCore 社区提供教学内核和[中文教程](https://rcore-os.github.io/rCore-Tutorial-Book-v3/)。
