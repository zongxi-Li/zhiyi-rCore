# Context Path 设计

第二阶段详见[独立快照、只读授权与历史分支](AGENT_COLLABORATION_V2.md)。

基线为 `origin/main` 的 `1af0fd62c014c1280601c6308c47fceab5b7cad6`，开发分支为 `feature/context-path-kernel`。

## 内存与权限

沿用 Agent ELF、保护页、Context Region、保护页、用户栈的布局。Context Region 使用用户态可读、不可写、不可执行的页表权限（R/U）。第一阶段的直接写入由 `context_push` 替代。读取内容可以使用本进程中的映射地址。内核在持有当前 PCB 的独占访问期间检查该页表的每个 Context 页，再通过内核物理内存映射读写。普通用户态写回接口继续要求目标页有 W 权限，包括文件读取和 pipe 描述符回写。文件写入使用 Context Region 作为源时，内核对已验证的范围建立受页配额限制的副本，再执行可能阻塞的 I/O。AgentInfo v1 的 72 字节布局、旧系统调用编号、AgentDomain 和 Capability 接口保留。

PCB 沿用 `AgentContextMeta`，仅存放 base、size、pages、head、count、version、next_sequence。Context Region 从偏移 0 开始排列定长记录。每个 4096 字节的页容纳 8 个节点，配额为 1–16 页，默认 8 页，容量分别为 8–128 节点，默认 64 节点。每个 Path 页由引用计数管理，路径不逐节点分配堆内存。创建、fork 和 exec 会预检页数。共享路径写入前整批准备需要分离的页，申请数据帧失败返回 `-12`，保持原内容。

## RV64 ABI v1

定义、系统调用编号和布局断言由内核与用户库共同编译同一个模块。整数使用定宽小端表示，下面的偏移和大小均以字节计。

| 类型 | 大小 / 对齐 | 字段和偏移 |
| --- | --- | --- |
| ContextNode | 512 / 8 | sequence u64 @0、timestamp u64 @8、request_len u16 @16、result_len u16 @18、flags u32 @20、request [u8; 240] @24、result [u8; 240] @264、reserved [u8; 8] @504 |
| ContextPushArgs | 32 / 8 | request_ptr u64 @0、result_ptr u64 @8、request_len u32 @16、result_len u32 @20、flags u32 @24、reserved u32 @28 |
| ContextPathInfo | 56 / 8 | abi_version u32 @0、node_size u32 @4、base u64 @8、size u64 @16、version u64 @24、next_sequence u64 @32、head u32 @40、count u32 @44、capacity u32 @48、slot u32 @52 |

timestamp 为内核单调计时的毫秒数，允许同一毫秒内的多个节点。sequence 决定路径顺序。flags 由 Agent 提供，当前版本把所有位作为不透明值保留。节点的保留字段及摘要未使用空间全部清零。摘要为任意字节，每个上限 240；零长度允许空指针，指针值被忽略。

| 编号 | 系统调用 | a0、a1、a2 | 成功返回 |
| --- | --- | --- | --- |
| 4200 | context_push | ABI 版本 1、ContextPushArgs 地址、0 | 正的 sequence |
| 4201 | context_query | ABI 版本 1、sequence（0 表示路径总览）、ContextPathInfo 写回地址 | 0 |
| 4202 | context_rollback | ABI 版本 1、非零 sequence、0 | 0 |
| 4203 | context_clear | ABI 版本 1、0、0 | 0 |

查询总览时 slot 为 `u32::MAX`。按序号查询时 slot 为物理槽号，调用者可从 `base + slot * node_size` 读取记录。逻辑位置 i 的物理槽号为 `(head + i) % capacity`，其中 `0 <= i < count`。序号可能有空洞。用户态使用 `context_query(None)` 取得总览，`context_query(Some(sequence))` 取得匹配槽。用户库按值读取节点，每次读取后用查询确认版本，发现快照过期时返回 `-11`。单核上可以直接访问映射，自行管理多线程场景的快照有效性。

| 错误 | 条件 |
| --- | --- |
| -13 EACCES | 当前进程没有 Agent Context |
| -22 EINVAL | ABI 版本、保留参数、长度或显式目标序号无效，或创建时的页数超限 |
| -14 EFAULT | 指针为空、地址溢出或不在用户低半区，页缺少相应权限，或 Context 页映射校验失败 |
| -2 ENOENT | 目标序号已淘汰、回滚删除、清空或从未分配 |
| -28 ENOSPC | 区域容不下一个节点。现有有效页配额始终能容纳节点，满环按 FIFO 处理 |
| -75 EOVERFLOW | 下一个序号无法以正的 syscall 返回值表示，或路径版本无法递增 |

## 环形缓冲区和生命周期

创建后 head、count 为 0，version、next_sequence 为 1。每次成功追加先完整读取并验证输入，再发布节点及元数据。满环写入 head，随后移动 head。追加的序号严格递增。查找在有效记录上按序号二分。回滚保留目标和更早记录，清零被移除的槽。清空清零全部有效槽并将 head、count 置 0。每次实际修改使 version 加一。回滚到末尾和重复清空均为成功的空操作，版本保持原值。回滚和清空均保留 next_sequence。所有失败路径在修改有效节点和元数据前返回。

fork 按值复制 PCB 路径元数据。默认 `path-cow` 共享用户只读的 Path 页，内核追加、覆盖、回溯或清空之前分离实际写入的页。关闭开关时恢复物理深拷贝。父子各自演进，序号只在单个进程映像内有意义。成功 exec 保留 Agent 身份、PID、页配额及所属 Domain，并重建零填充区域和初始路径版本、序号。失败 exec 保留原映像及路径。退出由 MemorySet 撤销映射并回收 Context Region，PCB 清除 Agent 元数据。所有路径调用只使用当前 PCB、无目标 PID，也不能指定任意 Agent 读取其历史。普通 fork 沿用[第一阶段共享分支实现](AGENT_COLLABORATION_RUNTIME.md)。独立的[快照接口](AGENT_COLLABORATION_V2.md)允许创建者对指定实例授予只读视图。
