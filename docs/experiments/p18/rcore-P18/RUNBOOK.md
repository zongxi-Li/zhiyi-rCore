# P18 RUNBOOK

工作目录与约束：本轮不提交/不推送 Git；不清理他人 Docker 容器/镜像；`zhiyi-rcore-live` 常驻 Guest 不触碰。

## 1. 新批 A：E4/E6 多基线 + Bridge RTT 敏感性（rCore WSL）

在 WSL 中执行（需要 `zhiyi-rcore-dev:consolidated` 镜像）：

```bash
cd /home/lzx/rCore-Tutorial-v3
bash docs/experiments/p18/run.sh 30 10
```

- 脚本在 `os/target/p18-XXXXXXXX/` 生成新批次目录，首行打印路径。
- 输出：`samples.csv`（study=core 900 行 + study=rtt 180 行）、`checks.log`、每块 `boots/<block>/serial.log`、`sources.sha256`、`images.sha256`、`version`、`head`、`image-id`、`git-status`、`build.log`。
- 参数：第 1 个为正式 block 数（30），第 2 个为 RTT 敏感性 block 数（10，必须 ≤ 第 1 个）。
- 将批次目录复制到宿主归档（批次路径以实际打印为准）：

```bash
# 在 WSL 中
p=$(ls -dt /home/lzx/rCore-Tutorial-v3/os/target/p18-* | grep -v p18-run.log | head -1)
mkdir -p "/mnt/c/Users/LZX/Desktop/kinlin_ai/output/rcore-P18/E06/raw/p18_batch"
cp -a "$p"/. "/mnt/c/Users/LZX/Desktop/kinlin_ai/output/rcore-P18/E06/raw/p18_batch/"
```

离线复核/统计：在宿主执行

```powershell
python ops/scripts/qa/benchmark/p18_archive.py
python output\rcore-P18\validation\audit.py --root output/rcore-P18 --write-checksums --recompute
```

> 说明：`run.sh` 仅修改隔离容器 `/src` 临时副本；`probe_p18.py` 复用 P15 的 instrument→micro→probe 插桩并适配当前 executor 的 series 代码，再补 `slow`/`inline` 模式；受跟踪的内核源码不变。

## 2. 新批 B：E12 五臂真实 DeepSeek（宿主）

前置：本机 `LOCALAPPDATA/ZhiyiNative/default` 已有 DeepSeek 凭据（脚本只读取，不打印/不落盘）；Docker 镜像 `rcore-oscode-guest:p1417` 存在；`langgraph` 已安装（0.6.11）。

```powershell
cd C:\Users\LZX\Desktop\kinlin_ai
# 先跑 pilot（1 个 block，30 次；独立目录，不进入正式统计）
python ops/scripts/qa/benchmark/p18_e12_framework.py --blocks 1 `
  --output output/rcore-P18/E12/raw/pilot.jsonl
# 通过后跑正式（5 blocks ×6 cases ×5 arms = 150 次）
python ops/scripts/qa/benchmark/p18_e12_framework.py --blocks 5 `
  --output output/rcore-P18/E12/raw/formal.jsonl
```

- 支持断点续跑：已存在于输出 JSONL 的 `(block,case,arm)` 会跳过；失败尝试同样写入 JSONL（`ok=false`, `failure_reason`）。
- `output/rcore-P18/E12/raw/formal.manifest.json` 记录模型、镜像 ID、Prompt、轮换顺序、框架版本与开始时间。
- 归档/复核：

```powershell
python ops/scripts/qa/benchmark/p18_archive.py
python output\rcore-P18\validation\audit.py --root output/rcore-P18 --write-checksums --recompute
```

## 3. 历史证据归档、统一统计与分析表

```powershell
cd C:\Users\LZX\Desktop\kinlin_ai
python ops/scripts/qa/benchmark/p18_archive.py
python ops/scripts/qa/benchmark/p18_env.py
python output\rcore-P18\validation\audit.py --root output\rcore-P18 --write-checksums --recompute
```

`p18_archive.py` 生成各 E 目录 canonical 表、复算配对摘要/CI 和 `analysis/`、`ablation/`；`p18_env.py` 刷新环境指纹与 `sources/` 快照；`validation/audit.py` 做离线独立审计（输出 `validation/audit.json`、`regression.log`）。

## 4. 复现既有历史实验（只读参考，不在本轮重跑）

- P11 离线复核：`cd /home/lzx/rCore-Tutorial-v3 && python3 docs/experiments/p11/audit.py docs/experiments/p11/results/52841a889272`（以实际脚本参数为准）。
- P15 主批离线复核：`python3 docs/experiments/p15/report.py docs/experiments/p15/main 30 docs/experiments/p15/delay`。
- P15 reuse：`python3 docs/experiments/p15/reuse/analyze.py docs/experiments/p15/reuse/results/main 30`。
- P15 tuning：`python3 docs/experiments/p15/tuning/analyze.py docs/experiments/p15/tuning/results/main 30`。
- E7–E12 离线：`python ops/scripts/qa/rcore_eval_report.py output/rcore-E7-12`；规划：`python ops/scripts/qa/rcore_plan_report.py output/rcore-plan`。

## 5. 结果图与 PPT 用图导出

```powershell
cd C:\Users\LZX\Desktop\kinlin_ai
python output\rcore-P18\figures\plot_p18_figures.py --skills-scripts "D:\opencode-skills\.agents\skills\nature-figure\scripts"
python output\rcore-P18\figures\export_p18_ppt.py
python output\rcore-P18\validation\audit.py --root output\rcore-P18 --write-checksums --recompute
```

`plot_p18_figures.py` 生成 13 张图（Fig1–Fig4 主结果 + Fig5–Fig12 历史 + Fig13 E10 Ours/B0/B1 综合图）及其 PDF/SVG/PNG/TIFF、对齐/字号/碰撞质检与 `source_data/`；`export_p18_ppt.py` 读取最终 PNG 生成 `figures/ppt/slides/` 的 13 张 16:9 幻灯片 PNG 与完整版 `figures/ppt/P18_figures_slides_13slides.pptx`（不重绘科学图形；若 `P18_figures_slides.pptx` 未被占用则写回同名文件）。图注、源表与质检详情见 `figures/FIGURES_README.md`。

## 6. 环境检查

```powershell
python ops/scripts/qa/benchmark/p18_env.py   # 重新生成 environment/*.json 与 source.sha256
```
