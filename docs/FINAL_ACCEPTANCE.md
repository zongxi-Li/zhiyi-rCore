# AgentOS 交接与人工验收

基线是从 `origin/main` 同步的 `94a5e53d17c49503349dddb09670c62325620775`。开发在本地 main 按模块提交。以下“已实现”指代码已进入本地分支，运行行为留待人工验收。

| 要求 | 交付状态 | 人工验收入口 |
| --- | --- | --- |
| Agent 地址空间、配额、Context Path | 双区域和 v1 ABI 兼容已实现 | 4204；既有 `context_smoke`；核对 fork/exec 映射 |
| 内核结构化工具 | 静态注册、Schema、自动记录已实现 | 4300–4301；尝试无效长度、指针、重复 ID |
| 文件属性与内容索引 | Easy-FS 目录、属性 postings、内容前缀和恢复已实现 | 知识探索场景；同镜像重启并恢复 |
| 文件隔离与 IPC | 资源 Capability、租期、撤销、实例绑定已实现 | 比较同 Domain、跨 Domain、旧 handle |
| 心跳与等待 | HEARTBEAT、MESSAGE_RECEIVED、FILE_CHANGED 已实现 | 4400–4404；巡检场景 |
| Loop 与公平调度 | 4405–4406、两队列和统计已实现 | 观察终态回收，比较普通与优先调度 |
| 安全核查 | 已做源码检查和边界修补 | 运行原回归与跨页、过期、超限等负向检查 |
| Guest 演示 | 两套确定性程序已编写 | `agent_demo monitor` / `agent_demo knowledge` |
| Bridge | AOB 与内核 tool ABI 已接入 | `make -C os run OSCODE=1`；绑定并核对调用来源 |
| 外部模型与性能 | 未运行 | 由验收方接入模型和测量 |

普通模式及 OSCODE 模式均已完成 RV64 内核与用户态 Release 构建和 Easy-FS 镜像打包。现有用户态、Agent、Capability、Context 回归入口保留；CI 新增 OSCODE 镜像构建步骤。本轮未运行 QEMU、回归、负向验证或性能实验。

范围限制：只交付三类有真实生产者的事件；Agent Loop 当前仅支持一个主线程；文件内容查询只匹配有界摘要；Bridge 每次 Guest 启动只绑定一个 Session，且未联调外部 OScode 或模型。请先从 [运行与集成](AGENT_OS_INTEGRATION.md) 开始。
