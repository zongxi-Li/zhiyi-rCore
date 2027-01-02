# P18 最终报告（知弈 AgentOS 多基线对照实验工程）

生成日期：2027-01-02。范围与交付：`output/rcore-P18/`。本报告只记录可追溯到原始数据的结果；未运行的基线明确标为 NOT RUN，部分完成标为 PARTIAL，不用估算或模拟值填充。

## 1. 结论摘要

1. **E06 / E04（本轮新批，rCore 30 块，单内核构建）**：Guest 本地推进 `b2` 相对宿主逐批往返 `host` 在五类图上整图耗时配对中位数降低 **10.88–51.96 ms**，所有 95% 区间低于 0；而“宿主一次发送完整计划”`pack` 相对 `host` 只有小幅或不显著改善（仅 Chain/Strict 区间低于 0）。因此主要收益来自**把编排推进留在 Guest 本地**，不是只减少请求次数。内核辅助集合等待 `k` 相对 `b2`、`inline` 相对 `b2` 的五图区间**全部跨 0**，本轮没有观察到内核集合等待的额外收益。
2. **E12（本轮新批，真实 DeepSeek Flash，150 次，五臂各 30 次）**：`fixed` 与 `dynamic` 均 30/30 通过（中位 4194.8 vs 4124.6 ms，配对差 +21.7 ms [−217.0, +189.0]，无显著差异；均 173 Token、2 次调用）；`single` 26/30（1508.6 ms、140.6 Token、1 次调用）；`python_dag` 22/30（1454.8 ms）；`langgraph` 22/30（1487.1 ms）。DAG/LangGraph 与 single 使用同一 Prompt/模型/一次调用预算，三者间耗时差区间均跨 0（−30.3 至 +63.1 ms），未见外部框架编排额外开销；三者准确率低于 Guest 内核算子路径，算法路径不同不可单独归因。当前代码对标准告警 goal 的 `dynamic` 走确定性本地规划（`_determinate_plan`，2 次模型调用、173 Token），不含规划模型调用；旧 E12 的 3 次/约 710 Token 属旧代码快照，不混算。
3. **E01–E03（历史证据）**：域公平调度明显提高 Jain 公平指数并压低 B 域份额（P11，10 块，历史证据）；写时复制显著降低稀疏修改的写入帧数，但 10 块下耗时差区间全部跨 0；阻塞等待消除空轮询（中位 483.5 → 0），同时把单条消息送达延迟从 362.7 µs 提高到 733.9 µs，且严格汇合图整图耗时增加 7.51 ms（P15，30 块）。
4. **E07–E11**：复用既有原始数据与报告，未伪造新基线；相对题面的完整多基线要求，均记为 PARTIAL（详见第 4 节与 `EXPERIMENT_MATRIX.csv`）。
5. **运行审计**：`validation/audit.py --write-checksums --recompute` 结果为 **PASS（56/56 检查通过，0 FAIL）**（第 7 节）。

## 2. 环境与批次

| 项 | 值 |
|---|---|
| 宿主 | Windows 11，32 逻辑核，Python 3.14.5；宿主仓库 `master@683434da250ff2d5f1ee02392ce3c0bf231abeb6`（保留原有未提交修改） |
| WSL rCore | Ubuntu WSL2（kernel 6.6.87.2），仓库 `main@ef6ab1481b40e95426edfb04579c8c3eba0c63ff`（保留原有未提交修改，新增 `docs/experiments/p18/`，未提交/未推送） |
| 构建/运行环境 | Docker `zhiyi-rcore-dev:consolidated`（sha256 `f715f75bd2a157efc17eeaab0f05b5f487e9fdfe57e12d787cdee8c572be3fd6`）；QEMU 7.0.0；rustc 1.100.1；Guest 单 hart RV64 |
| E12 Guest 镜像 | `rcore-oscode-guest:p1417`（image id 记录于 `E12/raw/formal.manifest.json` 与 `environment/images.json`） |
| E12 模型 | `deepseek-flash`，`https://api.deepseek.com`；共享连接，timeout 18 s，max_retries=1；API Key 仅从本机凭据库读取，未写入任何归档 |
| 新批 A（E4/E6） | `E06/raw/p18_batch/`，运行于 2027-01-02 17:03–17:09（WSL 时间）；`head=ef6ab148…`，`images.sha256` 见文件；受测内核 SHA-256 `fdca7c7a…`（k.bin） |
| 新批 B（E12） | `E12/raw/pilot.jsonl`（30 行，1 block×6 场景×5 臂，不计入正式统计）；`E12/raw/formal.jsonl`（150 行，5 blocks×6 场景×5 臂，manifest 见 `formal.manifest.json`） |

