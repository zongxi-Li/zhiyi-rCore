# P13 · 在 rCore 上执行有界 ACG

本实验把一张协作图放进 RV64 Guest，由协调进程派发节点。内核只接受当前批次中需要等待的回复集合。这样可以用同一张图、同一份 Guest 二进制，直接比较逐个等待与内核汇合。

## 执行边界

| 位置 | 承担的工作 |
| --- | --- |
| `user/src/acg/graph.rs` | 校验静态 DAG，计算剩余路径高度，维护严格超步和分批提交 |
| `user/src/acg/executor.rs`、`worker.rs` | 派发、进程回收、同域 IPC、上下文校验、重试和计量 |
| `user/src/acg/workload.rs` | 固定巡检记录、AgentFS 读写、合成计算和故障注入 |
| `os/src/agent_wait.rs`、`os/src/agent_loop.rs` | 确认目标身份，复查收件箱，登记多目标阻塞并在回复或异常时解除等待 |
| `docs/experiments/acg/run.py` | 从串口运行已编译的程序，校验和导出结果 |

Guest 中的两个入口是 `acg_demo` 和 `acg_bench`。启动器把参数写到 Guest 文件系统的 `acg{owner_pid}.cfg`，通过 `sys_agent_create` 建立独立 AgentDomain。配置文件按启动器 PID 区分和复用，不承担授权功能。协调进程退出后，启动器调用 `waitpid` 和域释放接口。实际执行不依赖 Windows、宿主 RPC、Python 调度器或在线模型。

## 严格超步

图最多有 16 个节点、32 条边。拒绝空图、越界、自环、重复边和环。节点 A 对应最低位。每轮从已提交集合 `committed` 计算并冻结 `round`，每批最多 fork 4 个工作进程。成功结果先记入 `staged`，仅当 `staged == round` 才整轮提交并计算下一轮。批内顺序可选原序或按到汇点的最长剩余节点数降序，同高度按编号排序。

- `strict` 有边 A→B、A→C、B→D、C→E、D→E。C 延迟 20 ms，D 必须等 B 和 C 均完成。轮次掩码依次为 1、6、8、16。
- `wide` 的第二轮有 B 到 G 六个节点。原序分为 BCDE、FG，高度排序分为 FGBC、DE。两批的 `round` 都为 126，`committed` 都为 1。结果应为 511。
- `patrol` 依次运行 A / BCD / E / F / G。A 写入一条固定记录，BCD 分别解析 CPU、磁盘、网络字段，E 汇总 BC，F 合并 DE 并写入告警报告，G 读回核验。磁盘告警位为 2。文件由实际 AgentFS 工具创建和移除，输入为测试数据，没有采集宿主设备状态。
- `diamond` 验证一次分叉和汇合，`chain` 以八个串行节点作为无多回复的对照。合成图逐节点验证祖先位掩码与本节点位。

协调进程在每轮写入 Context Path。每次尝试创建一个同域子进程，经管道门控，待身份查询和请求入队后放行。子进程校验请求、继承的上下文序列和轮次，执行算子，把请求与回复记录到自己的上下文。标签编码样本号、超步、节点号及尝试号。实例号区分复用的 PID。

| 场景 | 预期行为 |
| --- | --- |
| `retry` | C 第一次回复失败，保留 B，仅重试 C 一次，累计回收 6 个工作进程 |
| `failure` | C 报告业务失败，返回 -125。A 已提交，B 暂存，D、E 未派发 |
| `timeout` | C 持续让出 CPU，批次预算 80 ms。超时返回 -110，协调进程发送 SIGINT 并回收 |
| `exit` | C 未回复即退出，等待返回 -32，清理剩余进程和批次消息 |

其余批次等待预算为 3000 ms。超步约束的是依赖可见性，无法回滚已发生的工具副作用。本轮仅对预设的合成计算执行重试。

## 内核 ABI 与生命周期

在 `abi/agent_collab.rs` 定义 RV64 v1 调用 `ACG_WAIT_ALL = 4508`。外层参数为版本、参数地址、参数字节数。六个小端 u64 依次为 `[triples_ptr, count, timeout_ms, 0, 0, 0]`。每项目标为 `[pid, instance, tag]`。允许 1 至 4 个不同的同域同代直接子进程，标签必须非零，超时上限 60000 ms。默认关闭 `acg-wait-all`，调用返回 -38。

1. 单 hart 下，等待表保护覆盖收件箱复查、未完成集合构造、等待登记和任务阻塞。每条消息按 PID、实例、域、代际和标签匹配。先查已入队回复，因此已经回复、退出但尚未回收的子进程仍可满足条件。
2. 每个阻塞汇合占一个等待项，内部只保存未完成的实例和标签。发送方先入队，再由内核从相应集合移除命中项。最后一项完成才唤醒。已满足的子进程退出不会中断剩余等待。
3. 成功返回 0，不消费消息。协调进程再用零超时 `wait_reply` 精确取回各条回复。无关消息和超时前已到达的回复仍留在收件箱。工作进程回收后不可再作为汇合目标。
4. 沿用等待表的超时、信号、进程退出和域代际切换清理逻辑。先移除等待项，再唤醒。当前禁止将汇合与其他阻塞式 IPC 依赖串联。单目标优先级继承和时间片移交仍走原路径，多目标没有继承。

