# Context Path 验收报告

验收日期为 2026-12-05（Asia/Shanghai）。已拉取远端 `main` 并确认与本地 `main` 的提交差异为 0/0，开发前工作树干净。开发分支为 `feature/context-path-kernel`，起始 HEAD 为 `1af0fd62c014c1280601c6308c47fceab5b7cad6`。第一轮实现已提交并推送到远端功能分支。独立验收以 `ac6d6e18b4024b331f8fab0ddddda10d65acd456` 为审查 HEAD。验收后的主分支 SHA 见本报告所在的 Git 提交和交付记录。

## 已实现

- 内核管理定长节点、队列顺序、固定页配额、FIFO 淘汰、回滚、清空、版本和序号。节点位于用户态只读的 Context Region，PCB 保留 `AgentContextMeta`。回滚和清空保留序号水位，成功 exec 初始化新映像的版本和序号。
- 内核和用户库共享同一个 RV64 ABI 定义。四个系统调用使用 4200–4203，旧编号及 `AgentInfo` v1 的 72 字节布局保留。用户库提供追加、查询、回滚、清空和直接映射读取的顺序遍历。
- 页表地址校验限定在当前进程。系统调用按页校验输入及输出，输出完整范围校验后写回，失败的追加保留原路径和序号。文件读取、pipe 写回也检查目标页权限，文件写入可读取 Context 快照。
- 创建使用零填充页，fork 复制页和 PCB 元数据，exec 成功替换映像，退出回收原页。代码审查核对了中断屏蔽下的 PCB 独占范围、页数和槽计算、序号溢出前检查、失效槽清零及对已有 AgentDomain 和 Capability 的调用路径。

## 独立审查

| 范围 | 结果 |
| --- | --- |
| ABI | 内核和用户库共用定义。ContextNode 为 512 字节、8 字节对齐，所有字段偏移均有编译期断言。每个 4096 字节页恰好容纳 8 个节点。 |
| 环形缓冲区 | 未满时写尾槽，满时覆盖最旧槽并移动 head，count 保持为容量。回滚和清空清零失效槽，保留 next_sequence。实际变更才递增 version，空操作保持版本。 |
| 指针与物理写入 | 调用只取当前 Agent 的 PCB 和页表。参数跨页逐段检查 U/R 或 U/R/W，写回先校验全范围。Context 映射要求 V/U/R 并排除 W/X。内核使用对应的物理页，节点槽对齐且不跨页。 |
| 生命周期与隔离 | fork 复制 MemorySet 的物理页及元数据。成功 exec 重建映射并复位元数据，失败 exec 保留旧映像。退出撤销映射并删除 Agent 元数据。相同虚拟地址在两个 Agent 中解析到各自页表。 |
| I/O 与同步 | sys_write 验证当前描述符可写，再检查范围完全位于自己的 Context Region，复制有界快照后释放 PCB 独占借用，才进入可能阻塞的文件写入。Context 系统调用持有 PCB 独占借用并屏蔽单核中断，页表检查及数据复制不阻塞。用户库按值读取后用版本检查过期快照。 |

- **确认缺陷及修复**。原 GitHub Actions 缺少 Context Path Smoke。本次在既有三项测试后增加该步骤。runner 要求实际的测试标记、返回 Shell 和无 panic 标记，失败返回非零。本轮审查未确认需要修改 Context Path 内核实现的缺陷。
- **潜在风险**。当前同步依赖单核中断屏蔽。SMP 需要独立同步设计。同一 Agent 多线程提交和长时间资源回收未纳入这轮 QEMU 验证。最大 64 KiB 的 sys_write Context 快照在 PCB 独占期间复制，中断延迟未量化。
- **设计取舍**。每次 Context 操作先验证整个受配额限制的区域，确保随后可在一次独占借用内修改节点与元数据。exec 建立新映像并从序号 1 开始。页表只读保护约束用户态，内核写入走已校验的物理页。

## GitHub Actions

`.github/workflows/doc-and-test.yml` 在原生 usertests、Agent Domain Smoke 和 Agent Capability Smoke 后执行 `python3 os/scripts/agent-phase1-verify.py --mode context --repeats 1`，超时限制为 10 分钟。GitHub 托管运行的结果以对应提交的 Actions 页面为准，下方 QEMU 结果来自本地容器。另在容器中用隔离的模拟 make 验证失败传播：已收到 context_smoke 命令且模拟 Shell 返回提示符，但缺少 PASS 标记，runner 返回 1。这项检查测试退出状态传播，未计入 QEMU 结果。

## 已编译

在已有 Docker 容器 `zhiyi-rcore-dev` 内，以 UID/GID 1000、Rust stable 1.100.1、`riscv64gc-unknown-none-elf` 和 QEMU 7.0.0 执行。内核 Release、全部用户程序和 EasyFS 镜像构建成功。

```sh
docker exec --user 1000:1000 --workdir /home/lzx/rCore-Tutorial-v3 \
  -e QEMU_UDP_PORT=16200 -e QEMU_TCP_PORT=16201 zhiyi-rcore-dev \
  python3 os/scripts/agent-phase1-verify.py --mode all --repeats 3
```