> 工具链与源文件指纹：`environment/{host,guest,images}.json`、`environment/source.sha256`、`sources/`（宿主与 rCore 新增/修改脚本副本和 diff 快照）。未修改 rCore 受跟踪内核源码：P18 批次的模式/探针仅修改隔离容器 `/src` 临时副本。宿主机原有未提交修改（如 `team_planner.py` 的确定性规划优化）保持原样并如实反映在结果中。

## 3. 逐项验收状态表

| 实验 | 基线数（已实现/计划） | 计划样本 | 实际样本 | 成功数 | 失败数 | 复算状态 | 结论/状态 |
|---|---:|---|---:|---:|---:|---|---|
| E01 域调度公平性 | 2 / 3 | 30 块新批（未跑）；历史 10 块 | 600 配对行（12 配置×5 指标×10 块） | 全部有效 | 0 | 已复算（seed 20270102） | PARTIAL：缺 B1 静态权重；仅历史 10 块 |
| E02 上下文 COW | 2 / 3 | 30 块新批（未跑）；历史 10 块 | 1800 配对行（30 配置×6 指标×10 块） | 全部有效 | 0 | 已复算 | PARTIAL：缺 B1 序列化 IPC；10 块 |
| E03 消息等待 | 2 / 4 | 30 块×多基线/间隔扫描（未跑全） | 120 配对行（delay 60 + whole-graph 60） | 全部有效 | 0 | 已复算 | PARTIAL：缺忙轮询/退避与间隔扫描；无 CPU 时间 |
| E04 ACG 调度 | 5+ / 6 臂 | 900 核心样本 | 900 | 900 | 0 | 已复算 | PARTIAL：缺 pool×kernel 严格配对、多层/不均衡图 |
| E05 动态组装 | 2 / 3 | p1417 6 块 + E12 各 30 | 24 配对行 + E12 数据 | 全部有效 | 0 | 已复算 | PARTIAL：缺静态规则基线与 L1–L5 |
| E06 协作下沉与通信 | B0–Ours 5 层 / 6 臂 | 900 核心 + 180 RTT | 1080 | 1080 | 0 | 已复算 | PASS（主批）；RTT 为 10 块探索性 |
| E07 自然语言组队 | 1 / 3 | — | 120 模型规划尝试（60+60） | 97（两轮分别 38+59） | 23 | 基本统计已复算 | PARTIAL：缺 B0 关键词规则与 NL 改写集 |
| E08 自主协商与委派 | 2 / 3 | 6 块×2 场景×2 策略 | 24 配对行（e8.csv 归档） | 24 | 0 | 已复算 | PARTIAL：缺 B1 宿主集中判断；6 块 |
| E09 故障恢复 | 2 / 2 | 6 对恢复 + 5 类×20 故障 | 6 对 + 100 故障记录 | 6/6、100/100 | 0 | 已复算 | PARTIAL：含容器重启、预算不等；缺执行阶段等价对照 |
| E10 权限与隔离 | 3 / 3 | 10 次启动 + 宿主测试 + B0/B1 实测 | 10 boot 日志 + 43 项宿主用例 + B0 100 试次 + B1 120 试次 | Ours 10/10；B0 70/100；B1 110/120 | 0 | 原始 JSONL/日志归档 | PARTIAL：B0/B1 为策略/功能层基线，缺内核等价能力委托/epoch 对照 |
| E11 资源治理 | 1 / 3 | 108 团队 + 55 准入 | 108 团队 + 55 busy 请求 | 108/108、55/55 拒绝 | 0 | 已汇总 | PARTIAL：缺 B0/B1 与 300 轮 |
| E12 真实模型端到端 | 5 / 5 | 150 正式 + 30 pilot（pilot 单列） | 150 正式 | 130 | 20 | 已复算 | PASS（五臂各 30 次；失败均为业务输出不匹配，样本全部保留） |

