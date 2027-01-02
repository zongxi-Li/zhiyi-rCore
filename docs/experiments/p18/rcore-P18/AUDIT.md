# P18-1 现有 E1–E12 实验与代码审计

审计时间：2027-01-02。范围：宿主 `kinlin_ai`、WSL rCore `rCore-Tutorial-v3`、既有 E1–E12 材料（`E1-E12实验材料` 与 `output/rcore-*`）。本审计只读检查，未改动既有数据。

## 1. 代码与实验资产盘点

### 1.1 宿主仓库（kinlin_ai）

- 分支 `master`，HEAD `683434da250ff2d5f1ee02392ce3c0bf231abeb6`。
- 原有未提交修改（保留）：`M apps/agent/app/tools/team_planner.py`、`M apps/agent/tests/test_chat_guest_team.py`；未跟踪 `ops/scripts/qa/rcore_eval.py`、`rcore_eval_report.py`、`rcore_lookup_trial.py`、`rcore_plan_report.py`、`rcore_plan_trial.py`、`output/`、新增 `ops/scripts/qa/benchmark/`。
- 既有实验脚本：
  - `rcore_eval.py`：E7 组队、E9 恢复、E11 连续团队、E12 真实模型（single/fixed/dynamic）、noexample、faults、stress。
  - `rcore_mission_trial.py`：P14-17 固定核验 vs 按需委派配对（6 块，QEMU 临时 Guest）。
  - `rcore_plan_trial.py` / `rcore_plan_report.py`：模型规划 vs 确定性本地规划（alerts 30 对、checklist 15 对）与只读检索 15 次。
  - `rcore_eval_report.py`：离线复核 E7–E12 原始输入、配对与执行回执。
- 既有数据目录：`output/rcore-E1-E6`（7 文件）、`rcore-E7-12`（32 文件）、`rcore-plan`（15 文件）、`rcore-tuning`、`rcore-reuse`（各 8 文件），以及 `output/contest12/` 中包含 earlier 绘图快照。
- 已有绘图/复现材料：`E1-E6/figures_sci`（P17 生成）；`output/rcore-P18/E1-E6` 不是 P18 新数据，不纳入统计。

### 1.2 rCore 仓库（/home/lzx/rCore-Tutorial-v3）

- 分支 `main`，HEAD `ef6ab1481b40e95426edfb04579c8c3eba0c63ff`。
- 原有未提交修改（保留，未回退）：`os/Cargo.toml`、`os/src/agent_wait.rs`、`os/src/mm/frame_allocator.rs`、`os/src/mm/memory_set.rs`、`os/src/syscall/mod.rs`、`os/src/task/task.rs`、`user/src/acg/{executor,mod,worker,workload}.rs`；未跟踪 `docs/experiments/p15/`、`user/src/acg/worker/`。
- 既有实验代码/数据：
  - `docs/experiments/p11/`：6.2 MB、275 文件；P11 E1–E7，200/200 有效启动（10 块/条件为主，历史批次）；`results/52841a889272/` 含 `REPORT.md`、`summary.json`、`block_medians.csv`、`pairs.csv`、`attempts.csv`、`charts/`。
  - `docs/experiments/p15/`：5.1 MB、约 336 文件（untracked）；`main/`（30 块，serial/b2/k/host/poll 五模式样本 660 条）、`delay/`（30 块，poll/b2 延迟与空轮询）、`reuse/`（30 块，b2/cache/pool/both，1800 样本 + wake 360 样本）、`tuning/`（30 块 k/fast 内核，serial/b2/k/host/pack/poll/hand 等 1350 样本；follow 30 块 inline/slow/host 等 390 样本）。
  - `docs/experiments/acg/`：76 KB；`run.py` 串口驱动，`p14.py`–`p16.py` 等。
  - `docs/experiments/collab/`、`collab-v2/`：协作实验 CSV。
  - `docs/research/2026-agent-os/`、`docs/contest/`：研究样本与参赛报告。
