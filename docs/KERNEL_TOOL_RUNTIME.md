# Kernel Tool Runtime

共享 ABI 见 [agent_runtime.rs](../abi/agent_runtime.rs)，注册及结果编码见 [tool_runtime.rs](../os/src/tool_runtime.rs)。所有整数小端。

| Syscall | a0, a1, a2 | 成功返回 |
| --- | --- | --- |
| 4300 tool_call | 请求地址、输出地址、容量 | 实际写回字节数 |
| 4301 tool_list | ABI=1、从零开始的索引、256 字节输出地址 | 256；枚举结束为 0 |

请求头 32 字节：版本 u32、总长 u32、工具 ID u32、参数数目 u16、保留 u16、请求 ID u64、Capability u64。ID 为零时先放名称 TLV，不计入参数数目。TLV 为类型 u8、保留 u8、长度 u16、紧跟值；类型 1 为 u64（8 字节），2 为 UTF-8，3 为任意字节。请求和响应上限 4096 字节，参数最多 8 个。每个进程映像的请求 ID 必须严格递增。

结果头 40 字节：版本 u32、工具 ID u32、请求 ID u64、状态 u32（0 成功，1 失败）、errno i32、类型 u32、有效负载长度 u32、记录序号 u64。类型 1/2/3 对应记录、字节和分页。调用方容量必须至少容纳头和工具声明的最大结果，内核校验全段后才执行，容量不足返回 `-105`，不截断、不执行。未知工具及参数/权限错误可在已成帧的响应中返回；不可读请求、非法头、重复 ID、不可写输出等由 syscall 直接返回负 errno。序号为 0 表示执行结果可用、历史追加失败，不能据此重试副作用。显式 `context_push` 是独立策略摘要。

发现记录：ID、返回类型、最大结果长度为连续 u32，偏移 12–15 是参数数目、授权范围（0 自身，1 资源检查）、名称长度、保留；偏移 16 为名称，偏移 48 有 8 个可选的 26 字节 Schema 格，每格为类型、名称长度、长度上限 u16、名称。在自身或明确授权的进程、Domain、文件或 IPC 端点上执行。工具列表包括进程/Agent/Domain 查询、系统状态、Context、资源统计、文件与 IPC；查询记录按处理函数中的 u64 字段顺序编码。文件及 IPC 负载详见对应协议文档。

内核按大小一次性分配有界缓冲，固定 Schema 顺序校验。静态注册查找为 O(工具数)，TLV 校验为 O(输入字节数)。当前实现不接收动态注册。

| 系统类工具 | 成功负载（未特别标注时为连续 u64） |
| --- | --- |
| query_process、query_agent | PID、进程实例、Domain ID、代次、线程数、Agent 类型、Loop 状态、心跳毫秒；普通进程的类型和状态为 u64::MAX |
| get_system_status | 单调毫秒、空闲帧数、页大小 |
| read_context | sequence=0 返回 ContextPathInfo v1，否则返回匹配的 ContextNode v1 |
| query_domain | Domain ID、代次、状态、主 PID、所有者 PID、成员数 |
| read_worker_receipt | 仅目标 Domain 所有者可查询当前代次。结果为空或包含 Worker PID、进程实例、文件 ID、授权句柄、读取字节数、Worker Context Path 序号，以 u64 编码 |
| read_monitor_trace | ID 8，仅 Domain 所有者可验证当前代次。按事件类型返回空结果或 13 个 u64，依次为 Monitor PID、进程实例、事件类型、事件来源、进入等待时刻、事件时刻、阻塞起点调度数、唤醒时调度数、累计唤醒数、查询时调度数、唯一匹配文件 ID（否则为 0）、匹配数、Monitor Context Path 序号 |
| read_monitor_trace_context | ID 9，继承 read_monitor_trace 的权限和 13 个基础字段，追加主 PID、Domain 角色、Domain ID、代次、Context 版本、Context 时间戳、工具 ID 和 errno，共 21 个 u64 |
| get_resource_usage | 路径字节、节点数、Working 字节、线程数、FD 数、已受理的最近请求 ID、dispatch 次数、wake 次数、累计事件等待毫秒 |