基线数与样本明细、逐条证据路径见 `EXPERIMENT_MATRIX.csv` 与各 `E*/plan.csv`、`E*/report.md`。

## 4. 各实验要点与边界

### E01 执行域调度公平性 — PARTIAL
- 历史证据（P11，10 块，`E01/raw/block_medians.csv`）：Burn B64-W1 的 Jain 中位数 0.3498 → 0.9979（配对差 +0.6499，[0.6310, 0.6542]），B 域份额 97.60% → 34.03%（−63.61 个百分点）；Yield B64-W1 Jain 0.3753 → 1.0000（+0.6247），B 份额 94.13% → 33.33%。全部 B 组规模（12 个可配对配置）复算见 `E01/summary.csv`。
- 未实现/未运行：B1 静态权重；30 块新批；P95/P99 等待、上下文切换、调度器开销未采集。不得将历史 10 块伪装为 30 块正式结果。

### E02 上下文共享与内存复制 — PARTIAL
- 历史证据（P11 E3，10 块）：P8-B4 修改 0/1/4/8 页时，写入帧数 copy=40 恒定，cow=8/12/24/40（Δ −32/−28/−16/0，块内常量）；耗时配对差分别 −0.18 [−3.77, 2.86]、−0.84 [−3.05, 2.32]、+2.04 [−1.18, 4.78]、+5.80 [−0.20, 8.98] ms，四档均跨 0。
- 缺失：B1 序列化+IPC；峰值物理页/回收后残留帧未入主表；30 块新批。写入帧数不是峰值内存。

### E03 消息等待与通信 — PARTIAL
- P15 delay/main 30 块复算：空轮询 483.5 → 0（Δ −483.5，[−517.0, −454.0]）；单条送达延迟 362.7 → 733.9 µs（Δ +362.55，[351.05, 394.15]）；整图耗时差 Chain −0.03 ms（区间跨 0），Strict join +7.51 ms [7.07, 7.82]（阻塞更慢）。注：区间按 P18 统一种子复算，与 P15 原报告末位略有差异。
- 缺失：忙轮询 B0、定时退避 B2、消息间隔 0–50 ms/发送者 1–8 扫描、CPU 执行时间（不得用 misses 换算 CPU 节省）、P95/P99。P15 tuning 的 hand/slow 原始补测已归档 `E03/raw/`。

### E04 ACG 协作调度 — PARTIAL
- 新批 `P18_batch_vBZeVAYx`（30 块×5 图×6 模式）配对摘要见 `E04/summary.csv`。例如：`host vs serial` 五图显著变慢（+10.61 至 +51.15 ms，区间均 >0）；`b2 vs serial` 除 Strict join 外区间跨 0（strict Δ −0.58 [−0.94, −0.06]）；`k vs b2`、`inline vs b2` 均跨 0（见 E06 同批）。
- Worker 复用（历史 P15 reuse，30 块）：`b2 → pool` 总耗时五图分别降低 75.1%、40.4%、27.8%、45.8%、19.9%，95% 区间均低于 0；该收益包含进程创建/启动/IPC/上下文传递变化，不能单独归因于 fork。
- 缺失：复用 Worker 同时比较用户态等待 vs 内核辅助等待的严格配对（当前无 pool+kernel-wait 模式）；多层扇出/负载不均衡图；因此 PARTIAL。

### E05 动态异构智能体组装 — PARTIAL
- P15 p1417 6 块复算：healthy 耗时 2510.2 → 2027.4 ms（Δ −527.70，[−595.2, −472.0]），启动实例 6 → 5；mixed 耗时 Δ −36.54 ms（区间 [−75.0, 48.3] 跨 0），实例 6 → 6；块内全部成员释放、同对报告哈希一致（原始 p1417 与 P14-17 回执）。
- 缺失：B1 静态规则组队、L1–L5 五级任务等级、Token/模型调用（该数据是固定模型回复）。E12 的告警业务仅覆盖 L5 类业务，不替代 L1–L5。

