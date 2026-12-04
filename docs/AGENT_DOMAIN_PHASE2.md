# AgentDomain 第二阶段生命周期

Agent Process 沿用 rCore 的 PCB、地址空间和线程调度器。AgentDomain 负责成员关系和所有权。Domain ID 由内核单调分配，回收 PID、退出进程和交接 Primary 均不改变 Domain ID。

## 进程身份和代次

每个 PCB 都有单调分配的进程实例号。fork 产生新实例号，exec 保留当前实例号。Domain 内部按 `(PID, 实例号)` 匹配身份，成员绑定还记录加入时的代次。进程进入退出流程后无法再作为交接目标。PID 字段仍用于展示和兼容查询。

代次从 1 开始。每次成功交接同时更新所有者和 Primary，并将代次加 1。原 Primary 留在成员集合中，按 Worker 处理。已加入成员保留原加入代次。在新代次 fork 出来的 Worker 记录新的加入代次。关闭通过不可逆的状态转换禁止新成员加入。生命周期操作先校验预期代次，过期请求返回 `ESTALE`。实例号和代次耗尽时返回错误，计数器不回绕。

## 状态转换

| 转换 | 条件和效果 |
|---|---|
| Created → Active | PCB、Context Region、用户栈、内核栈、trap context 和发布容量准备完成后，登记 Primary 并发布 Domain |
| Active → Active | Primary 向存活的同域 Worker 交接所有权和 Primary 角色 |
| Active → Closing | 所有者或 Primary 显式关闭，或 Primary 开始退出。拒绝新成员加入和再次交接 |
| Closing → Completed / Failed | Primary 完成退出且最后一个成员清理完成。终态及退出码取自最后一任 Primary |
| Completed / Failed → Released | 所有者显式释放。所有者已退出时，由内核自动释放终态 Domain |

显式关闭保留已加入的成员，直到它们正常退出或 Primary 开始退出。Primary 开始退出时请求所有其他成员以 `-125` 退出。任一线程的致命异常都终止其整个进程。被取消的睡眠、同步等待和阻塞读写先退出内核调用，随后再回收线程资源。已提交的磁盘 I/O 等待设备确认完成，以保持 DMA 缓冲区有效。

普通 Worker 退出只移除自己的成员记录。创建者先于 Primary 退出时，清除所有权，已运行成员继续执行。最后一个成员退出后自动释放无主的 Domain。进程退出仍由父进程或 init 通过 wait 回收 PID。Domain 的历史查询记录只保存值，不持有 PCB 或 TCB。

## 系统调用

4000 和 4001 保持原有参数和 AgentInfo v1 布局。4002 和 4004 继续使用 64 字节、8 字节对齐的 AgentDomainInfo v1。

| 编号 | 参数 | 行为 |
|---|---|---|
| 4002 | PID, AgentDomainInfo* | 查询自身（PID 为 0）或直接子进程关联的 Domain |
| 4003 | Domain ID | 兼容释放接口，只操作代次 1 |
| 4004 | Domain ID, AgentDomainInfo* | 所有者按 ID 查询。process_generation 为 0，允许在 waitpid 后查询终态 |
| 4005 | PID | 取得自身或直接子进程的实例号 |
| 4006 | 预期代次, 目标 PID, 目标进程实例号 | 当前 Primary 将所有权和 Primary 角色交给同域 Worker |
| 4007 | Domain ID, 预期代次 | 所有者或 Primary 关闭 Domain |
| 4008 | Domain ID, 预期代次 | 所有者释放终态 Domain |

查询已释放 ID 或重复释放返回 `ENOENT`。匹配当前代次但调用者无权限时返回 `EACCES`。交接目标实例号失效或代次不匹配时返回 `ESTALE`。尚有成员的 Domain 不能释放，关闭域拒绝 fork，返回 `EBUSY`。注册表最多保留 64 个 Domain。

## 失败回滚

Agent 创建和 fork 先准备完整的地址空间及主线程，再登记成员、父子关系、PID 和就绪任务。Context Region 的数据帧及下级页表分配可失败，已映射页会在失败时回滚。Agent exec 在新地址空间、用户栈和 trap context 全部准备好后再替换旧空间。PID、TID、内核栈及未发布对象按原所有权路径回收。

## 验收

```bash
python3 os/scripts/agent-phase1-verify.py --mode all --repeats 5
```

命令依次执行全量 rCore usertests、AgentDomain 生命周期测试和连续 Agent Smoke。生命周期测试覆盖所有权交接、代次与 PID 复用、主动关闭、正常和致命退出、定时器及同步等待取消、Context Region 失败注入、注册表耗尽回滚和重复释放。测试核增加诊断系统调用，三轮运行比较物理帧、内核堆、进程、任务、就绪队列、内核栈、Timer、Domain 数量和 init 待回收的僵尸进程数。普通构建不包含该诊断入口。

当前实现使用单核 QEMU 的内核同步模型。恢复代次、COW、完整 Capability 和 IPC 属于后续阶段。
