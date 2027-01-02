# E04 ACG 协作调度多基线（新批 + 历史补充）

P18 新批：`P18_batch_p18-vBZeVAYx`，同一内核构建（COLLAB_FLAGS=--features collab-metrics,acg-wait-all），30 个冷启动 block ×5 图 ×6 模式（serial/host/pack/inline/b2/k），单 hart RV64 QEMU。

映射：serial=B0；host=B1 宿主逐批；pack=B2 宿主一次下发计划；b2=B3 Guest 用户态按高度分批；k=Ours 内核辅助集合等待；inline=Guest 本地计划解析+校验（额外 Ours 变体）。历史 P15 reuse（30 块）提供 b2/pool/cache/both 的 Worker 复用对照，原始文件见 raw/。

## 配对摘要（实验减基线，bootstrap 10,000 次，种子 20270102）

| 场景 | 对比 | 指标 | 基线中位数 | 实验中位数 | 配对差 | 95% CI | n |
|---|---|---|---:|---:|---:|---|---:|
| chain | host vs serial | ms | 24.85 | 58.22 | +33.15 | [+30.37, +33.89] | 30 |
| diamond | host vs serial | ms | 13.04 | 28.49 | +15.77 | [+14.83, +16.2] | 30 |
| patrol | host vs serial | ms | 40.98 | 92.56 | +51.15 | [+49.25, +52.89] | 30 |
| strict | host vs serial | ms | 48.54 | 58.94 | +10.61 | [+10.31, +10.86] | 30 |
| wide | host vs serial | ms | 27.31 | 58.88 | +30.96 | [+29.7, +33.8] | 30 |
| chain | pack vs serial | ms | 24.85 | 54.74 | +29.42 | [+27.98, +31.42] | 30 |
| diamond | pack vs serial | ms | 13.04 | 28.13 | +14.83 | [+14.42, +15.65] | 30 |
| patrol | pack vs serial | ms | 40.98 | 92.38 | +51.33 | [+47.48, +54.92] | 30 |
| strict | pack vs serial | ms | 48.54 | 58.39 | +10.12 | [+9.205, +10.48] | 30 |
| wide | pack vs serial | ms | 27.31 | 58.73 | +30.84 | [+30.1, +32.59] | 30 |
| chain | inline vs serial | ms | 24.85 | 24.95 | -0.063 | [-0.854, +0.6589] | 30 |
| diamond | inline vs serial | ms | 13.04 | 13.25 | -0.0052 | [-0.5057, +0.3991] | 30 |
| patrol | inline vs serial | ms | 40.98 | 40.81 | +0.9596 | [-0.3942, +3.03] | 30 |
| strict | inline vs serial | ms | 48.54 | 48.36 | -0.4092 | [-1.005, +0.2286] | 30 |
| wide | inline vs serial | ms | 27.31 | 27.18 | -0.24 | [-0.7546, +1.146] | 30 |
| chain | b2 vs serial | ms | 24.85 | 24.57 | -0.6059 | [-1.321, +0.3334] | 30 |
| diamond | b2 vs serial | ms | 13.04 | 13.13 | +0.05075 | [-0.3352, +0.2353] | 30 |
| patrol | b2 vs serial | ms | 40.98 | 40.6 | +0.8701 | [-1.876, +1.897] | 30 |
| strict | b2 vs serial | ms | 48.54 | 47.95 | -0.5773 | [-0.9402, -0.06055] | 30 |
| wide | b2 vs serial | ms | 27.31 | 27.18 | -0.5296 | [-1.381, +0.6429] | 30 |
| chain | k vs serial | ms | 24.85 | 24.15 | -0.2745 | [-0.4718, +0.1592] | 30 |
| diamond | k vs serial | ms | 13.04 | 13.16 | +0.0938 | [-0.4152, +0.5681] | 30 |
| patrol | k vs serial | ms | 40.98 | 40.09 | +0.2858 | [-0.3616, +1.358] | 30 |
| strict | k vs serial | ms | 48.54 | 48.04 | -0.3437 | [-0.8255, +0.1615] | 30 |
| wide | k vs serial | ms | 27.31 | 26.77 | -0.7686 | [-1.21, +0.4043] | 30 |
| chain | k vs b2 | ms | 24.57 | 24.15 | -0.4325 | [-0.888, +0.3384] | 30 |
| diamond | k vs b2 | ms | 13.13 | 13.16 | +0.0167 | [-0.6458, +0.6029] | 30 |
| patrol | k vs b2 | ms | 40.6 | 40.09 | -0.1966 | [-1.133, +1.246] | 30 |
| strict | k vs b2 | ms | 47.95 | 48.04 | -0.02095 | [-0.4298, +0.4243] | 30 |
| wide | k vs b2 | ms | 27.18 | 26.77 | -0.1924 | [-0.7733, +0.4797] | 30 |
| chain | pack vs host | ms | 58.22 | 54.74 | -3.214 | [-4.521, -1.325] | 30 |
| diamond | pack vs host | ms | 28.49 | 28.13 | -0.3419 | [-1.414, +0.1] | 30 |
| patrol | pack vs host | ms | 92.56 | 92.38 | -1.95 | [-5.88, +3.814] | 30 |
| strict | pack vs host | ms | 58.94 | 58.39 | -0.4215 | [-0.8942, -0.2923] | 30 |
| wide | pack vs host | ms | 58.88 | 58.73 | -0.6091 | [-1.536, +1.517] | 30 |
| chain | b2 vs pack | ms | 54.74 | 24.57 | -30.24 | [-31.86, -28.42] | 30 |
| diamond | b2 vs pack | ms | 28.13 | 13.13 | -14.61 | [-15.5, -14.18] | 30 |
| patrol | b2 vs pack | ms | 92.38 | 40.6 | -51.51 | [-53.97, -48.69] | 30 |
| strict | b2 vs pack | ms | 58.39 | 47.95 | -10.13 | [-10.88, -9.667] | 30 |
| wide | b2 vs pack | ms | 58.73 | 27.18 | -32.21 | [-33.43, -30.55] | 30 |
| chain | inline vs b2 | ms | 24.57 | 24.95 | +0.0035 | [-0.597, +0.9442] | 30 |
| diamond | inline vs b2 | ms | 13.13 | 13.25 | +0.018 | [-0.5891, +0.5189] | 30 |
| patrol | inline vs b2 | ms | 40.6 | 40.81 | +0.2092 | [-0.9008, +1.825] | 30 |
| strict | inline vs b2 | ms | 47.95 | 48.36 | +0.2533 | [-0.2781, +0.5061] | 30 |
| wide | inline vs b2 | ms | 27.18 | 27.18 | -0.00585 | [-0.4103, +1.56] | 30 |
| chain | inline vs host | ms | 58.22 | 24.95 | -32.99 | [-34.98, -31.6] | 30 |
| diamond | inline vs host | ms | 28.49 | 13.25 | -15.64 | [-16.13, -14.86] | 30 |
| patrol | inline vs host | ms | 92.56 | 40.81 | -50.65 | [-54.82, -47.29] | 30 |
| strict | inline vs host | ms | 58.94 | 48.36 | -10.75 | [-11.17, -10.42] | 30 |
| wide | inline vs host | ms | 58.88 | 27.18 | -31.01 | [-32.63, -30.06] | 30 |

## 严格配对覆盖与限制

- 已覆盖：不复用 Worker 时用户态等待（b2）vs 内核辅助等待（k）；同等待机制下 Worker 复用（P15 reuse b2→pool，历史 30 块，另表）。
- 未覆盖：复用 Worker 同时比较用户态/内核等待的严格配对（当前实现无 pool+kernel-wait 模式）；多层扇出与负载不均衡图未加入；因此 E04 状态记 PARTIAL。
- 所有结论限于单 hart；不把任务并发解释为多核并行加速。
