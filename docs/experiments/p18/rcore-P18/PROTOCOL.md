# P18 冻结实验协议（PROTOCOL）

冻结时间：2027-01-02（在 P18 新批次运行前写入；后续若需变更，必须在 `PROGRESS.md` 记录变更前后差异与原因，并新建批次，不覆盖旧批次）。

## 1. 通用统计口径

- 配对单位：独立冷启动/独立 Guest 的 block。同一 block 内各 arm 的执行顺序轮换（rotated），以抑制时间漂移。
- 主估计量：配对差 = 实验组 − 基线组；先对每 block 计算配对观测（或 block 内重复的中位数），再取跨块中位数作为点估计。
- 置信区间：按 block 有放回整块 bootstrap，重采样 **10,000** 次，报告 2.5%/97.5% 分位点（排序后第 250 与 9750 个，或按现有脚本索引 249/9749）；**种子 20270102**（P18 新分析统一）。历史数据保留其原报告区间并在字段 `ci_source` 标注。
- 多重比较：所有区间为单项探索性区间，不做多重比较校正；报告必须写明这一限制，不将“区间不跨 0”表述为经确证的因果结论。
- 样本量：新内核正式主比较目标 ≥30 个独立配对块；pilot 不计入正式样本。历史 10 块（P11）仅作历史/回归证据。E12 真实模型每主要方案 ≥30 次可核对尝试（6 场景 ×5 块）；pilot 独立存放并排除出正式统计。
- 成功率必须同时报告分子/分母；n=0 时成本指标未定义（不写 0）。
- 失败、超时、异常尝试全部保留；不得无依据删除离群点。不同镜像/驱动/内核/模型版本分批记录，不跨批合并主比较。
- 单位：耗时统一 ms（消息送达单独 µs 并注明）；Token 为 DeepSeek 返回 usage 求和；CPU 时间与 wall time 分开；Guest 时钟与宿主时钟不混合。
- 计时边界：每个样本在 canonical 表记录 `timing_scope`；p1417/E12 排除 Guest 启停与数据准备；P15 `ms` 从工作负载初始化后至图执行返回，`wall_ms` 从宿主驱动发命令到再次见到 prompt（含 3 ms/字节节流）；`prep_ms` 为建管道/fork/身份查询/发送请求，止于放行信号前。

## 2. 新批次 A：E4/E6 多基线（rCore，`docs/experiments/p18`）

- 目的：在单一内核构建、单一驱动下对齐 E4（同层派发）与 E6（Guest 本地推进/内核辅助）基线，并做 Bridge 附加 RTT 敏感性。
- 构建：`zhiyi-rcore-dev:consolidated` 隔离临时容器；`COLLAB_FLAGS='--features collab-metrics,acg-wait-all'`；仅修改临时副本（probe_p18.py 链式复用 P15 插桩），不修改仓库受跟踪源码。
- 模式：
  - `serial`：逐个节点串行派发（B0）
  - `host`：每批由宿主响应 `NEXT` 下发掩码（B1 宿主逐批）
  - `pack`：首次 `NEXT` 由宿主一次发送完整计划、Guest 仍逐批校验后使用（B2 宿主一次下发计划）
  - `inline`：将完整批次计划随 `acg_bench` 命令传入，Guest 在派发首个 Worker 前逐批校验依赖/宽度/结束位置（Guest 本地计划解析+校验）
  - `b2`：Guest 按高度分批、每节点新建 Worker、逐条内核等待回复（B3 Guest 用户态）
  - `k`：Guest 分批后对多目标任务执行内核集合等待 `wait_all`（Ours 内核辅助等待）
- 样本设计：
  - 核心研究（study=core）：30 个独立 block；每个 block 冷启动一次 QEMU；对 5 张固定图（chain/diamond/strict/wide/patrol）各运行 6 个模式各 1 次；块内图顺序与模式顺序均轮换；共 900 个样本。
  - RTT 敏感性（study=rtt）：前 10 个 block；图 strict；模式 host/pack/inline；宿主侧额外延迟 0/1/5/10/20/50 ms（每个宿主写入 Guest 方向，含初始命令写入与每轮 `NEXT` 响应）；独立 `study` 字段，仅作敏感性，不与 core 混算。共 10×6×3=180 个样本。
