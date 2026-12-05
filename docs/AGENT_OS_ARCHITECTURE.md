# 知弈 AgentOS 架构

沿用 rCore 单 hart、Sv39、PCB/TCB、AgentDomain、Capability 和 Easy-FS。Guest Agent 决定工具、策略、缓存和摘要；内核保管地址映射、授权、文件、上下文路径、等待与唤醒；宿主负责 UI 和外部模型。

```mermaid
flowchart TD
    Host[Host OScode / 外部模型] -->|AOB RPC v1| Bridge[Guest Bridge Agent]
    Guest[Guest 演示或 Agent 应用] -->|RV64 ABI| Tools[Kernel Tool Registry]
    Bridge -->|已绑定 Agent 的 RV64 ABI| Tools
    Tools --> PCB[PCB / Domain / Capability]
    Tools --> FS[Easy-FS / 文件属性与索引]
    Tools --> Path[Protected Context Path]
    Tools --> Work[Agent Working Context]
    FS --> Events[PCB 事件与 IPC]
    Tools --> Events
    Timer[时钟中断] --> Events
    Events --> Scheduler[rCore 双 FIFO 调度]
```

依赖顺序：双 Context 区和 ABI → 工具注册和调用 → 文件 / Capability → 事件、IPC 和调度 → Guest 与 Bridge。文件和消息的授权检查由内核在处理请求时完成，Bridge 不持有其他 Agent 的身份。

- [Context 地址空间](AGENT_CONTEXT_DESIGN.md)
- [工具协议与 ABI](KERNEL_TOOL_RUNTIME.md)
- [Agent 文件系统](AGENT_FILE_SYSTEM.md)
- [事件状态机、IPC 和调度](AGENT_LOOP_RUNTIME.md)
- [安全边界](AGENT_SECURITY_MODEL.md)
- [运行和接口集成](AGENT_OS_INTEGRATION.md)
- [验收状态](FINAL_ACCEPTANCE.md)
