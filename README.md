<p align="center"><img src="docs/assets/wreath-logo.webp" width="108" alt="知弈"></p>

# 知弈 rCore

**在 RISC-V 操作系统里，让一条文件告警触发一支临时智能体团队。**

知弈基于 rCore-Tutorial-v3。大模型运行在宿主机，通过 Bridge 为 Guest 中的角色提供决策。rCore 将角色落实为可调度的进程，为每个角色创建独立的 AgentDomain，控制文件访问和消息传递，并在任务结束后回收资源。

[系统架构](#系统架构) · [运行演示](#运行演示) · [实验结果](#实验结果) · [开发文档](#开发文档)

## 一句话演示

在 OScode 中发送以下指令，确认一次审批。

> /team-watch-demo 演示 scheduler 告警巡检并保存报告

宿主程序在临时 Guest 内新建样本并依次写入状态。监听进程等待内核文件事件，Guest 根据实际读到的版本决定是否允许组队。工作台可以分别打开两次任务的报告。

| 文件版本 | 观察到的状态 | 发生了什么 |
| --- | --- | --- |
| v2 → v3 | 正常 → 正常 | 监听进程等待，无团队运行 |
| v4 | 首次告警 | 检索和复核进程交换文件引用，随后汇总、写入并回读报告 |
| v5 | 重复告警 | 第一支团队已释放，监听仍在，不重复写报告 |
| v6 → v7 | 恢复 → 再次告警 | 创建新团队，生成第二份报告，回收监听进程 |

![OScode 协作页显示两轮团队、进程实例、IPC 回执与资源释放状态](host/oscode/output/playwright/patrol-2.png)

[第一轮团队](host/oscode/output/playwright/patrol-1.png) · [查看报告内容](host/oscode/output/playwright/patrol-report.png) · [演示与异常处理](docs/bridge/P12_TEAM.md)

## 系统架构

```mermaid
flowchart TB
  subgraph H["宿主机 · Host"]
    UI["OScode Web / Electron<br/>任务 · 审批 · 执行轨迹"]
    GW["Python 服务<br/>推理路由 · 参数校验"]
    LLM["大模型服务<br/>目标选择 · 角色决策"]
    UI <-->|HTTP / SSE| GW
    GW <-->|Chat Completions| LLM
  end
  subgraph U["QEMU · RV64 Guest 用户态"]
    B["OScode Bridge<br/>任务依赖 · 版本校验 · 生命周期"]
    W["常驻监听进程<br/>告警与恢复"]
    S["检索"]
    A["复核"]
    R["汇总"]
    F["写入"]
    W -->|版本与状态| B
    B -->|启动| S
    B -->|授予只读权限| A
    S -->|跨域 IPC| A
    A -->|复核回执| B
    B -->|检查点| R
    R -->|统计结果| B
    B -->|新报告写权限| F
  end
  subgraph K["rCore 内核"]
    E["Agent Loop<br/>事件订阅与唤醒"]
    D["AgentDomain<br/>进程隔离与调度"]
    C["Capability<br/>授权与租约"]
    FS["AgentFS<br/>文件版本与快照"]
    FS -->|FILE_CHANGED| E
  end
  GW <-->|AOB RPC v1 · TCP / UART| B
  E -->|唤醒| W
  B -->|创建与释放| D
  B -->|签发授权| C
  A -->|读取快照| FS
  F -->|写入报告| FS
  classDef host fill:#e3efff,stroke:#4176b4,color:#152f54
  classDef guest fill:#ddf5ed,stroke:#22846e,color:#103e34
  classDef kernel fill:#fff0da,stroke:#be7927,color:#583210
  class UI,GW,LLM host
  class W,B,S,A,R,F guest
  class E,D,C,FS kernel
```

图中展示巡检报告的执行路径。角色及其依赖预先注册在 Guest 中，管理器从目标反推所需角色。检索与复核先启动，二者退出后才启动汇总，最后由写入进程生成文件。模型不能直接指定可执行程序、PID 或授权范围。

| 任务 | 按需创建的角色 |
| --- | --- |
| `/team 查找 scheduler 相关文件` | 检索 |
| `/team 检查 scheduler 相关文件中的告警` | 检索、复核 |
| `/team 检查 scheduler 相关文件并汇总告警数量` | 检索、复核、汇总 |
| `/team-save 检查 scheduler 相关文件中的告警并保存报告` | 检索、复核、汇总、写入 |

**使用已有文件**时发送 `/team-watch alpha scheduler`，由其他程序更新 alpha。一次监听最长 120 秒，最多触发两次组队，仅判断不超过 72 字节的完整记录。并发写入可能合并为最新版本。当前每个 Guest 同时支持一个巡检监听和一支团队。

## 运行演示

### 不接模型，直接体验内核

在 Linux 或 WSL2 中准备 Rustup、GNU Make 和 QEMU 7+ 的 RISC-V 系统模拟器。在仓库根目录运行以下命令。

```sh
make -C os run QEMU_FORWARD=
```

出现 `Rust user shell` 后输入 `agent_demo incident`，观察文件订阅、上下文分支、指定回复和依赖环拒绝。检查 `COLLAB_VERIFY` 与 `exit=0 domain_release=0`。也可用 `agent_fair` 观察调度权重变化，或用 `agent_demo snapshot` 验证跨域只读视图和授权撤销。

### 用宿主模型运行完整工作台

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

打开“协作”，选择“演示告警触发组队”。退出工作台后临时 Guest 内的文件会随之清除。其他模型配置和 Electron 启动方式见 [OScode 使用说明](host/oscode/README.md)。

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
