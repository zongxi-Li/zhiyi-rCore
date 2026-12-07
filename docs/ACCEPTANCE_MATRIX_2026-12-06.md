# Agent-OS 验收矩阵（2026-12-06）

本记录固定第 1–3 步的可复现实验边界。综合演示脚本、性能评估和最终交付整理属于第 4–5 步，等待人工验收后再开始。

## 版本矩阵

| 组件 | 固定值 |
| --- | --- |
| Guest 构建源码 | rCore `main`，`2c887204dbf37ec3628fb50fe674718276af457c` |
| rCore origin/main | `b21366e7dd88ea9a8543fef4f75db58e658d0dbe` |
| 知弈 Host checkout | `master`，`bb6b9276c90ced11aa876b7ac6eb61e07a7e9b9e` |
| 知弈 origin/master | `ae7e4420e5288874c2a9d0a19d6d5f5baec2f992` |
| Guest kernel | `os.bin` SHA-256 `28860cc3feac2716187cdf24ca70249cf403ee1b3d5e35a6fa7b5c3d47fc0c48` |
| 初始 Guest 磁盘 | `pristine.img` SHA-256 `d595161d02b076b6099571a1f4c5c18cbd3f50974f0703db43243597153cd5a8` |
| Docker image | `zhiyi-rcore-dev:consolidated`, `sha256:f715f75bd2a157efc17eeaab0f05b5f487e9fdfe57e12d787cdee8c572be3fd6` |
| Rust / Cargo | `1.100.1` |
| QEMU | `7.0.0` |
| Host Python / pytest | `3.14.5` / `8.4.2` |
| Frontend Node / npm | `v24.19.0` / `11.17.0` |

本次自动验收使用独立容器 `zhiyi-rcore-main-acceptance-20261206:44326`。矩阵保存此次验收的固定版本与哈希。重新构建后应另存对应版本、哈希和证据目录。

## 第一性原理不变量

### 身份

PID 只表示一次进程实例。验收必须同时核对 `domain_id`、`generation`、主进程 PID、实际执行 PID 和 `instance`。本轮 Monitor trace 实测：主 PID `4`，实际等待/查询 PID `5`，角色 `worker`，两者属于同一 Domain #4、generation 1。

### 上下文

Monitor 查询凭证标记为 `space=agent_context_path`，并携带 PID、instance、Domain、generation、sequence、version、timestamp、tool ID 和 errno。本轮两次查询均为 tool ID `13`（`query_file`）、errno `0`；这条路径属于 Monitor，不等同于 Bridge 的 `context.record` 路径。

### 阻塞

文件变更和心跳两次等待均满足：`dispatches_at_wait == dispatches_at_wake`，查询时调度次数才增加；wakeups 按 `1 -> 2` 递增。该证据表明等待期间没有轮询调度。

## 已完成验证

### rCore 基础 QEMU 回归

证据目录：`os/target/acceptance-20261206-main-2c88720/`。

```sh
python3 os/scripts/agent-phase1-verify.py --mode basic --repeats 3 \
  --output-dir os/target/acceptance-20261206-main-2c88720
```

六个模式全部通过：

- 原生 usertests：34 个正常用例、9 个预期失败用例符合合同。
- Agent/Domain smoke：连续 3 轮通过。
- Capability smoke：连续 3 轮通过。
- Context Path：连续 3 轮通过，覆盖 push/query、rollback、clear、FIFO 回绕、1/16 页配额、fork/exec 隔离和用户内存边界。
- Foundation：连续 3 轮通过，覆盖 3 种工具共 6 次调用、自动 Context 记录、未知工具、参数类型错误、短输出缓冲区、Working Context 读写、两个并行 Monitor Domain 和终态释放。
- Loop：连续 3 轮通过，覆盖文件变更和心跳事件。

脚本会保存每个模式的日志、命令、内核副本和 Guest 磁盘 SHA-256 到 `result.json`。

### 知弈到主干 Guest 的真实调用

本次归档目录为 `os/target/acceptance-20261206-main-2c88720/host-fresh-session/`。复测时先启动从同版初始镜像复制的独立 Guest，确保串口尚未被其它宿主占用，再从知弈仓库根目录运行。

```powershell
$env:RCORE_KERNEL_BRIDGE_ENABLED = 'true'
$env:RCORE_KERNEL_BRIDGE_HOST = '127.0.0.1'
$env:RCORE_KERNEL_BRIDGE_PORT = '44326'
$env:ZHIYI_AOB_QEMU_TEST = '1'
$env:ZHIYI_AOB_REQUIRE_WORKER_RECEIPT = '1'
$env:ZHIYI_AOB_REQUIRE_FILE_ATTRIBUTES = '1'
$env:ZHIYI_AOB_REQUIRE_LOOP_TRACE = '1'
$env:ZHIYI_AOB_EVIDENCE_DIR = Join-Path $env:TEMP ('acceptance-host-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
python -m pytest --rootdir=. -c apps/agentOS/pytest.ini apps/agent/tests/test_chat_rcore_qemu.py -x -q -s
```

