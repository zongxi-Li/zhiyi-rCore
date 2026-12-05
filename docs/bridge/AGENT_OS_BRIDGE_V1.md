# Agent-OS Bridge RPC v1

> 状态：桥接器设计基线（待实现）
> 适用仓库：`zhiyi-rCore`
> 目标：连接宿主机知弈 AgentOS 与 QEMU 中运行的 rCore，不把宿主机模型逻辑放入内核。

## 1. 架构与职责边界

桥接器由两个端点组成：

- **Host Adapter**：位于知弈 AgentOS 宿主进程内，作为现有 Tool Runtime 的扩展，向 OScode 暴露 `kernel.*` 工具；负责 RPC 客户端、会话、超时、重连、请求对账和事件消费。
- **Guest Bridge**：位于 rCore 用户态的常驻程序；负责接收 RPC、校验协议、分发方法、调用现有用户态 syscall wrapper，并将结果编码回传。
- **rCore Kernel**：负责真实的进程、Domain、Capability、内存、IPC 和恢复操作。Bridge 不得绕过内核检查或伪造内核状态。

宿主机源码读写仍由知弈现有 Local Runtime 和 Workspace Grant 承担，不经过 Guest Bridge。Guest 文件系统读写则是另一组明确授权的内核/文件系统接口，不能把宿主机路径当作 Guest 路径。

## 2. 传输选择

### 2.1 v1 使用 QEMU UART Serial TCP

使用 QEMU 已有 UART0，QEMU 在宿主机 loopback 上提供双向 TCP serial：

```text
-serial tcp:127.0.0.1:4321,server=on,wait=off,nodelay=on
```

如果 QEMU 在 Docker 容器中运行，容器内监听地址可配置为 `0.0.0.0`，但 Docker 只发布到宿主机 loopback：

```text
127.0.0.1:4321:4321
```

v1 仅允许一个 Host Adapter 连接该串口。QEMU TCP serial 是字节流，不提供应用消息边界，因此必须使用第 3 节的帧协议。不要把该端口暴露到公网；跨机器访问应使用 SSH 隧道。

### 2.2 不将当前 Guest TCP 栈作为 v1 控制通道

当前 rCore 的 `sys_connect` 实现是 UDP；`sys_listen/sys_accept` 使用手动调用 `net_interrupt_handler()` 的轮询路径；TCP 文件读写也在用户态 read/write 中轮询网络中断。现阶段它适合实验，不应未经专项可靠性测试就承担控制平面长连接。因此 v1 先使用 UART，后续可在网络栈可靠性验证通过后增加 TCP Transport Adapter。

### 2.3 串口所有权

OSCODE 启动配置下，Guest Bridge 是串口协议的唯一用户态写入者。内核启动日志只允许出现在 Bridge 握手之前；运行期间 Agent 输出不得直接写 UART 协议通道，应进入后续定义的日志/事件通道。Host Adapter 只接受带有 `@@AOB/1 ` 前缀的完整帧，其他启动文本作为诊断输出忽略。

## 3. RPC 帧协议

v1 使用 UTF-8 JSON Lines，帧前缀固定为：

```text
@@AOB/1 <JSON>\\n
```

- 最大帧长度：4096 字节（不含换行）。
- Guest 端通过 stdin fd=0 逐字节读取；当前 `Stdin::read` 要求单字节 UserBuffer。
- Guest 端通过 stdout fd=1 写出完整帧。
- JSON 正文必须保持单行；字符串中的换行由 JSON 转义。
- Host 端按字节流累积到换行，检查前缀、长度和 JSON 合法性。
- 不带前缀的内核启动日志不得被解析成 RPC。

### 3.1 Request

```json
{
  "v": 1,
  "kind": "request",
  "id": "host-session-uuid:000001",
  "session_id": "host-session-uuid",
  "method": "system.hello",
  "params": {}
}
```

### 3.2 Success response

