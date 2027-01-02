# 统一基线体系与能力矩阵

## 1. 逻辑基线定义

| 代号 | 名称 | 定义 | 适用实验 |
|---|---|---|---|
| B0 | Native rCore | 传统任务调度、普通进程/完整复制、基础 IPC/轮询等内核原生机制 | E1–E4, E6, E9, E10 |
| B1 | Host-Orchestrated | 任务图与执行顺序由宿主机控制，经 Bridge/串口下发操作 | E4, E6, E8, E12 |
| B2 | Guest Userspace | 在 Guest 用户态完成图管理、等待与资源管理（Guest 用户态运行时，不依赖内核辅助集合等待） | E3, E4, E6 |
| B3 | External Framework | 宿主 Python DAG / LangGraph 等外部框架完成等价业务 | E12 |
| Ours | Zhiyi AgentOS | 当前知弈 AgentOS 内核机制 + Guest 用户态运行时 + ACG/AgentDomain/Capability/委派协同 | E1–E12 |

注意：B2 在 E12 中指 Python 宿主 DAG（P18 记号沿用题面 B2=自研 Python DAG），在 E4/E6 中指 Guest 用户态图执行。为避免歧义，P18 原始表统一用 `baseline_code`（B0/B1/B2/B3/Ours）+ `baseline_impl`（具体实现名）双列。

## 2. 能力矩阵（按实现的真实开关，不按宣传口径）

| 机制 | B0 Native | B1 Host-Orch | B2 Guest-Userspace / Python DAG | B3 LangGraph | Ours |
|---|---|---|---|---|---|
| AgentDomain | 否 | 否 | 否（Guest 侧无独立域编排开关） | 否 | 是 |
| 域公平调度 | 否 | 否 | 否 | 否 | 是（E1 中 fair） |
| Context Path COW | 否 | 否 | 否 | 否 | 是（E2 中 cow） |
| Capability | 否 | 否 | 否 | 否 | 是 |
| 内核消息等待 | 否（忙轮询/普通阻塞） | 否 | 否 | 否 | 是（E3 blocking wait） |
| Guest 用户态图管理 | 否 | 否（宿主） | 是（E4/E6 b2/inline） | 否（宿主） | 是 |
| 内核辅助集合等待 | 否 | 否 | 否 | 否 | 是（E4/E6 `k`） |
| Worker 复用 | 否 | 否 | 是（P15 reuse pool） | 否 | 是（复用实验 pool/both） |
| 动态组队 | 否 | 否 | 否 | 否 | 是（E7/E12 dynamic） |
| 运行时委派 | 否 | 否（可选宿主决策） | 否 | 否 | 是（E5/E8/E12） |
| 局部故障替补 | 否 | 否 | 否 | 否 | 是（E9） |
| 真实模型推理 | 否 | 可选 | 可选 | 可选 | 是（宿主机 DeepSeek，不在 rCore 内核内运行） |

> 真实模型运行于宿主机，由 Bridge 提供受限决策；角色进程、文件访问、能力检查、任务执行、回收均在 Guest 完成。

## 3. 各实验的基线映射（已实现/已采集部分）

| 实验 | B0 | B1 | B2 | B3 | Ours | 证据 |
|---|---|---|---|---|---|---|
| E1 | flat（任务平铺） | 未实现（静态权重缺失） | — | — | fair（域公平） | P11 E1 block_medians |
| E2 | copy（完整深复制） | 未实现（序列化 IPC） | — | — | cow（写时复制） | P11 E3 block_medians |
| E3 | 未采集（忙轮询） | poll（轮询后 yield，历史实现标签） | 定时退避未采集 | — | b2（内核指定消息阻塞等待；`poll` 为轮询让出基线） | P15 delay/main/tuning |
| E4 | serial 逐个派发 | host 逐批往返 | b2（Guest 用户态按高度分批） / pool（Worker 池） | — | k（内核集合等待）/ inline（Guest 本地计划校验） | P15 main/reuse/tuning + P18 batch |
| E5 | 固定完整团队（E12 fixed） | 静态规则组队未实现 | — | — | dynamic（动态能力发现+按需组装） / p1417 auto | P15 P14-17 / E12 |
| E6 | serial | host（逐批）/ pack（一次计划） | b2（Guest 本地推进） | — | k（Guest 本地+内核等待） / inline（本地计划+校验） | P18 batch + P15 tuning |
| E7 | 关键词规则未采集 | 模型规划+静态目录（e7，边界不完全一致） | — | — | 动态能力发现+确定性规划（e7pool/规划消融） | E7 / rcore-plan |
| E8 | 固定流程 | 宿主集中判断未实现 | — | — | 运行时受控委派（E8 auto） | e8.csv |
| E9 | 完整重启 | 节点重试（缺失） | — | — | 局部替补 | e9.jsonl |
| E10 | 普通进程规则（Host-Linux WSL uid1000，10 场景×10，70/100；path/symlink/hardlink 逃逸负向） | 用户态工具权限检查（ChatPermissionService，12 场景×10，110/120；hardlink 别名负向） | — | — | 内核 Capability+AgentDomain | e10 + b0_host_linux + b1_userspace |
| E11 | 固定成员上限未采集 | 用户态资源管理未采集 | — | — | 生命周期+预算治理/准入拒绝 | e11.jsonl, stress.jsonl |
| E12 | single 单模型 | fixed 固定团队 | python_dag 自研 Python DAG | langgraph LangGraph | dynamic 动态团队 | 旧 e12 + P18 formal |

## 4. 机制拆分规则

- 宿主 vs Guest 执行位置（host/pack vs b2/inline/k）与内核机制（k vs b2）分开报告，禁止把串口/Bridge 差异归因于内核。
- Worker 复用收益以 `b2 → pool` 的独立配对报告（P15 reuse，30 块）；内核等待收益以 `b2 → k` 报告；两者不合并宣称“内核加速”。
- 真实模型实验里，`single/python_dag/langgraph` 共用同一分类提示词、同一模型与一次调用预算，只比较编排与系统开销；`fixed/dynamic` 使用 Guest 内置分类算子，算法路径不同，准确率差异不得单独归因于智能体数量。
- 任何“Ours 最优”的结论仅在对应配对有效且区间不跨零时给出；区间跨零一律写“未观察到稳定差异”。