- 运行环境：WSL2 Ubuntu（Linux 6.6.87.2），Python 3.12；Docker 镜像 `zhiyi-rcore-dev:consolidated`（9.15 GB，sha256 `f715f75bd2a1…`）用于隔离构建；Docker 镜像 `rcore-oscode-guest:p1417` 等用于宿主侧临时 Guest（接口：serial TCP）。常驻容器 `zhiyi-rcore-live`（Up），`zhiyi-rcore-dev` 容器重启循环（不计入实验，不清理）。

## 2. 既有 E1–E12 逐项审计

| 实验 | 现有数据与样本 | 已有基线 | 计时/指标边界 | 审计结论与缺口 |
|---|---|---|---|---|
| E1 调度公平性 | P11 E1：10 块 × 36 个负载配置（B1..B64 × W1..W4）× flat/fair；每块中位数、Jain、A/B/普通组份额、max_wait_b_ms 等 | flat（任务平铺） vs fair（域公平） | Guest 内核时钟；`block_medians.csv` 为逐块中位数，不是原始逐轮全部样本；P11 REPORT 200/200 有效启动 | **PARTIAL**：缺 B1 静态权重基线；只覆盖 10 块历史数据（不足 30 块正式要求）；P95/P99 等待、上下文切换、调度器开销未全采集 |
| E2 上下文复制 | P11 E3：10 块 × 30 配置（P1/4/8/16/32 页，B1/2/4/8/16 分支 × 若干 d），copy/cow；`block_medians.csv` | copy（深复制） vs cow（Path COW） | 写入帧数、fork/首写/全部写/回收/elapsed；帧数在块内为常量；P11 原说明区分写入帧数与峰值内存 | **PARTIAL**：缺 B1 序列化+IPC 与可选不可变快照；10 块；峰值物理页/回收后残留页帧未作为当前主表字段；分支写入隔离内容校验在 P11 有（既有 evidence），未在本轮重跑 |
| E3 消息等待 | P15 delay：30 块 chain-delay（节点 2 延迟 20 ms）poll/b2 的 delivery_us、misses；P15 main：30 块 chain/strict poll/b2 的整图 ms；P15 tuning main/follow：delay 下 poll/b2/hand/slow，reply-yield 补测 | poll（零超时查询后 yield，B1 语义） vs b2（内核指定等待，Ours） | Guest 时钟；送达延迟含投递、调度、校验；仅观测到 misses 计数，**没有 CPU 时间测量**，不能把 misses 换算为 CPU 节省 | **PARTIAL**：缺 B0 忙轮询、B2 定时退避基线；缺 0/1/5/10/20/50 ms 消息间隔与 1/2/4/8 发送者规模扫描；缺 P95/P99 消息延迟（30 块中每块单条目标消息） |
| E4 ACG 调度 | P15 main 30 块 ×5 图× {serial,b2,k,host}（另 chain/strict 含 poll），660 样本；P15 reuse 30 块 ×5 图× {b2,cache,pool,both}×3 轮，1800 样本；tuning main/follow 含 pack/inline/slow 等 | B0 serial；B1 host（逐批）；B2 b2（Guest 用户态）；Ours k（内核集合等待）；扩展：reuse pool、inline | 整图 `ms` 从工作负载初始化后到图执行返回；prep 含建管道/fork/查询/发送请求；不含 shell/模型；单 hart、QEMU 7.0.0 | **待本轮补全**：已有数据可拆出 `serial/b2/k/host` 与 `b2/pool`；缺同一批次内同时覆盖 `pack/inline/pool` 的严格配对；缺“复用 Worker × 内核等待”严格配对；缺多层扇出/负载不均衡图；P18 新批次补主六臂（见 E04）|
| E5 动态异构组装 | P15 `p1417.csv`：6 块 × healthy/mixed × fixed/auto（24 行）；E12 旧批：single/fixed/dynamic 各 30 次（真实模型）；E7 规划 60+60、规划消融 alerts/checklist | p1417 fixed vs auto（按需核验/委派）；E12 single/fixed/dynamic；无静态规则组队、无 L1–L5 任务等级 | p1417 耗时从 Patrol 启动到完成，排除建镜像/输入；E12 含真实网络模型时间，与 p1417 不可合并且算法不同 | **PARTIAL**：缺 B1 静态规则基线与 L1–L5 场景；现有证据只覆盖告警业务与健康/混合输入；新 E12 五臂中的动态团队可用于 L5 业务，不替代 L1–L5 全覆盖 |
| E6 协作下沉与通信 | 同 E4 的 P15 main/tuning/reuse；P18 新批次（本轮）：30 块 ×5 图 × {serial,host,pack,inline,b2,k} + 30 块中前 10 块的 RTT 0/1/5/10/20/50ms 敏感性 | B0 serial；B1 host 逐批；B2 pack 一次下发计划；B3 b2 Guest 本地推进；Ours k（内核集合等待）与 inline（本地计划解析+校验） | Guest `ms` 不含宿主机串口字节节流；`wall_ms` 从驱动发送命令到再次看到 shell 提示符，含 3 ms/字节节流；RTT 注入为宿主侧 `sleep(rtt_ms)`，属于模拟敏感性、与原始无注入主批分开统计 | **本轮补全主批**；仍缺多层扇出/负载不均衡图与字节数直接计数；RTT 敏感性仅前 10 块探索性 |
| E7 自然语言组队 | `e7.jsonl` 60 次（38 正确、22 超时）、`e7pool.jsonl` 60 次（59 正确、1 拒绝）；`rcore-plan` alerts 60（30 对）、checklist 30（15 对）、search 15 | 无关键词规则 B0；E7 第一/二轮使用相同目标集但服务时段、超时/重试设置不同；规划消融比较模型规划 vs 确定性本地规划 | 真实 DeepSeek Flash；按字段+初始角色顺序完全一致判分；失败含超时/拒绝 | **PARTIAL**：缺 B0 关键词规则、缺新增 NL 改写测试集；两轮 E7 不可完全归因连接复用；历史数据保留为回归证据 |
| E8 自主协商与委派 | `e8.csv` 24 行 = 6 块 × healthy/mixed × fixed/auto；12 对报告哈希逐对相同；旧 E12 fixed/dynamic 30 次 | fixed（固定核验） vs auto（按需委派）；`E9` 另有故障治理 | 耗时从 Patrol 启动至完成，排除镜像启动与输入准备；固定模型回复补丁隔离网络；6 块非 30 块 | **PARTIAL**：缺 B1 宿主集中判断委派；缺 7 类业务场景中的多条异常/强制核验/预算不足等覆盖（部分在 E9/E7 有） |
| E9 故障恢复 | `e9.jsonl` 12 行（6 对 local/restart，含容器重启）；`faults.jsonl` 100 行（5 种故障条件 ×4 块 ×5 轮）；`govern.xml` | local（Guest 局部替补） vs restart（完整重启重做）；故障治理另 5 类 | local/restart 镜像与实例预算不同，含 Docker 启停，不能视为纯重调度开销；`faults` 为行为测试 | **PARTIAL**：缺等资源预算/排除容器启动的执行阶段对照与 B1 宿主重试；6 对样本不足以稳健估计尾部分布 |
| E10 权限与隔离 | `e10/0..9/serial.log`（10 次 QEMU 启动）；`mission.xml`、`govern.xml`（宿主 14+27 项通过断言）；B0 Host-Linux 100 试次；B1 用户态 120 试次 | Ours 内核 Capability/AgentDomain；B0 Host-Linux Unix DAC；B1 用户态工具权限/审批（ChatPermissionService） | B0 在 WSL uid 1000 执行文件/进程操作；B1 在宿主 Python 执行权限检查与真实文件读写；B0/B1 为策略/功能层基线，延迟不可与 QEMU 直接比较 | **PARTIAL**：Ours 10/10 boots；宿主 pytest 41/43（2 skipped）；B0 70/100（path/symlink/hardlink 逃逸负向）；B1 110/120（hardlink 别名负向）；无内核等价 capability 委托/epoch；有限用例通过不能解释为全面安全证明 |
| E11 资源治理与连续运行 | `e11.jsonl` 108 团队（3 启动 ×36；1/3/4 角色 ×1/2/3 文件）；`stress.jsonl` 16 行覆盖 55 次额外请求（记录为 busy_ms 列表） | 仅 Ours 生命周期/准入；无 B0 固定成员上限、B1 用户态团队资源管理 | 耗时含团队管理与固定决策，不含建盘；当前 Bridge 只支持一个活动团队，不能把 TEAM_BUSY 拒绝当作并发吞吐 | **PARTIAL**：缺 B0/B1 基线对照与 300 轮连续稳定性（仅 108 团队）；资源回收率 288/288 已核验 |
| E12 真实模型 | 旧批：`e12.jsonl` 90 次（single/fixed/dynamic 各 30，通过 21/30/30）+ `noexample.jsonl` 30；P18 新批：五臂（single/fixed/python_dag/langgraph/dynamic）正式批次 + pilot | B0 单模型；B1 固定团队；B2 自研 Python DAG；B3 LangGraph；Ours 动态团队 | 旧批时长从输入准备好到报告回读，含网络请求，不含镜像启动与建数；模型 DeepSeek Flash，每组 6 种告警输入 ×5 块；新批独立批记录 | **本轮补全五臂正式批次**（见 E12/report.md）；仍只覆盖单一告警业务类型，新增业务（数值汇总/去重/差异检测）未纳入 |