```json
{
  "v": 1,
  "kind": "response",
  "id": "host-session-uuid:000001",
  "ok": true,
  "result": {}
}
```

### 3.3 Error response

```json
{
  "v": 1,
  "kind": "response",
  "id": "host-session-uuid:000001",
  "ok": false,
  "error": {
    "code": "METHOD_NOT_FOUND",
    "message": "Unknown RPC method",
    "retryable": false,
    "errno": null
  }
}
```

### 3.4 Event

```json
{
  "v": 1,
  "kind": "event",
  "session_id": "host-session-uuid",
  "seq": 1,
  "event": "bridge.ready",
  "data": {}
}
```

### 3.5 协议不变量

1. 每个 request 必须且只能收到一个 response；event 不代替 response。
2. response 的 `id` 必须与 request 完全相同。
3. 每个 session 的 event `seq` 单调递增；断线后通过 hello 重新同步。
4. 未知版本、未知 kind、超长帧、重复 JSON key、缺失必需字段均拒绝。
5. 未知 method 返回 `METHOD_NOT_FOUND`，不得 panic 或导致 Bridge 退出。
6. Host 侧超时后，副作用操作结果视为未知；必须先查询状态，不得直接盲目重发。
7. 修改性方法必须携带稳定 `idempotency_key`。Guest Bridge 在有限内存窗口内缓存已完成结果；缓存未命中且执行结果不确定时返回 `OUTCOME_UNKNOWN`。
8. Host 侧对账不是 Guest RPC 方法：在相同 `boot_id` 与 `bridge_pid` 下，Host 只能重放原始请求的完整 envelope（相同 session_id、request id、method、params 和 idempotency_key）。Guest 缓存命中时重放原响应；缓存淘汰后返回 `OUTCOME_UNKNOWN`，不得重新执行。
9. `boot_id` 或 `bridge_pid` 任一变化，都必须使旧的未知副作用请求失效；禁止向新 Guest 启动或新 Bridge 进程重放旧请求。

The Guest emits `request.recorded` after storing a mutation outcome and before its response, using the existing Event envelope with `data: {"request_id": "<original id>"}`. The Host may replay for reconciliation only after receiving this event for the exact session and request. Without this evidence it must report `OUTCOME_UNKNOWN` and send nothing, because an unseen request would execute on a cache miss. Older Guests can still be used for ordinary tool calls; replay is disabled without the receipt.

## 4. 会话与握手

Host Adapter 连接后首先发送 `system.hello`。Guest 返回：

```json
{
  "protocol": "aob.rpc.v1",
  "guest_os": "zhiyi-rCore",
  "boot_id": "guest-boot-identity",
  "bridge_pid": 3,
  "bridge_version": "0.1.0",
  "abi": {
    "agent": 1,
    "domain": 1,
    "capability": 1
  },
  "features": [
    "system.ping",
    "system.capabilities",
    "agent.create",
    "agent.info",
    "domain.info",
    "domain.release",
    "capability.call"
  ]
}
```

`boot_id` 在一次 Guest 启动生命周期内保持不变；重启后必须变化。`bridge_pid` 标识当前用户态 Bridge 进程。Host 不得把上一次 boot 或 Bridge 实例的 PID、Domain 或请求缓存当作当前状态。Host Adapter 断线重连后必须重新 hello；仅当 boot_id 与 bridge_pid 均未变化时，才允许通过重放原始幂等 envelope 对账。

## 5. v1 方法清单与现有 ABI 映射

| RPC method | Guest 实现 | 当前内核 ABI | 备注 |
| --- | --- | --- | --- |
| `system.hello` | Guest Bridge | 无 | 协议、ABI、boot_id、feature 协商 |
| `system.ping` | Guest Bridge | 无 | Bridge 存活探测 |
| `system.capabilities` | Guest Bridge | 无 | 返回本构建真实支持的方法清单 |
| `agent.create` | `sys_agent_create` | 4000 | 创建已打包在 Guest FS 中的 ELF 应用 |
| `agent.info` | `sys_agent_info` | 4001 | 按当前 syscall 的调用者/子进程访问边界 |
| `domain.info` | `sys_agent_domain_info_by_id` | 4004 | 仅查询当前调用者拥有的 Domain |
| `domain.release` | `sys_agent_domain_release` | 4003 | 服从内核状态与所有权检查 |
| `capability.call` | `capability_call` | 4100 | 请求携带 operation 与固定 ABI request |

