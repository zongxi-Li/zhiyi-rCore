# Agent Context 地址空间

第二阶段详见[受权快照窗口与本地 Path 的隔离](AGENT_COLLABORATION_V2.md)。

Sv39 用户低半区从低到高：

```text
ELF | 无映射页 | Protected Path (U/R/NX) | 无映射页
    | Working (U/R/W/NX) | 无映射页 | 用户栈
```

Protected Path 保留 AgentInfo v1 及原有 4200–4203 调用。1–16 页（默认 8），每页 8 个定长节点；有界 FIFO 序号环，按有效序号二分查找。普通内核回写要求 U/R/W，只有路径代码在 PCB 借用期间按单独的 RO PTE 检查访问受保护页。

Working Context 独立分配 8 页。4204 `working_context` 参数是 `(1, output, 0)`，返回 32 字节的 `WorkingContextInfo`：两个 u32（版本、页长）、两个 u64（基址、大小）、两个 u32（配额、保留）。只查询自身。Guest 可通过这段可写映射为工具提供输出缓冲区；缓存淘汰由 Guest 决定。创建与 exec 预检两个区域和映射开销。fork 默认只为 Path 建立共享只读映射，预检扣除共享数据页并保留建表开销。Working Context 仍逐页复制。exec 清零新映射并重设序号，失败保留旧地址空间。exit 释放两个映射，最后一个引用释放共享帧。

工具历史与显式摘要共享原 ContextNode 结构。显式摘要的 `reserved` 为全零；工具记录使用 `TOOLv1` 标记，包含请求 ID、Tool ID、状态、长度和有界指纹。工具指纹用于关联，不是签名；有副作用的调用不因历史记录或用户写回失败而重放。

原环行为、回滚、清空和序号布局详见 [Context Path 基线](CONTEXT_PATH_DESIGN.md)。