## 3. 关键审计发现

1. **历史样本规模**：P11 为 10 块/条件、P15 主批为 30 块/条件、E7–E11 多为 6 对或专项验收；按 P18 统一要求，历史 10 块只能作历史/回归证据，不得伪装为 30 块正式结果。所有复用数据在 `E*/raw` 标明 `historical`。
2. **内核收益归因**：P15 tuning 的多内核（k/fast）与多驱动批次分别构建；同一批内跨模式可配对，但不同批次之间只作补充。P18 新批使用单一内核构建覆盖 E4/E6 六臂，避免跨内核混淆；同时不将串口往返收益归因于内核等待。
3. **真实模型实验**：旧 E12 只有 single/fixed/dynamic，缺 B2/B3。新批在同一脚本内按（block, case, arm）轮换执行 5 臂，统一模型、Prompt（single/DAG/LangGraph）、超时与最大重试；fixed/dynamic 使用原有 Guest 算子。DAG/LangGraph 的准确率与 single 使用同一 Prompt，不应预期提升；该对照回答“外部框架编排开销”，而不是“算法增强”。
4. **计时边界不可混用**：p1417 排除建盘；E12 排除建盘；P15 guest `ms` 与宿主 `wall_ms` 不同；P18 归档为每个样本显式记录 `timing_scope` 字段，禁止合并不同边界。
5. **缺失指标不补零**：`faults.jsonl`/`stress.jsonl` 等若某指标未采集，在 canonical 表中留空；`peak pages`、`P99` 等未采集项在报告中列明，不用 0 或估算填充。
6. **原始文件完整性**：既有数据保留在原文目录；P18 只复制并记录 SHA-256。校验脚本将检查所有复制件 hash、样本数量、配对缺失、复算区间用的随机种子。
7. **Docker 环境**：`zhiyi-rcore-dev` 容器处于 Restarting，不影响 `docker run --rm` 隔离实验（P18 新批使用独立临时容器）；常驻 `zhiyi-rcore-live` 未触碰。
