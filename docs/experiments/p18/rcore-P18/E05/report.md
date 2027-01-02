# E05 动态异构智能体组装（PARTIAL）

复用 P15 P14-17 配对（6 块 × healthy/mixed × fixed/auto）。旧 E12 的 single/fixed/dynamic 结果归档于 E12；新 P18 E12 的 dynamic vs fixed 可用于告警业务 L5。

## 复算摘要（bootstrap 10,000 次，种子 20270102）

| 场景 | 指标 | fixed 中位数 | auto 中位数 | 配对差 | 95% CI | n |
|---|---|---:|---:|---:|---|---:|
| healthy | elapsed_ms | 2510 | 2027 | -527.7 | [-595.2, -472] | 6 |
| healthy | launches | 6 | 5 | -1 | [-1, -1] | 6 |
| mixed | elapsed_ms | 2530 | 2527 | -36.54 | [-75.01, +48.25] | 6 |
| mixed | launches | 6 | 6 | +0 | [+0, +0] | 6 |

边界：6 个配对块；耗时从 Patrol 启动到完成，排除镜像启动与输入准备；缺静态规则组队基线与 L1–L5 五级任务覆盖；没有 Token/准确率指标（该数据是固定模型回复，不产生真实 Token）。

报告哈希逐对相同与全部成员释放的原始要求见 P15 p1417 与 P14-17 报告。
