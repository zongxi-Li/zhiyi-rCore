# E03 消息等待与通信（PARTIAL）

证据：P15 delay 30 块（poll-with-yield vs blocking wait）的 misses 与 delivery_us；P15 main 30 块 chain/strict 的整图 ms。P15 tuning 的 hand/slow 补测原样归档于 raw/。

缺失：B0 忙轮询与 B2 定时退避基线未采集；无 CPU 时间测量（不得由 misses 换算）；无 0/1/5/10/20/50 ms 消息间隔与 1/2/4/8 发送者规模扫描；无 P95/P99 消息延迟。

## 复算摘要（10,000 次 bootstrap，种子 20270102）

| 研究 | 场景 | 指标 | poll 中位数 | blocking 中位数 | 配对差 | 95% CI | n |
|---|---|---|---:|---:|---:|---|---:|
| delay_chain | chain-delay | delivery_us | 362.7 | 733.9 | +362.5 | [+351.1, +394.1] | 30 |
| delay_chain | chain-delay | misses | 483.5 | 0 | -483.5 | [-517, -454] | 30 |
| whole_graph | chain | ms | 25.87 | 26.21 | -0.0297 | [-0.5175, +1.239] | 30 |
| whole_graph | strict | ms | 41.77 | 49.36 | +7.513 | [+7.065, +7.82] | 30 |