### E06 协作能力下沉与通信成本 — PASS（主批）
- 新批 `P18_batch_vBZeVAYx`，30 块 ×5 图 ×6 模式（B0 serial、B1 host、B2 pack、B3 b2、Ours k、Ours 变体 inline），同一内核构建。
- **E06 关键结果**（实验减基线，配对块 bootstrap 10,000 次，种子 20270102，详见 `E06/summary.csv`）：
  - `b2 vs host`：Chain −33.72 [−34.96, −30.35]、Diamond −15.55 [−16.21, −14.83]、Strict join −10.88 [−11.26, −10.59]、Wide −31.95 [−35.49, −29.86]、File patrol −51.96 [−54.18, −48.45] ms；五图区间均 <0。
  - `b2 vs pack`：五图 −10.13 至 −51.51 ms，区间均 <0。
  - `pack vs host`：Chain −3.21 [−4.52, −1.33]、Strict join −0.42 [−0.89, −0.29] 显著；Diamond/Wide/Patrol 区间跨 0（−0.34 至 −1.95 ms）。
  - `k vs b2`：五图中位差 −0.43 至 +0.02 ms，区间全部跨 0；`inline vs b2` 与 `inline vs serial` 也全部跨 0。**没有观察到内核集合等待/内联计划校验的额外加速**。
- **Bridge RTT 敏感性（探索性，10 块，strict 图，单独 study=rtt，不并入主批）**：`E06/rtt_summary.csv`。`host` 的 Guest ms 在 10/20/50 ms 档相对 0ms 增加约 +40.1/+79.9/+202.7 ms；`pack` 约 +10.1/+20.3/+51.0 ms；`inline` 基本不变（各档区间均跨 0）。注入方式为宿主每次写命令/响应 NEXT 时 sleep(rtt_ms)，属模拟敏感性，不是新硬件/网络实测。
- 限制：五张内置静态图、单 hart；`prep_ms` 含建管道/fork/身份查询/发送请求（不是 fork 独占）；Guest `ms` 与宿主 `wall_ms` 不同边界；无多层/不均衡图。

### E07–E11 历史归档（均 PARTIAL）
见 `E07/report.md` 至 `E11/report.md` 与 `E*/summary.csv`：
- E07：E7 round1 38/60、round2(pooled) 59/60；规划消融 alerts（30 对，本地规划中位 3473.3 ms vs 模型规划 4515.4 ms，Token 173 vs 709.5）与 checklist（15 对，2839.6 vs 3686.7 ms，Token 167.7 vs 909.7）。缺关键词规则 B0 与 NL 改写集。
- E08：healthy/mixed 各 6 对，配对摘要见 `E08/summary.csv`；缺宿主集中判断基线。
- E09：local vs restart 6 对，总耗时中位 5962 vs 10293 ms，Δ −4212 [−4927, −3801] ms（含 Docker 启停/预算差异，不是纯重调度）；故障治理 5 类×20 次全部符合预期、无报告写入。
- E10：10 次独立 QEMU 启动日志（cap_smoke/context_smoke）与宿主 41 项通过/2 项跳过（14+27 passed）归档；新增 Host-Linux B0（WSL uid 1000，10 场景×10=100 次，70/100 符合工作区约束预期；path/symlink/hardlink 逃逸为负向）与 B1 用户态工具权限（ChatPermissionService，12 场景×10=120 次，110/120；hardlink 别名绕过词法路径检查）；两组均无 capability 委托/epoch，B1 无内核内存隔离；有限用例通过不代表通用安全。E10 保持 PARTIAL。
- E11：108 个连续团队全部成功、成员释放；55 次额外准入请求均 TEAM_BUSY，中位拒绝耗时约 48.4 ms；单活动团队限制保留，不当作并发吞吐；缺 B0/B1 与 300 轮。

## 5. E12 真实大模型与外部框架端到端对照（P18 新批）

