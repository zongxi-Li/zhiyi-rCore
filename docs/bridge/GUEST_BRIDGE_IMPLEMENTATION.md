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
| agent.create | `path` 为已打包的 Guest ELF 名称。返回 PID；同步解析成功时同时返回 Domain ID 和代次。可选 `agent_type`（默认 0）和 `context_pages`（默认 0，沿用内核默认配额） |
| agent.info | `pid` |
| domain.info | 按 ID 查询时传 `domain_id`，按现有 4002 的自身或直接子进程语义查询时传 `pid` |
| domain.release | `domain_id` |
| capability.call | `operation` 是固定的 4100 ABI 操作枚举，`request` 对应下表 |
| agent.bind | 空对象，返回 `pid`、`domain_id`、`generation` |
| tool.list | `index`；返回 `descriptor_b64` 或 `done` |
| agent.loop.info | bind 返回的三个身份字段 |
| fs.list | offset。分页浏览公开根目录，返回 entries、next_offset 和 has_more |
| fs.read | path、offset、limit。读取公开根目录的 UTF-8 文本 |
| agent.programs | 空对象。返回已打包并通过 ELF 头检查的 Agent 程序 |
| agent.subject | pid。返回可见 Agent 的进程实例和 Domain 代次 |
| file.search | 可选 after、kind、tag、keyword、name。返回最多一个匹配条目和下一页游标 |
| file.create | name。创建空的受保护 Agent 文件 |
| file.read_content | file_id, offset, limit (1-480 bytes). Bound to the active Session and checked by the kernel under the Bridge Agent's identity. Returns content_b64 and Context Path sequence. |
| file.write_text | file_id、content。从偏移零写入最多 255 字节 |
| file.set_attribute | file_id、attribute、value。kind 设类型，tags 整体替换标签。需要绑定 Session 和幂等键，权限由内核文件属性检查决定 |
| file.grant_read | file_id、pid、instance、lease_ms。给 Worker 发放指定文件的 FILE_READ，租期 1–60000 毫秒 |
| context.record | sequence。返回 Bridge 内核工具记录的工具名、工具 ID、时间和 errno |
| agent.worker_receipt | domain_id、generation。返回最近一条带租期授权的 Worker 文件读取凭证，或 receipt=null。仅 Domain 所有者可查 |
| agent.loop_trace | domain_id、generation、event（file_changed 或 heartbeat）。从 read_monitor_trace_context 取得进程归属和上下文凭证。仅 Domain 所有者可查该事件最近一次实际阻塞后的查询证据。没有记录时返回 trace=null |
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

## rCore 终端

知弈侧栏的终端由 Guest 内的 `user_shell` 处理命令。Bridge 为 Shell 子进程接入 Guest 管道，分别转接标准输入、输出和错误。串口上传输的是 AOB 帧，Shell 输出以 Base64 返回。

`terminal.open` 在绑定会话内启动或重新连接同一个终端。 `terminal.exchange` 每次接收最多 32 字节输入，返回实际接收字节数及输出片段。宿主仅继续发送尚未接收的部分。两个方法都使用 AOB 的请求关联与幂等协议。当前终端沿用 Guest Shell 的行编辑，由管道提供输入输出。

## Worker 正文凭证

`agent.worker_receipt` 保留原有元数据响应。`agent.worker_snapshot` 返回专用 `fs_read_snapshot` 读取的文件版本、文件长度及 Base64 正文。该内核工具要求文件 Capability，每次从偏移零读取最多 128 字节。凭证同时关联读取进程实例、文件 ID、句柄和 Worker 的 Context Path 序号。

读取正文凭证需要通过两项检查：调用进程拥有该 Worker Domain，且调用进程本身仍有权限读原文件。自动巡检要求事件版本与 Worker 读取版本一致，正文为一份完整的短 UTF-8 文件。普通 Worker 读取凭证不返回正文。

## 内核实验室

在仓库根目录运行 `sh os/scripts/build-lab.sh`，在 `os/target/oscode-lab` 下生成配套的 os.bin、fs.img 和 SHA256SUMS。只用这一对镜像启动，避免普通回归构建覆盖默认 os.bin。以下命令在本机启动一个独立实例，复用该实例的工作盘。升级后请换一个新的工作盘文件名，旧盘含有旧版用户程序。

```sh
cd os
(cd target/oscode-lab && sha256sum -c SHA256SUMS) || exit 1
test -e target/oscode-lab/live.img || cp target/oscode-lab/fs.img target/oscode-lab/live.img
make run-existing OSCODE=1 SERIAL_PORT=44329 QEMU_FORWARD= KERNEL_BIN=target/oscode-lab/os.bin FS_IMG=target/oscode-lab/live.img
```

Docker 内运行 QEMU 时显式传入 `SERIAL=tcp:0.0.0.0:44329,server=on,wait=off,nodelay=on`，只发布到宿主回环地址 `127.0.0.1:44329:44329`。该串口只支持单个客户端。已连接桌面服务时，通过桌面网关复测，不要另开串口连接。TCP 可达不能证明 AOB 就绪，必须检查 system.hello 的 features 和 agent.bind。

- `lab.sample` 接收空对象。每次读取最新值，不进入修改请求的结果缓存，不保证重复读取一致。需要当前会话已绑定。
- `lab.tune` 要求已绑定、请求幂等键、上次采样的 boot_id、domain_id、generation，另带 weight（1–16）或 heartbeat_ms（0 关闭，10–60000 毫秒开启）中的一项。成功返回同格式读数。身份不匹配报 LAB_STALE。结果未知时先重新采样，避免自动重发修改。
- 4507 仅 OSCODE 模式开放，核对启动时创建的 Bridge 进程实例和域代次。fork 不传递调权资格，exec 清除资格。既有 4506 权限保持不变。权重只影响当前共享调度组，心跳仅针对 Bridge 本身。
- ticks、hz、dispatches、handoffs、weight、fair 取自调度组。members、frames、queries、plans、snapshots 统计当前域。shared、pages、nodes、version、wakeups、wait_ms、heartbeat_ms、grants 是当前进程的数据。grants 计入持有且租约链有效的能力，不代表任意操作都可获授权。frames 仅统计活跃映射的不同 Path 页框，未暴露地址。多个内核调用依次取样，读数不是原子快照。