v1 不得虚构尚未存在的能力：

- 当前没有 4005 Worker 创建 syscall，因此 `agent.spawn_worker` 不得出现在 v1 的可用 features 中。
- 当前没有通用内核进程枚举 syscall，Bridge 的本地登记表只能称为 `agent.managed.list`，不能宣称是全系统进程列表。
- 当前没有通用内核事件订阅 syscall，v1 的事件仅代表 Bridge 自己观察到的事实，不能伪装成内核完整 Trace。
- `system.reconcile` 不是 Guest RPC 方法。Host 的 `kernel_request_reconcile` 是本地对账工具，按原 request_id 重放完整请求；Guest 仅通过有限幂等缓存重放结果或返回 `OUTCOME_UNKNOWN`。
- Context、IPC、Recovery 工具必须等相应内核 ABI 实际合并后，才可加入 feature manifest。

## 6. 错误模型

| code | 含义 | retryable |
| --- | --- | --- |
| `PROTOCOL_VERSION_MISMATCH` | 协议主版本不匹配 | 否 |
| `FRAME_TOO_LARGE` | 帧超过上限 | 否 |
| `INVALID_REQUEST` | JSON 或 envelope 无效 | 否 |
| `METHOD_NOT_FOUND` | 方法不存在 | 否 |
| `INVALID_PARAMS` | 参数字段或类型不正确 | 否 |
| `KERNEL_ERRNO` | syscall 返回负 errno | 依 errno 判断 |
| `NOT_AUTHORIZED` | 内核权限拒绝 | 否 |
| `OUTCOME_UNKNOWN` | 请求可能执行但结果无法确认 | 否，必须对账 |
| `DUPLICATE_ID_CONFLICT` | 同一请求 ID 对应不同请求正文 | 否 |
| `BRIDGE_BUSY` | Bridge 暂时无法接收新请求 | 是 |
| `NOT_SUPPORTED` | 当前 Guest 构建未启用该能力 | 否 |

错误消息必须有界且不包含 API Key、宿主机路径、敏感上下文或完整模型输入。

## 7. 安全边界

- OScode Policy/Approval 决定宿主机侧是否允许发起工具调用；这不替代 rCore Capability。
- Guest Bridge 只能调用当前用户态进程实际持有权限的 ABI；不得提供任意内核内存读写、任意 syscall 编号执行或原始物理地址访问。
- 所有 syscall 仍由 rCore 完成指针校验、Domain 所有权校验和 Capability 校验。
- Host Adapter 的配置不能指定或提升 Guest 端权限。
- QEMU serial TCP 仅绑定宿主机 loopback；Docker 部署时容器端口映射也必须限制为宿主机 loopback。
- API Key 仅保留在宿主机知弈运行环境，绝不进入 Guest。

## 8. Guest Bridge 启动配置

普通开发模式必须保持不变：

- QEMU serial：`stdio`
- initproc：启动原有 `user_shell`

OSCODE 模式新增构建 Feature：

- `user/Cargo.toml` 增加 `oscode` feature。
- `os/Makefile` 通过 `OSCODE=1` 将该 feature 传递给 user 构建。
- 内核在该 feature 下启动专用 `oscode_bridge` Agent，普通模式仍由 `initproc` 启动 `user_shell`。
- 本合同的 v1 帧保持不变；扩展方法与会话绑定规则见 [Guest Bridge 实现](GUEST_BRIDGE_IMPLEMENTATION.md)。
- `oscode_bridge` 是用户态常驻进程，使用现有 fd=0/fd=1 与 UART 通信。
- Guest Bridge 退出、协议错误或未知方法不得引发内核 panic。

