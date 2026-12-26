# Agent 安全边界

本地 Path 在 fork 或创建者从快照分支时共享，内核写入前分离。跨域只读挂载要求独立的 SNAP_READ 授权，不能替换本地 Path。撤销生效边界见[快照授权](AGENT_COLLABORATION_V2.md)。持续查询按进程实例持有，域轮换时失效。精确等待只接受同域同代次实例。详见[协作内核 ABI 与验证边界](AGENT_COLLABORATION_RUNTIME.md)。

- Protected Path PTE 禁 W/X；Working 禁 X；两者间及前后有未映射页。用户写回校验低半区、加法边界及各页 U/R/W。工具在执行前预检整个输出；Context 物理写只走经过专门校验的环。
- 传统 `read`、pipe/writeback、进程等待、Context、Capability 和 tool/event 的写回共享页权限。设备映射不允许占据 Agent 地址空间。用户 ELF 从有界输入读取，校验段、入口、上界和映射空间。普通系统调用的未知编号返回 `-38`。
- 进程实例不随 PID 重用。AgentDomain 数字和代次校验、文件的持久槽与墓碑、IPC 的目标实例共同限定对象。文件资源和端点资源使用独立 rights，不能拿域权限替代。传统文件路径禁用保护前缀，文件读取、目录查询、属性修改或覆盖的权限互不等同。
- 单 hart 下内核态中断可交付计时/设备，但不抢占 FS 事务。Easy-FS 块 I/O 在持有自旋锁时轮询设备完成，防止调度到争锁者；这限制了 I/O 时延，用短块请求控制屏蔽时间。事件等待释放 PCB 后切换，生产时只在队列和 TCB 变更阶段短暂屏蔽中断。
- 上限包含 256 Agent 进程、每个进程的 Path/Working 页、事件与消息队列及全局文件目录和授权记录。Legacy 网络、普通多线程取消、恶意磁盘镜像和设备 I/O 故障不在本轮安全保证内。信号打断 Agent 事件等待；传统 UART、网络和同步阻塞沿用 rCore 行为。
- Bridge 是带固定 Domain 的普通权限 Agent；只有绑定到其 PID/Domain/代次的会话可进新代理入口。信任本机 loopback 客户端，未提供 TLS、外部认证或多租户隔离。外部模型密钥不进入 Guest。

以上是设计和源码检查结论；不代表已完成负向测试或安全认证。
