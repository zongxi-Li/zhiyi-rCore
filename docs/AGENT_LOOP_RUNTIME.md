# Agent Loop Runtime

第二阶段详见[心跳到期堆及域内等待交接](AGENT_COLLABORATION_V2.md)。

普通事件继续使用 4400–4406。新增 4500 支持同域精确回复等待和限深优先级继承，4502 等待查询就绪。详见[协作内核 ABI 与验证边界](AGENT_COLLABORATION_RUNTIME.md)。

```mermaid
stateDiagram-v2
    [*] --> Created
    Created --> Ready: 注册
    Ready --> Running: 调度
    Running --> Ready: 时间片或主动让出
    Running --> Waiting: 等待订阅事件
    Waiting --> Ready: 事件或中断等待
    Running --> Completed: Complete
    Running --> Failed: Fail
    Completed --> [*]: exit(0)
    Failed --> [*]: exit(1)
```

新调用都用 `a0=1`：4400 heartbeat_set（毫秒，10–60000）、4401 stop（0）、4402 watch（位掩码）、4403 wait（40 字节输出地址）、4404 unwatch（位掩码）、4405 loop（动作 0/1/2/3，Wait 的 a2 为输出指针）、4406 priority（0 或 1）。其余 a2 为 0。Continue 留在 Running。运行态由主 TCB 驱动；Agent 只设一个 Loop 主线程，多 Agent 用 fork 或 create，普通进程线程接口保留。终态主动退出，使用现有 Domain 回收路径。fork、exec 不复制事件、心跳、消息和优先队列设置。

支持事件 1 HEARTBEAT、2 MESSAGE_RECEIVED、3 FILE_CHANGED，对应掩码 1/2/4。事件为两个 u32（ABI、kind）和四个 u64（时刻、来源、值、丢弃计数）。心跳由 100 Hz tick 产生，迟到的多个周期合并计数；更新或停止会删除待处理旧心跳。文件事件投递至当前文件所有 Domain：source 是文件 ID，value 是内容版本，删除时为 0。IPC 事件提示读取消息；消息独立排队，注册后已有消息会产出通知。

队列最多 32 事件，满时丢新并累计，在下一次成功读取时返回计数。unwatch 清除对应事件。wait 校验可写范围，再在同一中断屏蔽区内注册 waiter 并把 TCB 转成 Blocked；释放 PCB 后才调用调度器。事件生产先移除登记再唤醒，调度器只把有效 Blocked TCB 放一次就绪队列，不靠轮询。Exit 清除注册、定时器、就绪项和消息队列。RESOURCE_AVAILABLE、DOMAIN_STATE_CHANGED、SHUTDOWN 尚未接入，掩码拒绝未实现的位。

IPC 接收队列 16 条，payload 512 字节。消息头 64 字节：ID、发送 PID、发送 Domain、接收 PID、类型、毫秒、payload 长、发送实例，均为 u64。同 Domain 直接送达；跨 Domain 由真实接收者发放带租期的 Endpoint Capability，目标 PID 还需匹配实例。满队列返回 `-11`，已入队的消息不会因为授权后来撤销而删除。默认先按组的加权服务量选组，再在组内交替取普通与优先任务。一次性交接只能在优先队列轮次内改变目标次序。资源工具提供 dispatch、wake、累计事件等待毫秒统计。


## 等待和唤醒验收

```sh
python3 os/scripts/agent-phase1-verify.py --mode loop --repeats 3
```

agent_demo loop 启动 Monitor 程序。子进程先只订阅文件变更。父进程两次观察到它处于 Waiting 后才修改同 Domain 的文件。子进程确认事件的文件 ID，进行类型、标签和关键词组合查询，并用自身 Context Path 验证查询记录。之后取消文件事件订阅，单独等待心跳，再完成一次查询。

内核仅在已阻塞的 Monitor 被实际唤醒、交付事件并成功查询后，记录这次等待和查询的证据。调度次数分别取自进入等待时、入就绪队列时和查询时。Domain 所有者可在进程退出后读取当前代次的证据，分别保留最近一次文件变更和心跳记录。

`agent.loop_trace` 的执行 PID 与创建返回的主 PID 有意分开：`agent_loop_monitor` 在主 Agent 内 fork 一个 Domain 成员等待和查询。trace 同时返回 `primary_pid`、执行 `pid`、`instance` 和 `domain_role`。其 `context` 子对象明确标记 `space=agent_context_path`，并返回所属 PID/instance/Domain/generation、sequence、Context version、节点时间、Tool ID 和 errno。它不是 Bridge 的 Context Path；`context.record` 只查询 Bridge 自己的路径。

`READ_MONITOR_TRACE`（ID 8）保持 104 字节（13 个 little-endian u64 字段）。`READ_MONITOR_TRACE_CONTEXT`（ID 9）返回 168 字节并保留前 13 个字段。两个工具描述符的最大结果长度分别为 104 和 168 字节。扩展记录的字段按顺序为执行 PID、instance、event kind、source、waiting since、event timestamp、dispatches at wait、dispatches at wake、wakeups、dispatches at query、file ID、match count、Context sequence、primary PID、Domain role、Domain ID、generation、Context version、Context timestamp、Tool ID 和 errno。

2026-12-06 主干 QEMU 验收重复 3 轮。每轮同时运行两个 Monitor Domain；文件变更和心跳等待期间 dispatch 均不增长，唤醒后才增加。新鲜 OScode Guest 实测 Domain #4 的主 PID #4 fork 执行 PID #5（instance #6）；file_changed 等待 40 ms、dispatch 1->1、Context Path #5、version 6，heartbeat 等待 109 ms、dispatch 2->2、Context Path #8、version 9。两条 Context 节点均为 `query_file` / errno 0，均命中文件 #2。Host 的原始 JSON 回执保存在验收矩阵所列 evidence 目录。

### File-specific monitoring and comparison

`agent_loop::watch_file(file_id)` subscribes to one protected file in the caller's AgentDomain. The kernel filters unrelated file IDs before enqueueing or waking the Agent. The existing event-mask API still accepts an unfiltered subscription.

`agent_loop_monitor` updates an unrelated file while the Monitor is blocked, then runs three timed queries as a polling baseline. It asserts that the Monitor remains blocked after every query. The final target write wakes the Monitor; compare `LOOP_IDLE_COMPARE` with the dispatch counters in `agent.loop_trace`.

### 通过知弈监视已有文件

在知弈的 Agent 文件面板选中文件并启动巡检。Bridge 核验受保护文件的访问权限，在同一个 AgentDomain 内派生监视进程。监视进程通过 `watch_file` 指定文件 ID，并通过 `wait` 在 Guest 内阻塞。知弈短轮询 `watch.status`，只读取巡检状态。

每个 Bridge 会话同时运行一个单次巡检。收到目标变更后，监视进程回报文件 ID、事件版本、进程实例及等待前和恢复后的调度计数。其他文件的变更由内核过滤。巡检可以取消，重新启动可等待下一次变更。