| 返回值 | 条件 |
| --- | --- |
| -11 | 零超时查询尚未集齐 |
| -22 | 参数布局、数量、保留字、重复 PID、零标签或超时不合法 |
| -13、-116 | 目标不符合亲子或域约束、实例或当前域代际已失效 |
| -35 | 试图构建不支持的混合阻塞依赖 |
| -32、-110、-4 | 未回复退出、超时或信号中断 |

用户缓冲区拷贝、等待表分配和截止时间运算也会透传其错误。收件箱最多有 16 条消息，汇合不预留收件箱容量。

## 构建与复现

如果 Linux 或 WSL 已有本地镜像 `zhiyi-rcore-dev:consolidated`，在仓库根目录执行以下命令即可从源码复跑。可用 `ACG_LAB_IMAGE` 指定另一个已缓存依赖的本地镜像。

```bash
bash docs/experiments/acg/lab.sh 8
```

`lab.sh` 自动选择可访问镜像的 Docker 客户端，独立创建禁网容器，构建两套镜像并运行图测试、默认与实验检查及 P11 E2。每组采样次数由参数指定，默认值为 8。输出目录打印在开头，位于 `os/target/acg-p13-*` 下。`images/` 保存两套镜像、BIOS 和校验清单。`default/` 和 `experiment/` 分别保存对应的验证数据。脚本退出时只删除本次创建的容器。

### 使用本机工具链

在仓库根目录运行。需要仓库的 RISC-V Rust 工具链、Make、QEMU RISC-V 和 Linux 上的 Python 3.8 以上版本。脚本不依赖第三方 Python 包。请为每次运行选新目录。

```bash
set -eu
out=$(mktemp -d)
rustc --edition 2024 --test user/src/acg/graph.rs -o "$out/graph-tests"
"$out/graph-tests"
make -C os build KERNEL_BIN="$out/default.bin" FS_IMG="$out/default.img" COLLAB_FLAGS=''
make -C os build KERNEL_BIN="$out/k.bin" FS_IMG="$out/k.img" COLLAB_FLAGS='--features collab-metrics,acg-wait-all'
python3 docs/experiments/acg/run.py --variant default --kernel "$out/default.bin" --image "$out/default.img" --out "$out/default"
python3 docs/experiments/acg/run.py --variant experiment --kernel "$out/k.bin" --image "$out/k.img" --out "$out/experiment" --reps 8 --p11
```

每个变体单独启动单 hart QEMU 并复制磁盘。网络设为受限模式且无端口转发。`--p11` 在另外一次启动运行 `agent_p11 E2 13`，检查 66 个用例、最终等待项和域释放。默认内核检查 `k` 请求返回 -38。实验内核检查 `acg_demo probe k`，包括边界、重复目标、过期实例、部分到达、超时重等、无关消息保留、已回收目标和两种方向的混合等待。后者使用全局等待计数确认先后顺序，需要独占实验环境和 `collab-metrics`。

手动进入实验镜像的 Guest shell 也可直接运行下列命令。

```text
acg_demo strict k
acg_demo patrol k
acg_demo retry k
acg_demo probe k
acg_bench wide b2 8
acg_bench wide k 8
```

手工 `acg_bench` 可在同一个域内连续执行 1 至 50 次。脚本每条基准命令只执行一次，每次使用新域，按轮次轮换四种模式的先后。两种运行方式的样本应分别分析。

## 数据和展示接口

- `manifest.json` 记录镜像、BIOS 和脚本的 SHA-256、QEMU 版本及指令顺序。`serial.log` 保留原始串口，失败时也会保留。
- `events.jsonl` 每行包含 `command_id`、`command`、`event` 和 Guest 键值。按命令和 `run` 分组展示。`ACG_STEP` 的 `committed` 是派发前状态，`ACG_NODE` 按接收顺序给出节点、尝试、进程实例、消息及结果。批次异常若没有完整回复向量，只输出该批的 STEP。事件在计时后输出，不代表实际完成时序。
- `ACG_SAMPLE` 记录一次图执行。`ok=1` 表示满足用例预期，包括预期中的失败。`ACG_END` 是协调进程退出和域释放结果。`ACG_PROBE` 与 `ACG_ERROR` 分别表示探针结果和命令错误。
- `samples.jsonl` 仅保留正式基准样本，默认内核的文件为空。`summary.json` 在全部通过后写出。展示端可只读这些文件，无须驱动调度。

计时从图执行前到结果验证后，包含 Context Path、fork、IPC、算子、等待、回收和事件缓存，排除域启动、巡检文件创建和移除、优先级设置、统计快照及串口打印。毫秒数为 `1000 × ticks / hz`。默认内核采用毫秒时钟，未提供的统计量标记为 -1。实验内核读取硬件计时器。

`joins` 是执行器发起的有效汇合调用次数，`join_blocks` 是实际创建的汇合等待项数，`waits` 包括单目标和汇合等待。`pending_delta` 是等待项净变化。`balanced` 核对活跃 Agent、等待项、快照、域、能力条目净变化，继承与撤销配平，以及登记数与各类结束数相等。这些是隔离环境中的全局计数，无法证明任意并发负载下没有资源泄漏。研究假设和对照口径见 [P14](AGENT_ACG_P14_RESEARCH.md)。