三个 REQUIRE 开关让测试在 Guest 缺少任一必验功能时立即失败。两份 JSON 证据保存到本次专用目录。新版本的对账证据同时保存被丢弃的响应、原始请求 ID 和实际对账结果。

归档结果为 `2 passed`：

- Worker 只读租约 `FILE_READ`、文件属性/内容组合查询、receipt、读取字节数和 Domain 退出码闭环通过。
- Monitor 文件变更/心跳 trace、主 PID 与实际执行 PID、Context Path 查询凭证和 stale generation 拒绝通过。
- AOB 响应丢失后只重放原始 mutation envelope；`request.recorded` 事件和原始 request ID 对应。

该 Host 验收直接经过知弈 `ChatToolCatalog`、真实审批服务和 TCP Guest Bridge，不调用外部模型；现场自然语言选工具仍需人工验收。

知弈侧回归：Python rCore 工具/适配器定向集 `32 passed`；前端 Guest 工作流和执行摘要定向集 `33 passed`；`vue-tsc --noEmit` 通过。

## 人工验收入口

在 `44327` 单独启动人工验收 Guest，使用同一版内核和一份独立的 `pristine.img` 副本。每次 Guest 启动只绑定一个 AOB Session。自动验收结束后，`44326` 的 Guest 仍绑定测试 Session，人工验收需要新启动的 Guest。

如果用 Docker，在新容器发布 `-p 127.0.0.1:44327:44327`。在拥有配套构建产物的容器内，从 rCore 根目录运行下列命令。示例使用 `/acceptance/os.bin` 和 `/acceptance/pristine.img`。

```sh
manual_img="$(mktemp /tmp/agent-manual-XXXXXX.img)"
cp /acceptance/pristine.img "$manual_img" &&
make -C os run-existing OSCODE=1 KERNEL_BIN=/acceptance/os.bin FS_IMG="$manual_img" QEMU_FORWARD= \
  SERIAL=tcp:0.0.0.0:44327,server=on,wait=off,nodelay=on
```

从知弈仓库根目录启动本次人工验收的 OScode，并记录新的 `boot_id`。

```powershell
$env:RCORE_KERNEL_BRIDGE_ENABLED = 'true'
$env:RCORE_KERNEL_BRIDGE_HOST = '127.0.0.1'
$env:RCORE_KERNEL_BRIDGE_PORT = '44327'
& ./ops/scripts/start-local-desktop.ps1 -Recover -NoPause
```

Guest 在线后依次核对以下结果。

1. `system.ping` 与 `system.capabilities` 的 `boot_id`、`bridge_pid`、ABI 和 features。
2. `agent.create` 返回的主 PID、Domain 和 generation。
3. `agent.loop_trace` 中实际执行 PID/instance、Context Path 身份、tool ID/errno、等待与调度计数。
4. `agent.worker_receipt` 与授权返回的 PID、instance、file ID、句柄、字节数和退出码。
5. `domain.info` 终态与 `domain.release`，以及旧 generation 被拒绝。

不要把 `context.record` 返回的 Bridge 序号与 Monitor trace 的 Agent Context Path 序号混为同一空间。

## 暂缓项目

- 第 4 步：固定“智能系统管理员巡检”综合对话脚本及现场演示材料。
- 第 5 步：重新执行性能基准、补充多次运行统计、图表和最终赛题交付报告。

这两项在人工验收通过后再启动。

## ReAct 文件链路与事件对照复测

在矩阵中的 PowerShell 严格验收命令里，再设置 `$env:ZHIYI_AOB_REQUIRE_PROTECTED_READ = '1'`，以保证实际加载了 `file.read_content`。每次复测使用未绑定会话的新启动 Guest。

- 测试驱动先查询源文件，再按查询结果的文件 ID 读取正文。测试依次写入 `scheduler=ready` 与 `scheduler=alert`，分别得到 `healthy` 和 `escalate` 两份回读确认的报告。读取、写入的上下文序号可用于核对执行链。
- 授权探针在 Guest 内断言短租期读权限生效、写入被拒绝（`-13`）、过期后读取被拒绝（`-110`）。宿主复核读取凭证和原文件内容。
- Monitor 监视同域中的目标文件。无关文件发生变更时，Monitor 在三次间隔 10 ms 的轮询基线中保持阻塞。随后目标文件的写入触发唤醒。验收比较 Monitor 在等待和唤醒时的调度次数。

回归中的决策由固定测试规则驱动，无需 LLM API。人工可在知弈选择 rCore Guest 后让模型查找巡检文件、读取正文、根据内容创建报告并回读验证。当前 Monitor 是独立内核验收程序，文件事件尚未自动发起新的知弈对话轮次。
