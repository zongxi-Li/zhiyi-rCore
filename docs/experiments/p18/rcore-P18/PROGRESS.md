# P18 PROGRESS（最终）

完成时间：2027-01-02。本文件记录实际执行路径、已完成/未完成范围与可续跑入口。所有结论以 `FINAL_REPORT.md`、各 `E*/report.md`、`validation/audit.json` 为准。

## 阶段状态总览

| 阶段 | 状态 | 实际完成内容 |
|---|---|---|
| P18-1 审计与基础设施 | 完成（归档） | 两仓库/镜像/容器/既有 E1–E12 审计；`AUDIT.md`、`BASELINES.md`、`PROTOCOL.md`、`RUNBOOK.md`、`EXPERIMENT_MATRIX.csv`、`environment/`、`sources/`；隔离脚本与离线审计脚本 |
| P18-2 内核基础机制（E1–E3） | PARTIAL（复用历史 + 缺口如实记录） | E1/E2 复用 P11 历史 10 块；E3 复用 P15 30 块 poll vs blocking；未实现 B1 静态权重、序列化 IPC、忙轮询/退避等新基线 |
| P18-3 ACG 与执行位置（E4/E6） | E4 PARTIAL；E6 PASS | 新增 P18 30 块统一批次（900 核心样本）+ 10 块 RTT 敏感性（180 样本）；E4 缺 pool×kernel 严格配对与多层/不均衡图 |
| P18-4 动态协作与治理（E7–E11） | PARTIAL（历史归档） | 复用并复算 E7–E11 原始数据；补齐 `E*/report.md` 与统一表；缺部分多基线与新测试集 |
| P18-5 真实模型与外部框架（E12） | PASS（新正式批完成） | 五臂真实 DeepSeek 正式批 150 次（每臂 30）+ pilot 30（单列）；审计全部通过 |
| P18-6 消融、统计、归档与自检 | 完成（归档） | `analysis/` 全部表、`ablation/ablation_map.csv`（A1–A8 机制级证据，不伪造 A0 统一消融）、`validation/audit.py --write-checksums --recompute`：56 项 PASS / 0 FAIL |

## 实际执行记录

### 1. 审计与准备（P18-1）
- 宿主：`master@683434da250ff2d5f1ee02392ce3c0bf231abeb6`；原有未提交修改保留（`team_planner.py`、测试文件、未跟踪 `rcore_eval*.py` 等）。
- rCore：`main@ef6ab1481b40e95426edfb04579c8c3eba0c63ff`；原有未提交修改保留（`os/` 与 `user/src/acg/` 等）；新增 `docs/experiments/p18/{probe_p18.py,trial.py,run.sh}`（untracked，未提交）。
- 镜像：`zhiyi-rcore-dev:consolidated`（sha256 `f715f75b…`）用于隔离构建；`rcore-oscode-guest:p1417` 用于 E12；常驻 `zhiyi-rcore-live` 未触碰；`zhiyi-rcore-dev` 容器 Restarting 已记录、不使用。
- 已生成环境指纹：`environment/{host,guest,images}.json`、`environment/source.sha256`、`sources/host` 与 `sources/rcore`（含脚本副本、未提交 diff 与 status）。

### 2. 新批 A：E4/E6 多基线（rCore）
- 运行命令：`bash docs/experiments/p18/run.sh 30 10`；实际批次目录 `/home/lzx/rCore-Tutorial-v3/os/target/p18-vBZeVAYx`，已归档到 `E06/raw/p18_batch/`（`RUN_ID.txt=p18-vBZeVAYx`）。
- 结果文件：`samples.csv` 1080 条数据（900 core + 180 rtt）、`boots/0..29/serial.log`、`boots/999/serial.log`、`checks.log`、`sources.sha256`、`images.sha256`、`version`、`image-id`、`head`、`build.log`。所有核心样本 `ok=1 balanced=1 metrics=1 error=0 spawned=reaped`；30 个 block 完整。
- 修复记录（保留在案）：
  1. 第一次构建失败：自加观测打印引用不存在的 `Counts.waits`；移除此多余打印后重新构建成功。
  2. P15 `follow_probe` 与当前含 `series()` 的 executor 冲突（重复的 `let mut state = work.graph.start();`）；`probe_p18.py` 以更长的 `fn execute(...)` 锚点完成等价修改，未改 P15 原始脚本与受跟踪源码。
  3. 主样本全部完成后的负向协议检查因断言 `metrics=="0"`（实际 `metrics=1`）退出 1；1080 条数据已由 `docker cp` 完整拷出。`boots/999/serial.log` 保留 `error=-22, spawned=0, domain_release=0` 证据；`trial.py` 断言已修正为 `metrics=="1"`。