验收使用独立转发端口，因为已有 QEMU 实例占用 6200/6201。日志和带源码摘要的结果放在 `os/target/phase3-acceptance/`，分别为 `suite.log`、`smoke.log`、`capability.log`、`context.log` 和 `result.json`。

## 已在 QEMU 验证

2026-12-05 独立验收重新执行上述全量命令。四种模式均返回 passed=true、timeout=false。原生回归由 QEMU 以 0 退出，三个 Smoke 均在各自的第三次 PASS 后返回 Shell，由 runner 正常结束 QEMU。

| 检查 | 实际结果 |
| --- | --- |
| 原生 `usertests` | 34 项正常用例、9 项负向用例符合预期，QEMU 正常退出 |
| Agent / Domain 回归 | `agent_smoke` 连续 3 次 PASS，含 ELF 拒绝与物理页不足、AgentInfo、Domain 退出与释放、fork/exec、保护页和 NX |
| Capability 回归 | `cap_smoke` 连续 3 次 PASS，含委托、撤销、代际隔离和父进程退出清理 |
| 创建与查询 | 每次运行创建两个独立 Domain 的 Agent。核对初始元数据，读取连续 5 个节点，核对查询槽、直接读取的字节、长度、flags、时间戳和保留位 |
| 回滚与清空 | 回滚到第 3 个节点，后续查询返回 `-2`，失效槽清零。再次追加用序号 6。清空后保留序号水位，并覆盖重复回滚、重复清空、空摘要及过期快照 |
| 配额与多次回绕 | 1 页容量 8，每次追加 123 次。16 页容量 128，每次追加 1683 次，两组均完成至少 13 次写槽回绕。检查 FIFO、环满追加失败不淘汰、回绕后回滚及带序号空洞的遍历。17 页请求被拒绝 |
| 用户内存 | 验证空指针、未映射页、非规范地址、地址溢出、只读输出、超长摘要、ABI 版本与保留参数。描述符、摘要、查询写回均成功跨页。跨入保护页的写回失败后，已映射侧保持原值 |
| 普通进程与页权限 | 四个调用对普通进程返回 `-13`。直接写 Context 页触发用户态页故障，`read` 和 `pipe` 拒绝写回 Context。以管道为目标的 `write` 可从 Context 读取字节 |
| 并发 Agent 与 fork | 同时存活的两个 Agent 在相同虚拟地址各自保留不同摘要。fork 子进程继承节点和元数据，清空和追加只改变自己的物理页 |
| exec 与退出 | 失败 exec 保留记录。成功 exec 保留 Agent 类型、配额和 Domain 成员关系，重建空路径，首个序号恢复为 1。父进程回收正常退出的子进程和触发保护故障的子进程，两个 Domain 都成功释放 |
| 新增测试总结果 | `context_smoke` 连续 3 次 PASS |

## 未验证

- 序号达到 `isize::MAX` 或版本达到 `u64::MAX` 的实机错误路径。代码中显式检查了上限，QEMU 测试没有注入极值。
- SMP、同一 Agent 中多个线程同时提交上下文、其他线程阻塞时主线程退出、全局堆耗尽及长期物理页泄漏数据。QEMU 验证覆盖了单核并发进程及重复的创建、fork、exec 和退出。

## 已知问题

- 直接向第一阶段的 Context Region 写入的程序需要改用 `context_push`。旧 Agent Smoke 已迁移到新写入接口。
- Agent 创建与 exec 仍沿用既有 ELF 整体读取及物理帧预检。Context 的四个调用不分配内核堆，普通文件 I/O 中新增的 Context 副本有配额上限且分配失败返回 `-12`。现有通用堆分配和进程资源回收仍有第一阶段报告所列的限制。
- 初次验收因容器中已有 QEMU 占用端口而未启动。更换端口后，早期测试程序使用共享文件同步的版本停在 Shell 启动应用后，未定位该停滞的根因。最终测试由父进程通过 AgentInfo 确认两个 Agent 同时存活且各自持有首条记录。
- 构建仍报告既有的预留状态、未使用导入及 EasyFS 构建工具依赖警告。

## 修改文件清单

| 类别 | 文件 |
| --- | --- |
| 共享 ABI | `abi/context_path.rs` |
| 内核 Context Path | `os/src/context_path.rs`、`os/src/agent.rs`、`os/src/main.rs` |
| 页表及用户内存 | `os/src/mm/memory_set.rs`、`os/src/mm/mod.rs`、`os/src/mm/page_table.rs` |
| 系统调用 | `os/src/syscall/context_path.rs`、`os/src/syscall/mod.rs`、`os/src/syscall/fs.rs` |
| 用户库 | `user/src/agent.rs`、`user/src/syscall.rs`、`user/src/lib.rs` |
| QEMU 及测试程序 | `os/Makefile`、`os/scripts/agent-phase1-verify.py`、`user/src/bin/context_smoke.rs`、`user/src/bin/agent_smoke.rs`、`user/src/bin/agent_worker.rs` |
| 文档 | `docs/AGENT_OS_PHASE1.md`、`docs/CONTEXT_PATH_DESIGN.md`、`docs/CONTEXT_PATH_ACCEPTANCE.md` |
