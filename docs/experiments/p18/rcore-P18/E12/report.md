# E12 真实大模型与外部框架端到端对照

数据来源：`P18_formal`。DeepSeek Flash；每次尝试使用独立临时 Guest；计时从输入准备完成到报告回读，包含真实网络模型请求，不含 Guest 启动与建数。

## 各臂汇总

| 臂 | 基线 | 尝试 | 成功 | 成功率 | 中位 ms | P95 ms | 平均 Token | 平均调用 | 平均 RPC | 角色均值 | C_token/成功 | C_time/成功 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| dynamic | Ours | 30 | 30 | 100.0% | 4124.6 | 5478.8 | 173.0 | 2.00 | 22.67 | 5.83 | 173.0 | 4288.4 |
| fixed | B1 | 30 | 30 | 100.0% | 4194.8 | 5618.7 | 173.0 | 2.00 | 22.93 | 6.00 | 173.0 | 4379.6 |
| langgraph | B3 | 30 | 22 | 73.3% | 1487.1 | 2069.1 | 140.5 | 1.00 | 6.00 | 0.00 | 191.5 | 2207.1 |
| python_dag | B2 | 30 | 22 | 73.3% | 1454.8 | 2404.8 | 140.6 | 1.00 | 6.00 | 0.00 | 191.7 | 2177.3 |
| single | B0 | 30 | 26 | 86.7% | 1508.6 | 2785.8 | 140.6 | 1.00 | 6.00 | 0.00 | 162.2 | 2032.3 |

## 总体配对效应（按 block×case 配对，n=30；bootstrap 10,000 次，种子 20270102）

| 基线 → 实验 | 指标 | 基线中位数 | 实验中位数 | 配对差 | 95% CI | n |
|---|---|---:|---:|---:|---|---:|
| fixed → dynamic | duration_ms | 4195 | 4125 | +21.65 | [-217, +189] | 30 |
| fixed → dynamic | total_tokens | 173 | 173 | +0 | [+0, +0] | 30 |
| fixed → dynamic | rpc_count | 23 | 23 | +0 | [+0, +0] | 30 |
| fixed → single | duration_ms | 4195 | 1509 | -2578 | [-2726, -2423] | 30 |
| fixed → single | total_tokens | 173 | 140 | -33 | [-34, -32] | 30 |
| fixed → single | rpc_count | 23 | 6 | -17 | [-17, -17] | 30 |
| fixed → python_dag | duration_ms | 4195 | 1455 | -2648 | [-2926, -2529] | 30 |
| fixed → python_dag | total_tokens | 173 | 140 | -33 | [-34, -32] | 30 |
| fixed → python_dag | rpc_count | 23 | 6 | -17 | [-17, -17] | 30 |
| fixed → langgraph | duration_ms | 4195 | 1487 | -2598 | [-2808, -2405] | 30 |
| fixed → langgraph | total_tokens | 173 | 139 | -34 | [-34, -32] | 30 |
| fixed → langgraph | rpc_count | 23 | 6 | -17 | [-17, -17] | 30 |
| single → langgraph | duration_ms | 1509 | 1487 | -30.3 | [-164.7, +50.8] | 30 |
| single → langgraph | total_tokens | 140 | 139 | +0 | [+0, +0] | 30 |
| single → langgraph | rpc_count | 6 | 6 | +0 | [+0, +0] | 30 |
| python_dag → langgraph | duration_ms | 1455 | 1487 | +63.08 | [-9.16, +141] | 30 |
| python_dag → langgraph | total_tokens | 140 | 139 | +0 | [+0, +0] | 30 |
| python_dag → langgraph | rpc_count | 6 | 6 | +0 | [+0, +0] | 30 |
| single → python_dag | duration_ms | 1509 | 1455 | -23.63 | [-159.7, +58.02] | 30 |
| single → python_dag | total_tokens | 140 | 140 | +0 | [+0, +0] | 30 |
| single → python_dag | rpc_count | 6 | 6 | +0 | [+0, +0] | 30 |

逐场景（每格 5 对）配对效应见 `paired_effects.csv`；`overall_effects.csv` 为总体表。

## 各臂通过数按场景（每格 5 次）

| 场景 | single | fixed | python_dag | langgraph | dynamic |
|---|---:|---:|---:|---:|---:|
| healthy | 5 | 5 | 4 | 5 | 5 |
| alert | 5 | 5 | 4 | 4 | 5 |
| unknown | 5 | 5 | 5 | 5 | 5 |
| mixed | 3 | 5 | 1 | 1 | 5 |
| burst | 4 | 5 | 4 | 3 | 5 |
| incomplete | 4 | 5 | 4 | 4 | 5 |

Pilot 文件存在：30 次（单独存放，不纳入上表正式统计）。

## 边界与不可比之处

- `single/python_dag/langgraph` 共用同一分类 Prompt、同一模型与一次调用预算，可隔离宿主编排/框架开销；`fixed/dynamic` 使用 Guest 内置分类算子，模型只负责字段选择/规划，算法路径不同，不能把准确率差异单独归因于智能体数量。
- 当前代码对标准告警 goal 的 `dynamic` 会由 `_determinate_plan` 走确定性本地规划，因此其模型调用次数/Token 与 fixed 相同，不包含规划模型调用；旧 E12（3 次、约 710 Token）是历史代码快照，不能与新批混算。
- 失败尝试的时间与 Token 全部保留（失败样本仍产生费用）；成本指标按全部尝试汇总，不丢弃失败任务。
- 旧 E12 批次（90 次 single/fixed/dynamic）与 P18 新批分开存放于 raw/，不合并统计。
- 真实模型端到端时间受共享宿主与网络服务时段影响；失败原因见 failures.csv。