- 关键结果（详见 `E06/report.md`、`E04/report.md`）：
  - `b2 vs host` 整图耗时五图配对中位差 −10.88 至 −51.96 ms，区间均 <0。
  - `pack vs host` 仅 Chain −3.21 [−4.52, −1.33]、Strict −0.42 [−0.89, −0.29] 显著；其余三图跨 0。
  - `b2 vs pack` 五图 −10.13 至 −51.51 ms，区间均 <0。
  - `k vs b2` 与 `inline vs b2` 五图区间全部跨 0（未观察到内核集合等待额外收益）。
  - RTT 敏感性（10 块，探索性，单独 `study=rtt`）：host/pack 的 Guest ms 随注入 RTT 近似线性增加（50ms 档约 +203 ms / +51 ms），inline 不变。

### 3. 新批 B：E12 五臂真实 DeepSeek
- Pilot：`python ops/scripts/qa/benchmark/p18_e12_framework.py --blocks 1 --output output/rcore-P18/E12/raw/pilot.jsonl` → 30 行（6 场景×5 臂），单列不计入正式统计。
- 正式：`--blocks 5 --output output/rcore-P18/E12/raw/formal.jsonl` → 150 行，每臂 30 行，每场景每臂 5 行；5×6 网格完整；150 个 boot 全部唯一。Manifest：`E12/raw/formal.manifest.json`（开始 2027-01-02T09:15:50Z，DeepSeek `deepseek-flash`，LangGraph 0.6.11，镜像 `rcore-oscode-guest:p1417`）。
- 结果（详见 `E12/report.md`）：
  - 通过：dynamic 30/30、fixed 30/30、single 26/30、python_dag 22/30、langgraph 22/30；失败 20 条均为 `wrong_output`，全部保留时间与 Token。
  - 耗时中位：dynamic 4124.6 ms、fixed 4194.8 ms、single 1508.6 ms、python_dag 1454.8 ms、langgraph 1487.1 ms；平均 Token 分别 173/173/140.6/140.6/140.5。
  - `fixed→dynamic`：+21.7 ms [−217.0, +189.0]，Token/RPC 差 0；成功率均 100%。
  - `single→python_dag`：−23.6 ms [−159.7, +58.0]；`single→langgraph`：−30.3 ms [−164.7, +50.8]；Token/RPC 差 0。
  - 当前代码 `dynamic` 对标准 goal 走 `_determinate_plan` 确定性本地规划（2 次模型调用、173 Token，与 fixed 相同），不包含规划模型调用；旧 E12 的 3 次/709.9 Token 为历史代码快照，旧文件保留 `E12/raw/e12.jsonl`，不混算。

### 4. 历史证据归档（P18-4 / P18-5 相关）
- `p18_archive.py` 已生成并复算全部 E01–E12 canonical `samples.csv`/`summary.csv`/`report.md`、`analysis/{comparisons,paired_effects,confidence_intervals,pareto,failures,plot_long}.csv`、`ablation/{ablation_map.csv,README.md}`。
- E07–E11 原有 JSONL/CSV/日志已归档；未新增的基线保持 NOT RUN/PARTIAL，无模拟/硬编码数据。
- E12 旧批 `raw/e12.jsonl`（90 次）与 `raw/noexample.jsonl` 保留为历史证据，不与 P18 正式批合并。

