# AgentOS 交接与人工验收

基线为本地 `main` 的 `2c887204dbf37ec3628fb50fe674718276af457c`；版本、镜像哈希、运行命令和逐项回执见 [2026-12-06 验收矩阵](ACCEPTANCE_MATRIX_2026-12-06.md)。以下“已验证”只表示本地独立 QEMU 和 Host 集成测试实际通过；现场人工验收仍按矩阵中的入口进行。

| 要求 | 交付状态 | 人工验收入口 |
| --- | --- | --- |
| Agent 地址空间、配额、Context Path | 已实现并通过 Context Path QEMU 回归 | `context_smoke`；核对 fork/exec 映射 |
| 内核结构化工具 | 已实现并通过 Foundation 回归 | 3 种工具、6 次调用、未知工具、错误参数和短输出 |
| 文件属性与内容索引 | Easy-FS 目录、属性 postings、内容前缀和恢复已实现 | 知识探索场景；同镜像重启并恢复 |
| 文件隔离与 IPC | 资源 Capability、租期、撤销、实例绑定已实现 | 比较同 Domain、跨 Domain、旧 handle |
| 心跳与等待 | 已实现并通过文件变更/心跳 QEMU 回归 | 观察等待期间 dispatch 不增长 |
| Loop 与公平调度 | 已实现并通过两个并行 Monitor Domain 回归 | 核对 trace 身份、Context 和终态回收 |
| 安全核查 | 已做源码检查和边界修补 | 运行原回归与跨页、过期、超限等负向检查 |
| Guest 演示 | 两套确定性程序已编写 | `agent_demo monitor` / `agent_demo knowledge` |
| Bridge | 已接入并通过知弈到主干 Guest 的 2 项真实测试 | `test_chat_rcore_qemu.py`；保存 Host 原始 JSON 回执 |
| 外部模型与性能 | 未运行 | 由验收方接入模型和测量 |

普通模式及 OSCODE 模式均已完成 RV64 内核与用户态 Release 构建和 Easy-FS 镜像打包。本轮在 Docker/QEMU 7.0.0 中完成原生 usertests、Agent/Domain、Capability、Context、Foundation 和 Loop 六类回归，各重复 3 次；知弈 Host 到独立主干 Guest 的真实工具/审批/对账测试为 2 passed。原始日志和镜像哈希见验收矩阵对应目录。

范围限制：只交付三类有真实生产者的事件；Agent Loop 当前仅支持一个主线程；文件内容查询只匹配有界摘要；Bridge 每次 Guest 启动只绑定一个 Session。综合巡检演示、性能基准和外部模型联调仍待人工验收后执行。请先从 [运行与集成](AGENT_OS_INTEGRATION.md) 和 [验收矩阵](ACCEPTANCE_MATRIX_2026-12-06.md) 开始。