- 负向协议检查：3 个非法 inline 计划（错误依赖/缺批次/多余批次）必须返回 `error=-22`、`spawned=0`、`domain_release=0`，结果保存于 `raw/p18_batch/checks.log`。
- 验收：`sources.sha256`、`images.sha256`、`head`、`image-id`、`version`、每块 `serial.log` 齐全；`ACG_SAMPLE ok=1 balanced=1 metrics=1 error=0 spawned=reaped`；host exchanges=批次数、pack exchanges=1、inline/b2/k/serial exchanges=0；发现任一断言失败即保留原始并标 PARTIAL/BLOCKED。

## 3. 新批次 B：E12 五臂真实 DeepSeek 正式实验

- 模型：`deepseek-flash`，统一 base_url、温度/推理参数（使用项目既有 `generate_with_runtime_model` 默认配置，不切换模型），共享连接；API Key 仅从本机凭据库读取，不落盘。
- 业务场景：沿用 E12 六种告警输入分布 `healthy, alert, unknown, mixed, burst, incomplete`（每次 3 个 Guest 文件，`scheduler=` 值）；独立预期 `status` 与 `queue`（先 alert 后 unknown，组内保持输入顺序；missing 映射为 unknown）。
- 五臂：
  - `single`（B0）：宿主读取 Guest 文件，直接调用一次 DeepSeek 分类并校验 JSON，经 Guest 写入报告并回读；
  - `fixed`（B1）：Guest 固定团队 `Patrol`，固定计划 `triage,count,verify,save`，模型只做字段选择，Guest 算子分类；
  - `python_dag`（B2）：自研 Python DAG（显式 Node 对象与依赖边：read_inputs→classify→write_report→verify_readback），使用与 `single` 完全相同的 Prompt、模型、一次调用预算和 Guest 报告格式；
  - `langgraph`（B3）：宿主 LangGraph `StateGraph`（相同四节点、相同 Prompt/工具/报告格式），框架版本记录于 manifest；
  - `dynamic`（Ours）：动态规划团队（`plan_team` → `Patrol`，Guest 侧分类/核验/写入）。
- 样本设计：6 场景 ×5 个 block ×5 臂 = 150 次独立尝试；每个尝试使用全新临时 Guest（`rcore-oscode-guest:p1417`，`docker run --rm`）；每个 `(block, case)` 内按 `(case_index+block)%5` 轮换臂顺序；同 block 与跨 block 顺序固定可复现。每次尝试记录 `status/queue/ok`、耗时、模型调用次数、input/output/total tokens、Guest RPC 次数、角色数/实例数、释放数、失败原因。
- Pilot 与正式：先运行 pilot（单独文件，不纳入正式统计）以验证脚本、Guest 与模型可用；正式批次输出到独立文件；若因服务异常中断，按 `(block,case,arm)` 断点续跑并保留已写行与失败行。
- 评分与结论：`ok = (status == expected and queue == target_queue)`；同时报告通过数/尝试数。`single/python_dag/langgraph` 因共用 Prompt 与一次调用，可用于隔离框架编排开销；`fixed/dynamic` 使用 Guest 内置算子，与前三者算法路径不同，不得把准确率差异单独归因于模型或框架；不允许丢弃失败任务的时间与 Token 成本。单位成功任务成本 `C_token=总Token/成功数`、`C_time=总时间/成功数` 在成功数=0 时标注未定义；不把试跑/旧例数据混入正式批。

## 4. 历史数据复用规则

- P11（E1/E2）：10 块历史数据仅作历史证据与回归；状态 PARTIAL，不冒充 30 块正式结果。
- P15（E3/E4/E6）：30 块批次（main/tuning/reuse/delay）可作对应配对有效证据，需在报告注明构建批次、内核/驱动差异；与本轮新批分开呈现。
- E7–E11 既有材料：按原报告与原始 jsonl/csv 归档，保留样本数、边界与限制；未新增的基线如实标 PARTIAL/未运行，不构造数据。
- 既有文件的 CI/种子与 P18 统一复算不一致时，以 `ci_source` 字段区分“原报告值”与“P18 统一种子复算值”，两者并列供审计。

## 5. 环境与异常处理

- 任何实验启动前记录 host/guest/images/source 指纹；运行中不清理他人容器、镜像和数据卷；不触碰 `zhiyi-rcore-live`；不执行 `git reset/clean/commit/push`。
- 失败时保留原始日志与退出码，在 `PROGRESS.md` 记录失败原因、修复与是否新建批次；无法修复的阻塞标 `BLOCKED`。
- 每次归档运行 `validation/audit.py`：核对样本数、重复 boot、配对缺失、成功标识、报告哈希、释放计数、区间复算、文件哈希与未完成标记。