### 5. 结果图（P18 图 13 张 + PPT 导出）
- 已用 `nature-figure` 工作流（Python 后端）生成 `output/rcore-P18/figures/` 下 13 张图：主结果 4 张为 E4/E6 配对效应图、E4/E6 绝对耗时中位数图、E12 五臂对照图（成功率 Wilson 区间 + 时长散点 + 成功任务成本）、E6 Bridge RTT 敏感性图；历史补充 8 张为 E1 域公平调度（P11 10 块）、E2 写时复制（P11 10 块/30 配置）、E3 消息等待（P15 30 块）、E11 连续运行与准入治理（P15 108 团队 + 55 压力请求）、E5 动态组装（P15 6 对）、E7 自然语言组队（P15 两轮 120 次 + rcore-plan 对照）、E8 自主协商与委派（P15 6 对）、E9 故障恢复与容错（P15 6 对 + 100 次故障治理）；E10 综合图 Fig13 同时包含 Ours（10 QEMU 启动×10 串口检查 + 宿主 pytest）、Host-Linux B0（10 场景×10，70/100）与用户态 B1（12 场景×10，110/120）实测。每图含 PDF/SVG/PNG/TIFF、alignment/collision/text-audit JSON 与 `source_data/`（29 个派生 CSV）；说明与中文图注见 `figures/FIGURES_README.md`。
- 质检：源码预检 22 PASS / 0 FAIL；面板对齐门除 Fig2 单面板 NOT APPLICABLE（标题间距检查通过）外全部 PASS；PDF 字号最小 5.3–6.6 pt；碰撞审计 13 图全部 PASS。
- PPT 导出：`figures/export_p18_ppt.py` 基于最终 600 dpi PNG 生成 13 张 16:9（4000 × 2250）幻灯片 PNG 与 13 页 `figures/ppt/P18_figures_slides_13slides.pptx`（备注栏含中文图注/限制），不重绘科学图形；原 8 页 `P18_figures_slides.pptx` 因 WPS 占用未被覆盖，关闭占用后可重跑写回同名。源图哈希与页面清单见 `figures/ppt/ppt_manifest.json`。

### 6. 最终审计
- 命令：`python output/rcore-P18/validation/audit.py --root output/rcore-P18 --write-checksums --recompute`
- 结果：**PASS**，56 项检查全部通过、0 FAIL（`validation/audit.json`、`validation/regression.log`）。覆盖：配置/记录一致性、样本完整性与唯一性、缺失配对、成功标识与独立业务输出、报告哈希、资源释放、失败保留、统计与 bootstrap CI 复算、文件 SHA-256（归档文件含 13 张图、29 个源表与 13 页 PPT 导出）、状态合法性与模拟数据混入检查。

## 未解决/缺口（保留）
- E01/E02/E03 新多基线（B1 静态权重、序列化 IPC、忙轮询/定时退避、消息间隔与发送者规模扫描）未实现/未运行；E01/E02 仍只有历史 10 块。
- E04 缺 Worker 复用×内核等待的严格配对及多层/不均衡图。
- E05/E08/E11 缺 B0/B1 对照；E10 已补 Host-Linux B0（100 试次，70/100）与用户态 B1（120 试次，110/120）策略层实测，并合入 Fig13 综合图（Ours/B0/B1 四面板）；E07 缺关键词规则与 NL 改写集；E09 缺排除容器启动的执行阶段等价对照；E11 缺 300 轮连续运行。
- E12 仅覆盖告警分诊一个业务；`dynamic` 当前走确定性本地规划，不能量化动态模型规划开销；真实模型耗时受服务时段/网络影响。
- `zhiyi-rcore-dev` 容器 Restarting 未处理（不影响隔离 `docker run --rm` 实验，未清理他人容器）。

## 续跑入口
- E12 断点续跑：重跑 `python ops/scripts/qa/benchmark/p18_e12_framework.py --blocks 5 --output output/rcore-P18/E12/raw/formal.jsonl`（自动跳过已完成 (block,case,arm)）。
- 重建归档/分析：`python ops/scripts/qa/benchmark/p18_archive.py`。
- 刷新环境/源快照：`python ops/scripts/qa/benchmark/p18_env.py`。
- 最终审计：`python output/rcore-P18/validation/audit.py --root output/rcore-P18 --write-checksums --recompute`。
- 新批 A 复现（WSL，需 `zhiyi-rcore-dev:consolidated`）：`bash docs/experiments/p18/run.sh 30 10`（新批次目录需复制到 `E06/raw/p18_batch/` 并更新 `RUN_ID.txt`）。
