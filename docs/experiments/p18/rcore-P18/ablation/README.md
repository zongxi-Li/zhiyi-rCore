# P18 消融与机制级证据映射

P18 不伪造统一端到端消融：A0（完整系统）没有在同一批次内逐项关闭所有机制，因此下表按机制列出现有最接近的独立配对证据；每行注明其批次、样本数与可比范围。区间为配对块 bootstrap 95% CI（P18 统一种子 20270102 复算；A7 的区间来自原 rcore-plan 报告，另行标注）。

| 消融 | 机制 | 实验 | 对比（基线→实验） | 场景 | 指标 | 效应（实验−基线） | 95% CI | n | 批次 | 备注 |
|---|---|---|---|---|---|---:|---|---:|---|---|
| A1 | Domain-fair scheduling | E01 | flat(B0) → fair(Ours) | E1-burn-B64-W1 | jain | +0.6499 | [+0.631, +0.6542] | 10 | P11_historical_10blocks | CPU-bound B64 W1 Jain; yield shows same direction; historical 10 blocks only |
| A1 | Domain-fair scheduling | E01 | flat(B0) → fair(Ours) | E1-burn-B64-W1 | b_pct | -63.61 | [-66.81, -60.8] | 10 | P11_historical_10blocks | B domain CPU share (%); historical 10 blocks only |
| A1 | Domain-fair scheduling | E01 | flat(B0) → fair(Ours) | E1-yield-B64-W1 | jain | +0.6247 | [+0.6244, +0.6249] | 10 | P11_historical_10blocks | yield workload; historical 10 blocks only |
| A2 | Context Path COW | E02 | copy(B0) → cow(Ours) | E3-P8-B4-d0 | frames_written | -32 | [-32, -32] | 10 | P11_historical_10blocks | 0 pages modified; historical 10 blocks only |
| A2 | Context Path COW | E02 | copy(B0) → cow(Ours) | E3-P8-B4-d4 | frames_written | -16 | [-16, -16] | 10 | P11_historical_10blocks | 4 pages modified; historical 10 blocks only |
| A2 | Context Path COW | E02 | copy(B0) → cow(Ours) | E3-P8-B4-d0 | elapsed_ms | -0.1789 | [-3.774, +2.859] | 10 | P11_historical_10blocks | no significant elapsed change (CI crosses 0); historical 10 blocks only |
| A3 | Kernel message wait (reply-yield/blocking) | E03 | poll(B1) → blocking(Ours) | chain-delay | misses | -483.5 | [-517, -454] | 30 | P15_main_delay_30blocks | empty polls eliminated; CPU time not measured |
| A3 | Kernel message wait (reply-yield/blocking) | E03 | poll(B1) → blocking(Ours) | chain-delay | delivery_us | +362.6 | [+351.1, +394.1] | 30 | P15_main_delay_30blocks | latency cost of blocking wait (us) |
| A3 | Kernel message wait (reply-yield/blocking) | E03 | poll(B1) → blocking(Ours) | strict | ms | +7.513 | [+7.065, +7.82] | 30 | P15_main_delay_30blocks | strict join end-to-end gets slower; chain CI crosses 0 |
| A4 | Worker reuse (pool) | E04 | b2(B3) → pool(B3) | chain | total_ms | -17.72 | [-18.01, -17.03] | 30 | P15_reuse_30blocks | reduction 75.1%; faster 30/30; Worker reuse changes process creation/start/IPC/context transfer; not kernel-only gain |
| A4 | Worker reuse (pool) | E04 | b2(B3) → pool(B3) | diamond | total_ms | -4.895 | [-5.308, -4.393] | 30 | P15_reuse_30blocks | reduction 40.4%; faster 30/30; Worker reuse changes process creation/start/IPC/context transfer; not kernel-only gain |
| A4 | Worker reuse (pool) | E04 | b2(B3) → pool(B3) | strict | total_ms | -15.93 | [-20.3, -13.22] | 30 | P15_reuse_30blocks | reduction 27.8%; faster 30/30; Worker reuse changes process creation/start/IPC/context transfer; not kernel-only gain |
| A4 | Worker reuse (pool) | E04 | b2(B3) → pool(B3) | wide | total_ms | -12.06 | [-12.45, -11.34] | 30 | P15_reuse_30blocks | reduction 45.8%; faster 30/30; Worker reuse changes process creation/start/IPC/context transfer; not kernel-only gain |
| A4 | Worker reuse (pool) | E04 | b2(B3) → pool(B3) | patrol | total_ms | -12.48 | [-17.9, -7.502] | 30 | P15_reuse_30blocks | reduction 19.9%; faster 25/30; Worker reuse changes process creation/start/IPC/context transfer; not kernel-only gain |
| A5 | On-demand verification/delegation | E05 | fixed(B0) → auto(Ours) | healthy | elapsed_ms | -527.7 | [-595.2, -472] | 6 | P15_p1417_6blocks | elapsed saved by skipping verification; only 6 pairs |
| A5 | On-demand verification/delegation | E05 | fixed(B0) → auto(Ours) | healthy | launches | -1 | [-1, -1] | 6 | P15_p1417_6blocks | one fewer launched instance; only 6 pairs |
| A5 | On-demand verification/delegation | E05 | fixed(B0) → auto(Ours) | mixed | elapsed_ms | -36.54 | [-75.01, +48.25] | 6 | P15_p1417_6blocks | mixed input keeps verification; CI direction in P18 seed recompute; only 6 pairs |
| A6 | Local fault fallback | E09 | restart(B0) → local(Ours) | recovery | total_ms | -4212 | [-4927, -3801] | 6 | P15_P14-17_6pairs | includes Docker restart/setup and unequal budget; not pure rescheduling cost |
| A7 | Deterministic local planning | E07 | model_planning(B1) → local_planning(Ours) | 告警分诊 | median_ms | -1042 | — | 30 | P15_rcore_plan_30or15_pairs | tokens 709.5 -> 173.0; planning ms 992.003 -> 0.094; source report CI: alerts delta 1014.7 [844.2,1348.3], checklist 791.6 [620.0,1374.6] |
| A7 | Deterministic local planning | E07 | model_planning(B1) → local_planning(Ours) | 告警分诊 | median_ms | -1042 | — | 30 | P15_rcore_plan_30or15_pairs | tokens 709.5 -> 173.0; planning ms 992.003 -> 0.094; source report CI: alerts delta 1014.7 [844.2,1348.3], checklist 791.6 [620.0,1374.6] |
| A7 | Deterministic local planning | E07 | model_planning(B1) → local_planning(Ours) | 任务清单 | median_ms | -847.1 | — | 15 | P15_rcore_plan_30or15_pairs | tokens 909.7 -> 167.7; planning ms 980.997 -> 0.119; source report CI: alerts delta 1014.7 [844.2,1348.3], checklist 791.6 [620.0,1374.6] |
| A7 | Deterministic local planning | E07 | model_planning(B1) → local_planning(Ours) | 任务清单 | median_ms | -847.1 | — | 15 | P15_rcore_plan_30or15_pairs | tokens 909.7 -> 167.7; planning ms 980.997 -> 0.119; source report CI: alerts delta 1014.7 [844.2,1348.3], checklist 791.6 [620.0,1374.6] |
| A8 | Kernel-assisted set wait | E06 | b2(B3) → k(Ours) | chain | ms | -0.4325 | [-0.888, +0.3384] | 30 | P18_batch_vBZeVAYx | P18 new batch; all five CIs include zero (no stable benefit) |
| A8 | Kernel-assisted set wait | E06 | b2(B3) → k(Ours) | diamond | ms | +0.0167 | [-0.6458, +0.6029] | 30 | P18_batch_vBZeVAYx | P18 new batch; all five CIs include zero (no stable benefit) |
| A8 | Kernel-assisted set wait | E06 | b2(B3) → k(Ours) | strict | ms | -0.02095 | [-0.4298, +0.4243] | 30 | P18_batch_vBZeVAYx | P18 new batch; all five CIs include zero (no stable benefit) |
| A8 | Kernel-assisted set wait | E06 | b2(B3) → k(Ours) | wide | ms | -0.1924 | [-0.7733, +0.4797] | 30 | P18_batch_vBZeVAYx | P18 new batch; all five CIs include zero (no stable benefit) |
| A8 | Kernel-assisted set wait | E06 | b2(B3) → k(Ours) | patrol | ms | -0.1966 | [-1.133, +1.246] | 30 | P18_batch_vBZeVAYx | P18 new batch; all five CIs include zero (no stable benefit) |

## 未完成/不存在的消融

- A0 统一端到端全系统消融：未运行（需要同一批次内逐项关闭域调度/COW/消息等待/Worker 复用/按需委派/故障替补/本地规划/集合等待，当前基础设施不支持无副作用逐项切换；不拼凑）。
- A1/A2 仅有 P11 历史 10 块；A4 为 P15 reuse 30 块但含进程创建/启动/上下文传递耦合；A8 为 P18 新批 30 块，结论为内核集合等待相对 b2 无稳定收益（区间全部跨 0）。