- 批次：`E12/raw/formal.jsonl`（150 行；5 blocks ×6 告警输入 ×5 臂，每臂 30 次）；Pilot `E12/raw/pilot.jsonl`（30 行）单独存放，不纳入统计。Manifest：`E12/raw/formal.manifest.json`（开始 2027-01-02T09:15:50Z，DeepSeek `deepseek-flash`，镜像 `rcore-oscode-guest:p1417`，LangGraph 0.6.11）。每次尝试使用全新临时 Guest；计时从输入准备完成到报告回读，包含真实网络请求，不含 Guest 启动与建数。
- 各臂汇总（bootstrap 10000 次、seed 20270102 的成对区间见 `E12/overall_effects.csv` 与 `E12/paired_effects.csv`）：

| 臂 | 基线 | 尝试 | 成功 | 成功率 | 中位 ms | P95 ms | 平均 Token | 平均调用 | 平均 RPC | 平均角色 | C_token/成功 | C_time/成功 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| dynamic | Ours | 30 | 30 | 100.0% | 4124.6 | 5478.8 | 173.0 | 2.00 | 22.67 | 5.83 | 173.0 | 4288.4 |
| fixed | B1 | 30 | 30 | 100.0% | 4194.8 | 5618.7 | 173.0 | 2.00 | 22.93 | 6.00 | 173.0 | 4379.6 |
| single | B0 | 30 | 26 | 86.7% | 1508.6 | 2785.8 | 140.6 | 1.00 | 6.00 | 0.00 | 162.2 | 2032.3 |
| python_dag | B2 | 30 | 22 | 73.3% | 1454.8 | 2404.8 | 140.6 | 1.00 | 6.00 | 0.00 | 191.7 | 2177.3 |
| langgraph | B3 | 30 | 22 | 73.3% | 1487.1 | 2069.1 | 140.5 | 1.00 | 6.00 | 0.00 | 191.5 | 2207.1 |

- 各场景通过数（每格 5 次，共 6 场景）：single 5/5/5/3/4/4（healthy/alert/unknown/mixed/burst/incomplete，合计 26）；fixed 全部 5/5（30）；python_dag 4/4/5/1/4/4（22）；langgraph 5/4/5/1/3/4（22）；dynamic 全部 5/5（30）。20 次失败全部是 `wrong_output`（模型输出与独立预期不一致），失败样例的时间与 Token 已保留；失败按臂：single 4、python_dag 8、langgraph 8。
- 总体配对效应（实验臂 − 基线臂，n = 30 个 block×case 配对，10,000 次 bootstrap，seed 20270102）：
  - `fixed → dynamic`：耗时 +21.65 ms，95% CI [−217.03, +188.96]（跨 0）；Token 0、RPC 0；成功率同为 100%。dynamic 在 healthy 输入上跳过核验，平均实例 5.83 vs 6.00，因此 RPC 均值 22.67 vs 22.93；没有观察到动态团队相对固定团队的耗时优势。
  - `fixed → single`：耗时 −2578.1 ms [−2726.0, −2422.9]；Token −33 [−34, −32]；RPC −17 [−17, −17]；成功率 86.7% vs 100%。
  - `fixed → python_dag`：耗时 −2647.9 ms [−2926.4, −2528.8]；Token −33 [−34, −32]；RPC −17；成功率 73.3% vs 100%。
  - `fixed → langgraph`：耗时 −2597.9 ms [−2808.1, −2405.1]；Token −34 [−34, −32]；RPC −17；成功率 73.3% vs 100%。
  - 三者之间（共用同一 Prompt/模型/一次调用）：`single → python_dag` 耗时 −23.6 ms [−159.7, +58.0]，`single → langgraph` −30.3 ms [−164.7, +50.8]，`python_dag → langgraph` +63.1 ms [−9.2, +141.0]；Token/RPC 差均为 0。**外加 Python DAG/LangGraph 编排没有带来可分辨的额外耗时**（本机进程内框架开销 < 约 0.1 s 量级且区间跨 0）。
