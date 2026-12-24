# 本地完整运行：Windows + Docker + RV64 Guest

## 本机已核实状态

2026-12-24 本次检查：Windows 当前工作区 `E:\Project\Rcore`，源码在 `main`；Docker Desktop 已启动，Server 29.6.2；Ubuntu 24.04 WSL2 可启动。系统 Node 为 22.16.0，Python 为 3.10.11；未发现 Windows Rust/Make/QEMU，Ubuntu 内有 Make/Python 但未发现 Rust/QEMU。已有镜像没有 rCore 开发或 Guest 镜像。

已成功取得官方 `rust:slim-bookworm`，digest `sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a`。首次拉取遇 Docker CDN EOF，重试成功。随后开发镜像 **zhiyi-rcore-local-dev:2026 构建成功**，digest `sha256:bca31937f38922c8c6b66829168cdeaaed19529a0980dc9db683dbef305e242d`，实测 Rust **1.100.1**、QEMU **7.2.22**。Node **24.24.0** 已校验官方 SHA-256 并在项目内解压，uv **0.14.0** 可用；Host 虚拟环境使用本机已存在的 Python **3.14.10**，严格按锁文件和哈希安装成功。系统默认 Node/Python 没有替换。内核测试和 UI 联调最终状态以本地证据为准。

Node 24 和 uv 的便携下载使用 `tooling.json`；请检查 `sources/tooling-results.json`，下载成功后必须核验 Node 官方 SHASUMS，再解压到忽略的 runtime 目录，不替换系统 Node。Python 依赖必须按 requirements.lock 安装并校验哈希；若某个 pin/哈希不可获取，应记录为锁文件阻塞，不能绕过哈希安装或随意降级后称为同版复现。

## 分层路线与通过条件

| 层 | 入口 | 通过条件 |
|---|---|---|
| 0 环境 | `scripts/local.ps1 -Action doctor` | Docker Server 可访问、开发镜像就绪；记录实际版本 |
| 1 内核 | `-Action verify -Mode basic -Repeats 3` | 普通程序、Agent、Capability、Context、Foundation、Loop 全部通过并有日志 |
| 2 Guest Bridge | `-Action build-guest` | OSCODE=1 镜像构建成功，握手、bind、工具与终态回收实际验证 |
| 3 Web | Host Python + Vue 构建 | 终端、受保护文件、巡检、trace 可操作；不需要模型密钥 |
| 4 模型 | 本机单独 model.env | 只读任务、写入审批、报告回读、超时/拒绝分支通过 |
| 5 Electron | `npm run desktop` | 与 Web 复用同一后端；打包与实际交付另验 |

## 开发镜像与基础回归

在仓库根目录的 PowerShell 中：

```powershell
docker desktop start
.\scripts\local.ps1 -Action doctor
.\scripts\local.ps1 -Action build-dev
# 需要本机已有代理时，容器内不能写 127.0.0.1：
.\scripts\local.ps1 -Action build-dev -Proxy http://host.docker.internal:7897
.\scripts\local.ps1 -Action verify -Mode basic -Repeats 3
```

`docker/local-dev.Dockerfile` 使用发行版 QEMU，避免根 Dockerfile 从源码编译 QEMU 的长路径；实际 QEMU/Rust 版本需记录。当前 Rust channel 为 stable，滚动更新不能代表历史 Rust 1.100.1 的精确复现。正式实验应 pin 实测可用的镜像 digest、工具链及 cargo 依赖锁。网络代理/证书失败与源码编译失败分开归因，不关闭 TLS 验证。

基础回归脚本会保存日志和镜像哈希。Loop 旧标记问题见实验计划。该 runner 使用 Linux select/信号，必须在容器或 WSL 中运行，不直接用 Windows Python 执行。

交互演示：

```powershell
docker run --rm -it --mount "type=bind,source=E:\Project\Rcore,target=/workspace" `
  zhiyi-rcore-local-dev:2026 make -C os run QEMU_FORWARD=
```

Guest Shell 输入 `agent_demo knowledge`、`agent_demo loop`、`agent_demo lease`，核对 `exit=0 domain_release=0`。`run` 重新打包磁盘；持久性测试应保留同一磁盘并用 `run-existing`，每个独立试验复制 pristine 镜像。

## Web 与独立 Guest

```powershell
.\scripts\local.ps1 -Action build-guest
cd host/oscode
# 在当前终端使用隔离 Node 24 与 uv（不要覆盖系统 PATH 的持久配置）
npm ci
uv venv --python 3.14
uv pip install --require-hashes -r requirements.lock
npm run build
cd ../..
.\scripts\local.ps1 -Action web
```

下载 Electron 较大，仅验证 Web 时可用 `npm ci --ignore-scripts`，但必须说明 Electron 二进制尚未安装，随后启动桌面前需完成官方安装脚本。不能将 Web 构建通过视为桌面通过。

Host 自动启动自己拥有的 Guest 容器，发布随机 loopback 串口端口，退出时停止自己的 Guest。也可连接外部新启动且未绑定的 Guest：`npm run web -- --guest-port 4322`。每次 Guest 启动只绑定一个 Session，不能让两个独立 Host 争同一串口。

模型配置将 `host/oscode/model.env.example` 复制到 `%LOCALAPPDATA%\rCore OScode\model.env` 并由用户填入模型 ID、API Base 和 API Key；也可用 Host `--config` 指定本地忽略文件。不得把密钥提交仓库。模型不是基础内核/文件/终端运行的先决条件。

## 独立测试集与官方赛道运行

AgentBench 的 Linux 环境单独使用它推荐的依赖版本与 Docker，不能混进 OScode 的 Python 环境。当前 Guest 不提供完整 Linux/Bash/包管理器，因此仅可做显式适配子集或 Host Linux 对照。

CAgent/BuildStorm 要使用官方 final-2026 磁盘和规定 glibc 用户态、架构与 QEMU 参数。当前 rCore 无法直接执行该镜像内的软件。若参赛目标确认为内核赛道，应另立兼容性工程计划：动态链接/glibc、目录/VFS、procfs、mmap/线程/futex、网络与多核，再推进 Rust 工具链构建；这不是补几个 Agent 工具即可完成的工作。