## 9. Host Adapter 在知弈中的集成合同

Host Adapter 不另起一个 Python/CLI 产品。它应作为知弈 AgentOS 现有 Tool Runtime 的新增 Provider/Delegate：

- 实现现有 `ToolRuntime` 协议所需的 `list_tools/describe/execute/astream_execute/scoped` 能力，或由现有 Composite Tool Runtime 聚合。
- 对 OScode 暴露 `kernel.*` 命名空间工具。
- 保留 Local Runtime 原有 `fs.read/fs.list/fs.write/fs.patch/shell.exec` 能力，不把 Guest 控制通道混入宿主机文件授权。
- 通过现有 `AuditedToolRuntime` 和 Policy/Approval 包装，不绕开工具授权。
- 不把 RCoreBackend 误实现为 `ResourceExecutionAdapter`：后者用于执行一个已绑定的远端 Agent Step；内核管理工具是控制面 Tool Provider。
- 工具 schema 只暴露白名单参数，禁止 `syscall_id`、指针、物理地址、任意内存地址等字段。

建议工具名：

- `kernel.system.ping`
- `kernel.system.capabilities`
- `kernel.agent.create`
- `kernel.agent.info`
- `kernel.domain.info`
- `kernel.domain.release`
- `kernel.capability.call`

## 10. 验收矩阵

### 协议单元测试

- 正常 request/response/event 编解码。
- 非法 UTF-8、非法 JSON、重复 key、缺字段、未知版本。
- 超长帧、空帧、无前缀日志、半帧、粘包、连续多帧。
- request id 关联、event sequence、幂等缓存、重复 ID 冲突。

### Guest QEMU 集成测试

- QEMU 启动后 Host Adapter 能连接，不要求等待客户端才启动 Guest。
- hello 返回正确 boot_id、ABI 版本和 feature manifest。
- agent.create 返回真实 PID；agent.info 返回与内核一致的 AgentInfo。
- domain.info/domain.release 按内核权限执行。
- capability.call 对有效、无效和越权操作返回真实内核结果。
- 未知方法、错误参数和过长帧不会导致 Guest Bridge 或内核 panic。
- Host 断线重连后重新握手；未知执行结果先对账，不重复创建 Agent。

### 知弈集成测试

- Mock Guest 测试不依赖 QEMU。
- OScode Tool Runtime 能发现、调用和取消 kernel 工具。
- 工具调用经过现有 Policy/Approval/AuditedToolRuntime。
- Local Runtime 文件操作与 Kernel Adapter 的授权域相互隔离。
- 所有响应都保留 request_id、session_id、boot_id 和 syscall errno。

## 11. 当前实现审计依据

本设计对应当前 `zhiyi-rCore` 主分支已有实现：

- `os/src/syscall/mod.rs`：4000–4004 Agent/Domain syscall，4100 Capability syscall。
- `os/src/syscall/agent.rs`：Agent 创建、查询、Domain 查询和释放。
- `user/src/agent.rs`：AgentInfo 与 AgentDomainInfo 的用户态 ABI 镜像。
- `user/src/syscall.rs`：用户态 syscall wrapper，已提供 Agent 与网络 syscall。
- `user/src/bin/initproc.rs`：当前启动 user_shell。
- `user/src/console.rs`：stdin/stdout 通过 fd=0/fd=1。
- `os/src/fs/stdio.rs`：Stdin 当前要求单字节读取。
- `os/src/net/tcp.rs`、`os/src/syscall/net.rs`：当前 TCP 读写/accept 使用实验性轮询路径。
- `os/Makefile`：当前 QEMU 使用 `-serial stdio`，已有 virtio-net 与 hostfwd 配置。

本文件是协议设计合同，不代表上述 Guest/Host 代码已经实现。