- 结论与适用边界：
  - 固定团队与动态团队在本告警业务上均 30/30 通过；动态团队当前对标准 goal 走确定性本地规划（`_determinate_plan`），模型调用 2 次、173 Token，与 fixed 相同，**不包含规划模型调用**；因此本批不能用于量化“动态模型规划”的开销或收益。旧 E12 的 3 次调用/709.9 Token 属于历史代码快照，已单独保留旧 `raw/e12.jsonl`，未混合统计。
  - `single/python_dag/langgraph` 共用同一 Prompt、同一模型与一次调用预算，因此可在系统编排层面比较；它们的准确率低于 Guest 内核算子路径（86.7%/73.3% vs 100%），算法路径不同，不把准确率差异归因于“智能体数量”或内核。
  - 真实模型耗时受共享宿主与网络服务时段影响；本批速率/延迟仅代表 2027-01-02 该时段 DeepSeek Flash 服务下的观测。

## 6. 失败、修复与未解决问题

### 6.1 运行失败与修复记录
1. P18 新批第一次构建：自加 `P18_COUNTS` 打印访问不存在字段 `Counts.waits`，编译失败；移除该多余打印后第二次构建成功。主批样本未受影响。
2. P15 tuning `follow_probe` 与当前工作树 `series()` 的重复 `let mut state = work.graph.start();` 冲突；P18 以 `fn execute(...)` 完整锚点实现等价补丁，未改 P15 原文件或受跟踪源码。
3. P18 新批末尾负向协议检查因断言 `metrics=="0"`（实际 `metrics=1`）触发退出码 1；此时 1080 条主样本已全部写入并由 `docker cp` 拷出。`boots/999/serial.log` 证实非法 inline 计划 `error=-22, spawned=0, domain_release=0`；`trial.py` 已修正断言，`E06/raw/p18_batch/checks.log` 记录了事故与证据。
4. 原 `zhiyi-rcore-dev` 容器处于 Restarting；P18 所有构建通过 `docker run --rm` 独立容器完成，不使用该异常容器，也不清理它。

### 6.2 未解决问题（如实）
- E01/E02/E03 的新多基线（静态权重、序列化 IPC、忙轮询/退避、间隔/发送者扫描）未实现/未运行；E01/E02 仅有历史 10 块。
- E04 缺 pool×kernel-wait 严格配对与多层/不均衡图。
- E05/E08/E11 缺 B0/B1 基线；E10 已补 Host-Linux B0（70/100）与用户态 B1（110/120）策略层实测，但缺内核等价 capability 委托/epoch 对照；E07 缺关键词规则与 NL 改写集；E09 缺执行阶段等价对照；E11 缺 300 轮连续测试。
- E12 当前代码的 `dynamic` 臂在标准 goal 上走确定性本地规划（不调用规划模型），因此不能用于量化“动态模型规划开销”；如需要，应设计非标准 goal 或在旧提交快照另跑并保留原代码状态。
- E12 仅覆盖告警分诊单一业务，未新增数值汇总/去重/差异检测业务；真实模型时间受网络与共享宿主影响。
- `zhiyi-rcore-dev` 容器重启循环未处理（与 P18 隔离实验无关）。

## 7. 审计与复算结果

