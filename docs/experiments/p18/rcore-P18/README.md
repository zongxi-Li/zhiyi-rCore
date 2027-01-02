# rCore-P18 · 知弈 AgentOS 多基线对照实验工程

本目录是 P18 阶段（多基线对照实验）的统一归档与证据入口。工作树基线：

- 宿主仓库：`C:\Users\LZX\Desktop\kinlin_ai`（分支 `master`，HEAD `683434da250ff2d5f1ee02392ce3c0bf231abeb6`，含原有未提交修改，未回退）
- rCore 仓库：`/home/lzx/rCore-Tutorial-v3`（分支 `main`，HEAD `ef6ab1481b40e95426edfb04579c8c3eba0c63ff`，含原有未提交修改与新目录，未回退）
- 已有实验材料：`C:\Users\LZX\Desktop\知弈AgentOS_rCore参赛版\E1-E12实验材料`（只读引用，未覆盖）

## 交付原则

1. 不修改、不回退、不删除两仓库原有未提交修改；本轮不执行 git commit/push。
2. 不覆盖既有 E1–E12 原始数据。历史数据在 P18 中以「历史证据 / 回归证据」单独标注批次日、样本数与来源；新采集数据独立成批、独立成目录。
3. 禁止模拟、硬编码或编造结果。本目录所有数值均能追溯到 `raw/` 原始记录或外部既有实验路径；无法取得的指标留空并在审计中说明。
4. 本轮没有 API Key、密码或凭据写入归档；真实模型实验只在内存中读取本机凭据。

## 目录结构

```
output/rcore-P18/
├── README.md           本文件：范围、状态总览、路径索引
├── AUDIT.md            P18-1 对现有 E1–E12 代码/数据/测量边界的审计
├── BASELINES.md        统一基线 B0/B1/B2/B3/Ours 与能力矩阵
├── PROTOCOL.md         冻结的 P18 实验协议、统计口径、验收规则
├── RUNBOOK.md          复现与运行命令
├── PROGRESS.md         分阶段实际进展、卡点与下一步
├── EXPERIMENT_MATRIX.csv  实验×基线×机制矩阵（含状态与证据路径）
├── FINAL_REPORT.md     最终汇总报告（逐项给出状态表）
├── environment/        host.json, guest.json, images.json, source.sha256
├── E01 … E12/          各实验 plan / raw / logs / samples.csv / summary.csv / report.md
├── ablation/           消融与机制拆分（复用已满足条件的配对数据）
├── analysis/           comparisons.csv, paired_effects.csv, confidence_intervals.csv,
│                       pareto.csv, failures.csv, plot_long.csv
├── validation/         audit.py（可离线执行）, audit.json, checksums.sha256, regression.log
├── sources/            P18 新增脚本副本（与两仓库源文件 SHA-256 对应）
```

## 状态总览（最终状态见 FINAL_REPORT.md 与 EXPERIMENT_MATRIX.csv）

| 实验 | P18 状态 | 说明 |
|---|---|---|
| E01 域调度公平性 | PARTIAL | 复用 P11 历史 10 块数据（flat vs fair）；静态权重 B1 未实现，样本数未达 30 块新批次 |
| E02 上下文写时复制 | PARTIAL | 复用 P11 E3 历史 10 块数据（copy vs cow）；序列化 IPC B1 未实现 |
| E03 消息等待与通信 | PARTIAL | 复用 P15 30 块 poll vs blocking 与 ±20 ms 延迟链；busy-poll、定时退避未采集 |
| E04 ACG 协作调度 | PARTIAL | 新增 P18 30 块统一批次（serial/host/pack/inline/b2/k）＋复用 P15 worker 池 30 块；pool×kernel-wait 严格配对、多层/不均衡图缺失 |
| E05 动态异构组装 | PARTIAL | 复用 P15 E5 按需核验 6 对 + E12 固定/动态团队 30 次；静态规则基线与 L1–L5 任务等级未覆盖 |
| E06 协作下沉与通信成本 | PASS | 新增 P18 30 块统一批次（B0–Ours 六臂）＋ 10 块 Bridge RTT 敏感性（单独统计）；k vs b2 五图区间均跨 0 |
| E07 自然语言组队 | PARTIAL | 复用 E7 两轮 60+60 次真实模型规划与 P15 规划消融；关键词规则 B0、NL 改写集未新增 |
| E08 自主协商与委派 | PARTIAL | 复用 P15 E5/P14-17 配对 6 块；宿主集中判断 B1 未实现 |
| E09 故障恢复 | PARTIAL | 复用 E9 6 对恢复与 100 次故障治理记录；执行阶段等价计时对照未新增 |
| E10 权限与隔离 | PARTIAL | 复用 10 次独立 QEMU 启动与 41 项宿主检查；新增 Host-Linux B0（10 场景×10，70/100）与用户态 B1（12 场景×10，110/120）实测 |
| E11 资源治理与连续运行 | PARTIAL | 复用 108 团队连续运行与 55 次准入压力；B0/B1 对照未新增 |
| E12 真实模型端到端 | PASS | 新增 P18 五臂（single/fixed/python_dag/langgraph/dynamic）真实 DeepSeek 正式批次 150 次＋pilot 30 次（单列）；dynamic 在当前代码走确定性本地规划，详见 E12/report.md |

状态只使用 `PASS / NEGATIVE / PARTIAL / BLOCKED / NOT RUN`。逐项样本数、复算与证据路径见 `FINAL_REPORT.md` 与 `EXPERIMENT_MATRIX.csv`。

## 关键入口

- 新采集的 E4/E6 原始批次：`E06/raw/p18_batch/`（同一批数据也支撑 E04）
- 新采集的 E12 五臂正式批次：`E12/raw/formal.jsonl`
- 离线审计：`python validation/audit.py --root output/rcore-P18`
- 统计复算：`python validation/audit.py --root output/rcore-P18 --recompute`
- 新增绘图长表：`analysis/plot_long.csv`
- P18 结果图（13 张：Fig1–Fig4 主结果 + Fig5–Fig12 历史 E1–E3/E5/E7–E11 + Fig13 E10 综合图，含 Ours/B0/B1 实测；PDF/SVG/PNG/TIFF + 质检）：`figures/`，说明与中文图注见 `figures/FIGURES_README.md`
- PPT 用图：`figures/ppt/P18_figures_slides_13slides.pptx`（13 页 16:9 完整版；原 8 页文件未被覆盖）、`figures/ppt/slides/*_slide.png`（13 张 4000 × 2250 幻灯片 PNG）

## 与既有目录的关系

原 `output/rcore-E1-E6/`、`output/rcore-E7-12/`、`output/rcore-tuning/`、`output/rcore-reuse/`、`output/rcore-plan/` 以及文档输出 `output/contest12/`、`output/zhiyi-entry/` 已于 2027-01-02 整理时移至仓库外 `C:\Users\LZX\Desktop\kinlin_ai_archive_20270102\` 保留（不进入 Git）；P18 已内含所需历史数据与源文件副本。WSL 的 `docs/experiments/p11`、`p15` 原样保留。P18 引用来源时逐文件记录 SHA-256（见 `environment/source.sha256`、各实验 `report.md` 与 `validation/checksums.sha256`）。
