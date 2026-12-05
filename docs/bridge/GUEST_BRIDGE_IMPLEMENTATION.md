# Guest Bridge 实现与运行

协议以 [AOB RPC v1](AGENT_OS_BRIDGE_V1.md) 和 [JSON Schema](aob-rpc-v1.schema.json) 为准。

## 启动

```bash
make -C os run
make -C os run OSCODE=1
```

普通模式使用串口 stdio，initproc 启动 user_shell。OSCODE 模式由内核启动具备普通 Agent 权限的 oscode_bridge。QEMU UART TCP 只绑定 loopback，默认端口 4321，可用 `SERIAL_PORT` 修改端口。TCP 未经认证，请仅连接受信任的宿主端。

手工联调从两条 AOB 帧开始。每帧以 LF 结尾，示例会话 ID 可更换：

```text
@@AOB/1 {"v":1,"kind":"request","id":"hello-1","session_id":"manual-1","method":"system.hello","params":{}}
@@AOB/1 {"v":1,"kind":"request","id":"bind-1","session_id":"manual-1","method":"agent.bind","idempotency_key":"bind-1","params":{}}
```

## 方法参数

| 方法 | params |
| --- | --- |
| system.hello、system.ping、system.capabilities | 空对象 |
| agent.create | `path` 为已打包的 Guest ELF 名称。可选 `agent_type`（默认 0）和 `context_pages`（默认 0，沿用内核默认配额） |
| agent.info | `pid` |
| domain.info | 按 ID 查询时传 `domain_id`，按现有 4002 的自身或直接子进程语义查询时传 `pid` |
| domain.release | `domain_id` |
| capability.call | `operation` 是固定的 4100 ABI 操作枚举，`request` 对应下表 |
| agent.bind | 空对象，返回 `pid`、`domain_id`、`generation` |
| tool.list | `index`；返回 `descriptor_b64` 或 `done` |
| agent.loop.info | bind 返回的三个身份字段 |
| tool.call、context.query、file.query、file.read、file.write、agent.message | bind 返回的三个身份字段及 `packet_b64` |

`agent.info` 保留 Context Region 的大小、页数、计数和版本等元数据。地址字段只存在于本地 ABI 结构。4100 的输出缓冲区由 Bridge 在本地构造；RPC 遇到 Host 传入的 `output`、地址、未知字段或未知操作会拒绝。

| 4100 操作 | request |
| --- | --- |
| 0 Create | domain_id、generation、rights、lease_ms |
| 1 Info | handle |
| 2 Delegate | handle、rights、lease_ms、target_pid、target_instance |
| 3 Restrict | handle、rights、可选 lease_ms |
| 4 Revoke | handle |
| 5 QueryDomain | handle、domain_id、generation |
| 6 Subject | domain_id、target_pid |
| 7 Next | 可选 handle |
| 8 Rotate | domain_id、generation、可选 handle |

修改性请求包括 agent.create、domain.release 和 4100 的 0、2、3、4、8。稳定的 `idempotency_key` 放在请求顶层。8 条缓存内，相同 Session 中请求 ID 或幂等键的重试会重放对应结果。重试保留相同的序列化 params。淘汰记录通过本次启动的固定大小历史筛查保守返回 `OUTCOME_UNKNOWN`，碰撞也可能需要对账。更换 Session 不会重放旧 Session 的修改结果。宿主机重连时只有在 boot_id 与 bridge_pid 均未变化时，才可用相同 session_id、request_id、method、params 和 idempotency_key 重放原请求对账；Guest 缓存命中时返回原结果，历史筛查命中但缓存已淘汰时返回 OUTCOME_UNKNOWN。若 boot_id 或 bridge_pid 变化，旧请求直接失效，禁止重放。

Host 断线重连后先发送单独一个 LF 建立帧边界，再使用原 session_id 和稳定的 hello request_id 调用 system.hello；这样不会额外占用幂等缓存槽。Bridge 在握手成功后发送 `bridge.ready`。无法可信提取请求 ID 的非法 JSON 或超长帧，在已建立的 Session 中以 `bridge.error` 事件报告。Bridge 的解析上限为 4096 字节、512 个 JSON 节点和 16 层嵌套，串口接收队列上限为 8192 字节。

hello 返回 Guest `boot_id` 和 `bridge_pid`。任一变化都表示旧请求不能重放。内核读 QEMU virt RTC，经 argv 传给专用 Bridge Agent。其他 Agent 的标准输入在 OSCODE 模式读到 EOF，输出被丢弃，避免进入协议。Bridge 会非阻塞回收退出的直属子进程，已终止的 Domain 仍可按 ID 查询并释放。

首次成功的 `agent.bind` 使整个启动中的 Agent 专属于该 AOB Session。其余 Session 只保留握手和工具列表。重连须使用原 Session；绑定不转移给其他 PID。所有 runtime 请求和 bind 都要有幂等键，工具请求在 Guest 中分配内核请求 ID。 `packet_b64` 是标准 Base64 编码的 [RV64 工具请求](../KERNEL_TOOL_RUNTIME.md)，须用数值 Tool ID；可将请求 ID 置零。返回 `reply_b64`，解码后检查内核响应头的 errno 和记录序号。命名方法只接受对应 Tool ID。单帧读取限制为 640 字节，文件分页限两条。恢复密钥工具仅可从 Guest 调用。Bridge 不代理任意 Guest 地址、PID 或宿主 LLM。
