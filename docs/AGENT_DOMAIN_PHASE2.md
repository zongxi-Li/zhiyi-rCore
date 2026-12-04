# Agent Domain：第二阶段内核设计与实现

## 目标

将 Agent 从“带有额外 PCB 字段的普通进程”提升为内核可管理的逻辑执行域。

- **AgentDomain**：内核管理的逻辑身份、代次、生命周期和成员集合。
- **Agent Process**：AgentDomain 的执行载体。一个 Domain 可以拥有主进程和多个 Worker 进程。
- **PID**：仅标识某次进程实例；AgentDomain ID 跨进程替换保持稳定。
- **Generation**：标识 Domain 的执行代次。后续恢复时递增，用于拒绝旧代次的消息和能力句柄。

本阶段不重写 rCore 的进程、内存或调度器；复用现有 PCB、Arc、UPIntrFreeCell、PID 管理和用户内存复制机制。

## 内核对象

`AgentDomain` 当前包含：

- `domain_id`：单调分配的逻辑身份。
- `owner_pid`：创建该 Domain 的父进程。
- `generation`：当前执行代次，初始为 1。
- `state`：Active、Degraded、Recoverable、Recovering、Completed、Failed。
- `primary_pid`：主执行进程 PID。
- `members`：当前代次的主进程与 Worker 成员。
- `last_exit_code`：最近一次成员退出码。

PCB 通过 `AgentDomainBinding` 引用 Domain，并记录本进程加入时的 generation 与 role。Agent fork 出来的子进程加入同一 Domain，角色为 Worker；普通进程不属于任何 AgentDomain。

## 生命周期状态

| 状态 | 含义 |
|---|---|
| Active | 主 Agent 进程仍然运行 |
| Degraded | 主进程已退出，但 Worker 仍然存在 |
| Recoverable | 所有成员已退出，主进程以非零状态退出，可尝试恢复 |
| Recovering | 已创建新代次，等待恢复过程完成 |
| Completed | 主进程正常完成，且所有 Worker 均已退出 |
| Failed | 后续恢复策略确认不可恢复 |

本阶段实现创建、成员加入/退出、状态汇总、查询和终态释放。恢复进程创建、Generation Fencing 对 IPC/Capability 的强制校验将在后续阶段接入。

## ABI

保留原有 AgentInfo ABI v1（syscall 4001），新增：

| 编号 | 系统调用 | 参数 | 作用 |
|---|---|---|---|
| 4002 | agent_domain_info | pid, AgentDomainInfo* | 查询自己（pid=0）或直接子进程所属 Domain |
| 4003 | agent_domain_release | domain_id | 释放调用者创建且已终态、无成员的 Domain |

AgentDomainInfo 为 repr(C)、64 字节、8 字节对齐，包含 ABI 版本、状态、Domain ID、当前代次、目标进程加入时的代次、Owner PID、Primary PID、成员数量和最近退出信息。内核在写入前校验整个用户缓冲区。

release 只允许 owner 调用，且 Domain 必须无活动成员并处于 Recoverable、Completed 或 Failed 状态。活跃 Domain 返回 EBUSY。

## 安全与边界

- 只能查询当前进程或直接子进程，不能枚举任意 Domain。
- Domain ID 不等于 PID；PID 回收不影响 Domain ID。
- fork 子进程继承 Domain 身份，但以 Worker 角色加入。
- 主进程退出时不立即销毁 Domain；内核保留 Domain 元数据以支持后续恢复。
- Domain 注册表最多保留 64 个对象；完成或进入可恢复终态后由 owner 显式 release。
- 目前是单核 rCore 运行模型，不宣称 SMP 并发安全。
- 当前 syscall 只建立逻辑身份和生命周期元数据，不代表已实现完整进程恢复、COW 快照或 Capability Fencing。

## 验收

`agent_smoke` 应验证：

1. 普通进程查询自身 Domain 返回 EINVAL。
2. Agent 创建后获得非零 Domain ID，generation=1，成员数为 1。
3. Agent fork Worker 后成员数变为 2；Worker 退出后成员数回到 1。
4. 活跃 Domain 无法 release，返回 EBUSY。
5. Agent 正常退出后，Domain 变为 Completed，成员数为 0，退出码为 0。
6. waitpid 回收子进程后，owner 可以 release Domain。
7. 原 AgentInfo ABI v1 与既有边界测试保持不变。

在 Docker 开发容器中执行：

```bash
make -C os build
make -C os run TEST=1
make -C os run
# QEMU shell:
agent_smoke
```

## 后续路线

1. 把 Domain generation 接入 IPC 消息与 Capability 句柄，实施 fencing。
2. 将 Context Region 抽象为可版本化 Context Memory Object。
3. 为 Domain 增加 CPU/内存/Worker 数量预算。
4. 增加语义检查点与内核执行检查点的提交协议。
5. 在 Domain 生命周期上实现进程级和系统重启级恢复。