- `validation/audit.py --write-checksums --recompute`：**PASS，56 项检查全部通过、0 FAIL**（见 `validation/audit.json`、`validation/regression.log`）。覆盖：配置/记录一致性、样本完整性与唯一性、缺失配对、成功标识与独立业务输出、报告哈希、资源释放、失败保留、统计与 bootstrap CI 复算、全部归档文件（含结果图及源表）的 SHA-256 校验、状态合法性与模拟数据混入检查。
- 统一统计：bootstrap 10,000 次，种子 20270102；单项探索性 95% 区间，不做多重比较校正；历史数据保留原 `ci_source` 并可由 P18 统一复算（见 `analysis/confidence_intervals.csv`）。
- 所有正式结论的原始数据路径：
  - E01/E02：`E01/raw/block_medians.csv`、`E02/raw/block_medians.csv`（P11 results 副本）
  - E03：`E03/raw/delay.csv`、`E03/raw/p15_main_samples.csv`、`E03/raw/p15_tuning_*.csv`
  - E04/E06：`E06/raw/p18_batch/`（`samples.csv`、`boots/*/serial.log`、`images.sha256`、`sources.sha256`、`checks.log`）
  - E05：`E05/raw/p1417.csv`；E07：`E07/raw/e7.jsonl`、`e7pool.jsonl`、`raw/rcore-plan/`
  - E08：`E08/raw/e8.csv`；E09：`E09/raw/e9.jsonl`、`faults.jsonl`；E10：`E10/raw/e10/*/serial.log`、`mission.xml`、`govern.xml`、`b0_host_linux/trials.jsonl`、`b1_userspace/trials.jsonl`；E10 分析表 `b0_summary.csv`、`b1_summary.csv`、`permission_baseline_scenarios.csv`、`permission_baseline_comparison.csv`
  - E11：`E11/raw/e11.jsonl`、`stress.jsonl`；E12：`E12/raw/formal.jsonl`（正式）、`pilot.jsonl`（试跑单列）、旧 `raw/e12.jsonl`（历史）
- 绘图长表：`analysis/plot_long.csv`；对比/效应/置信区间/Pareto/失败表见 `analysis/`。
- P18 结果图（nature-figure / Python 后端，183 mm 双栏，13 张，覆盖 E1–E12 全部实验编号）：主结果 4 张为 `figures/P18_Fig1_dispatch_execution_effects.*`（E4/E6 配对效应）、`P18_Fig2_absolute_elapsed_by_mode.*`（各模式绝对耗时中位数）、`P18_Fig3_e12_five_arm_comparison.*`（E12 成功率/耗时/成功任务成本）、`P18_Fig4_bridge_rtt_sensitivity.*`（RTT 敏感性）；历史补充 8 张为 `P18_Fig5_historical_E1_domain_scheduling.*`（E1）、`P18_Fig6_historical_E2_copy_on_write.*`（E2）、`P18_Fig7_historical_E3_message_waiting.*`（E3）、`P18_Fig8_E11_continuous_run_trend.*`（E11）、`P18_Fig9_historical_E5_dynamic_assembly.*`（E5）、`P18_Fig10_historical_E7_natural_language_team.*`（E7）、`P18_Fig11_historical_E8_negotiation_delegation.*`（E8）、`P18_Fig12_historical_E9_fault_recovery.*`（E9）；`P18_Fig13_historical_E10_permission_isolation.*` 为 E10 综合图（Ours 10 boots×10 串口检查 + 宿主 pytest 41/43，以及 Host-Linux B0 70/100、用户态 B1 110/120 实测）。全部通过源码预检 22 PASS、面板对齐门、PDF 字号（最小 5.3–6.6 pt）与碰撞审计（13 图全部 PASS）；中文图注与源表见 `figures/FIGURES_README.md`。
- PPT 用图：完整版 13 页 `figures/ppt/P18_figures_slides_13slides.pptx`（16:9，备注含中文图注；生成时原 8 页 `P18_figures_slides.pptx` 被 WPS 占用未覆盖）与 13 张 `figures/ppt/slides/*_slide.png`（4000 × 2250），源图哈希与页面清单见 `figures/ppt/ppt_manifest.json`。

## 8. 复现命令与新增/修改文件清单

见 `RUNBOOK.md` 第 1–3 节。新增文件（未提交 Git，未改动受跟踪内核源码）：
- 宿主：`ops/scripts/qa/benchmark/p18_e12_framework.py`、`p18_archive.py`、`p18_env.py`；`output/rcore-P18/` 全部归档（含 `validation/audit.py`）。
- rCore：`docs/experiments/p18/{probe_p18.py,trial.py,run.sh}`（均在 WSL `/home/lzx/rCore-Tutorial-v3`，未提交）。
- 原有两个仓库的未提交改动保持原样，清单见 `environment/host.json`、`environment/guest.json`、`sources/host/`、`sources/rcore/`（diff 快照）。
- 镜像：`environment/images.json`；源文件 SHA-256：`environment/source.sha256`；归档文件 SHA-256：`validation/checksums.sha256`。
