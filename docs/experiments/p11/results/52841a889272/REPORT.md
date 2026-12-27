# P11 数据索引

有效启动 200 / 200，失败尝试 0。

按启动块配对。表中差值为实验组减基线，时间降幅按每块基线归一化。置信区间按块重采样 10,000 次，种子为 20261226。

## E7 协作巡检

| 组别 | 基线 ms | 实验 ms | 配对差 ms | 差值 95% 区间 |
|---|---:|---:|---:|---:|
| 7-0 | 426.125 | 385.307 | -52.225 | [-297.401, -2.345] |
| 7-6 | 381.356 | 385.307 | -30.110 | [-50.089, 7.553] |
| 7-5 | 360.479 | 385.307 | 18.349 | [-172.953, 78.821] |
| 7-3 | 419.409 | 385.307 | -7.058 | [-179.363, 14.061] |

## 证据

[启动清单](attempts.csv) · [失败尝试](failures.csv) · [完整配对](pairs.csv) · [原始记录索引](evidence_index.csv)

![E1_group_shares](charts/E1_group_shares.svg)
![E2_chain_interference_heatmap](charts/E2_chain_interference_heatmap.svg)
![E3_frames_vs_dirty](charts/E3_frames_vs_dirty.svg)
![E3_time_vs_dirty](charts/E3_time_vs_dirty.svg)
![E4_latency_log](charts/E4_latency_log.svg)
![E4_read](charts/E4_read.svg)
![E4_total](charts/E4_total.svg)
![E4_updates](charts/E4_updates.svg)
![E4_write](charts/E4_write.svg)
![E5_candidates_split](charts/E5_candidates_split.svg)
![E5_latency_split](charts/E5_latency_split.svg)
![E6_watermarks](charts/E6_watermarks.svg)
![E7_ablation](charts/E7_ablation.svg)

## 补充证据

[中文实测报告](../../../../AGENT_P11_RESULTS.md) · [运行手册](../../RUNBOOK.md) · [冻结指纹](batch.json) · [审计索引](verified.csv) · [完整配对点](pair_points.csv)

[分段重放](trace_medians.csv) · [慢操作](trace_slow.csv) · [30 分钟浸泡](soak/cycles.csv) · [串行复测](serial_e7.json) · [逐块数据](charts/E7_schedules.csv)

![两种排程的 E7 配对差](charts/E7_schedules.svg)
