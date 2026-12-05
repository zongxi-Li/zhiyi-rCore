# 知弈 Agent-OS 第一阶段

Agent 是带有 AgentControlBlock 的 rCore 进程。普通进程没有该元数据。创建 Agent 会分配新的 PID、页表、程序映射、上下文页和主线程，并将其加入调用进程的子进程列表。Agent 使用独立的标准输入输出描述符表。Agent 的正常退出和异常退出都沿用 rCore 的进程回收路径。

> 以下保留第一阶段验收记录。Context Path 阶段改用 R/U 映射，并通过内核系统调用写入节点。当前设计见 [Context Path 设计](CONTEXT_PATH_DESIGN.md)。

## 地址空间和生命周期

按虚拟地址从低到高，布局为 ELF 映射、1 个未映射保护页、Context Region、1 个未映射保护页、用户栈。Context Region 位于 Sv39 的低地址用户区，页表权限为 R/W/U。TrapContext 位于高地址区，只能由内核访问。Context Region 按页分配，默认 8 页，上限 16 页。

Agent 的 fork 保留类型、配额和上下文数据快照，子进程使用独立物理页。Agent 的 exec 保留 PID、类型和配额，重新计算布局并建立清零的上下文页。加载失败会保留原进程映像。退出时回收上下文页。僵尸进程只保留 waitpid 所需状态，AgentInfo 不再返回其上下文地址。

## RV64 系统调用

| 编号 | 调用 | 参数 | 成功返回 |
| --- | --- | --- | --- |
| 4000 | agent_create | 根文件系统中的 NUL 结尾应用名、AgentType、上下文页数 | 子进程 PID |
| 4001 | agent_info | PID、可写 AgentInfo 指针 | 0 |

AgentInfo 的 ABI 版本为 1，采用 C 布局，占 72 字节。版本字段后有 4 个保留字节，内核将其清零。PID 为 0 时查询自己，否则只能查询直接子进程。对其他进程的查询返回 -13，对直接子进程的僵尸查询返回 -2。普通进程没有 Agent 元数据，查询时返回 -22。返回的 Context Region 地址只在目标进程的页表中有意义。

Agent 加载器支持本仓库构建的静态、页对齐 ELF64/RISC-V 可执行文件。映射前校验段范围、入口、权限、页级重叠和地址空间上限。格式错误返回 -8，可用物理页不足时返回 -12。AgentInfo 的输出写入前会校验整个用户缓冲区，非法地址返回 -14。

## 唯一本地开发环境

日常双击 Windows 桌面的 rCore-Tutorial-v3 快捷方式，直接连接现有的 rcore-dev 容器。VS Code 使用容器内的 lzx 用户（UID/GID 1000）编辑和执行命令。源码保存在 WSL Ubuntu 的 /home/lzx/rCore-Tutorial-v3，并挂载到容器的 /workspaces/rCore-Tutorial-v3。正式开发分支为 `main`。第一阶段验收分支 `codex/agent-os-phase1-verify` 保留用于追溯。

Docker Desktop 的 `rcore-dev` 容器将这份源码读写挂载到 `/workspaces/rCore-Tutorial-v3`。编译、运行 QEMU 和执行验收均使用该容器中的 UID/GID 1000、Rust stable 1.100.1、RISC-V 64 裸机目标、QEMU 7.0.0 和 Make 4.2.1。开发容器中的 Cargo 缓存目录为 `/tmp/agent-os-cargo-1000`。

桌面入口会等待 Docker Desktop 就绪、启动原容器并打开源码目录。容器名称固定为 rcore-dev。历史 .devcontainer 构建配方保留用于重建参考，日常使用桌面入口直接附加已有容器。

在 Windows PowerShell 或 WSL 终端中也可进入现有容器。

    docker exec -it --user 1000:1000 --workdir /workspaces/rCore-Tutorial-v3 --env CARGO_HOME=/tmp/agent-os-cargo-1000 rcore-dev bash

## 构建和运行

在上述容器的仓库根目录执行。

    make -C os build
    make -C os run TEST=1
    make -C os run

第二条命令按仓库 CI 的方式运行原有 usertests。第三条命令启动正常的用户 shell，在 QEMU 的提示符下输入 agent_smoke。测试会建立一个用来验证 ELF 拒绝路径的小文件，重建文件系统镜像时会清理该文件。

成功运行会显示子进程 PID 和 Context Region，Worker 日志中的 probe=0x5a，父进程 waitpid 的 exit_code=0，以及 [agent-smoke] PASS。测试还检查 fork 后的页隔离、exec 重新映射、两个保护页、禁止执行、跨页回写和僵尸查询。

Context Path、Agent IPC、Tool Runtime 和 Agent Loop 属于后续阶段。当前内核只提供进程生命周期、元数据和该进程自己的上下文内存。

测试模式只在打包镜像时用 usertests 作为 initproc，保留普通 initproc 二进制。回归清单调用现有的 race_adder_arg。若 exec 失败，测试子进程返回独立的失败状态，避免把加载失败当成应用触发的预期 SIGABRT。

当前验收覆盖 Agent 的单线程进程生命周期。原有 rCore 的多线程主线程退出路径仍涉及就绪队列、定时器和阻塞等待队列的统一取消。其他线程尚在等待时退出进程的回收语义需要专门修复和测试。

2026-12-04 本地验收使用 Rust stable 1.100.1、RISC-V 64 裸机目标和 QEMU 7.0.0。内核、用户程序和镜像构建成功。34 个正常用例及 9 个负向用例全部返回预期状态。随后在同一构建目录切回普通 Shell，连续三次 agent_smoke 通过，initproc 的哈希一致。另行执行 until_timeout infloop 50，确认子进程实际收到 SIGINT 并被回收。

## 2026-12-04 再次验收报告

### A. 本地环境检查

当前源码根目录为 WSL Ubuntu 的 /home/lzx/rCore-Tutorial-v3，挂载到唯一开发容器 rcore-dev 的 /workspaces/rCore-Tutorial-v3。全部构建与 QEMU 验收以 UID/GID 1000 在该容器中执行。使用 Rust/Cargo 1.100.1、riscv64gc-unknown-none-elf、QEMU 7.0.0 和 GNU Make 4.2.1。Cargo 配置指定裸机目标与项目 linker 脚本，CI 使用 make run TEST=1。

本地验证分支为 codex/agent-os-phase1-verify，HEAD 和远程 feature/agent-os-phase1 均为 9b206617df5febc74d4f65cb4696cb670af77761。main 指向 f91ad855a5701782fd2586f120df2ae5acfa41bd。本次复核开始时已有上一轮验收的未提交修复，继续在当前工作区核验和补充测试。修复保留为未提交工作区变更。

### B. 代码审查结果

| 模块 | 已实现与正确性判断 | 修复与影响 |
| --- | --- | --- |
| Agent Process | PCB 内以 Option 保存 AgentControlBlock，普通进程为 None。创建时建立独立 MemorySet、PID、TCB、父子关系和调度登记。fork 复制 Agent 元数据并深拷贝物理页。exec 保留身份与配额，重新分配清零上下文。 | 将加载失败传播为错误码，完善参数栈容量检查和 16 字节栈对齐。退出时撤销数据页映射并清除 Agent 元数据。waitpid 先校验输出缓冲区再移除子进程。 |
| Context Region | 对照原 from_elf、TaskControlBlock::new 和 TaskUserRes::alloc_user_res。上下文起点为最高 ELF 段页对齐末尾加一页，栈起点为上下文末尾再加一页。上下文 R/W/U，X 位清零。TrapContext 在高地址独立分配。 | 修复最高 ELF 段末尾计算，加载前检查 ELF 页级重叠、头表、入口、静态格式、段权限和低半区边界。根据配额检查 Context 和初始栈边界。Agent 创建及 fork 预检物理页余量。 |
| Agent Syscall | 4000/4001 与现有调用编号无冲突。AgentType 和配额受校验。info 仅支持自身及直接子进程，拒绝僵尸。 | 用户地址禁止被截断为有效 Sv39 地址。逐页检查 V/U/R/W，使用受检物理地址复制。输出全范围验证成功后写入，避免失败前部分覆盖。 |
| Userspace ABI | RV64 下两个 AgentInfo 字段顺序、宽度一致，C 布局 72 字节、8 字节对齐。 | 将原填充字节变为显式 reserved=0，内核与用户态均以编译期断言校验所有字段偏移。封装限制路径长度和嵌入 NUL。 |
| 构建与测试入口 | Agent 应用由现有 user Makefile 构建，再经 EasyFS 打包。 | 修复 TEST=1 覆盖 initproc 的问题，测试镜像在打包时选择 usertests。修复引用缺失程序的回归条目，exec 失败返回独立状态。新增自动验收脚本。 |

本次新增修改为内核与用户态 ABI 字段偏移断言、Agent Smoke 的 ELF/系统调用边界测试、os/scripts/agent-phase1-verify.py，以及本文的验收记录。其余修复来自本地上一轮验收，已在本次复核中检查。

### C. 编译结果

内核 release、全部 Userspace、agent_worker、agent_smoke 和 EasyFS 镜像均编译通过。本次通过原仓库中的 make -C os run TEST=1 和 make -C os run 入口完成构建与启动。仍存在未使用导入、预留 Agent Loop 字段和 easy-fs-fuse 依赖的编译警告。

### D. 测试结果

- 已执行且通过。原回归套件完成 34 项正常用例和 9 项负向用例，输出 Usertests passed，QEMU 正常退出。
- 已执行且通过。普通 Shell 中连续运行三次 agent_smoke，每次输出 PASS。Worker PID 为 4，Context 起点为 0x1f000，大小 32768 字节，写入并读取 0x5a，父进程 waitpid 得到退出码 0。
- 已执行且通过。fork 数据继承与物理页隔离、exec 清零重建及失败保留原映像、两侧保护页、上下文 NX、合法跨页 info 输出、非法跨页输出原子拒绝、非规范地址和只读输出拒绝、僵尸查询拒绝。
- 已执行且通过。空路径指针、非规范路径指针、非法类型、缺少终止符、空路径、缺失文件、超过 Context 配额。截断 ELF 头、头项大小错误、头表未对齐、段未对齐、段越过低半区、入口不在可执行文件内容内、文件大小错误、非法权限、段页级重叠均返回 -8。1 GiB 段请求触发物理页预检，返回 -12。
- 已执行但失败后修复。本次新增 ELF 测试夹具首次将魔数字节错误转义为文本，导致用户态断言失败。修复测试夹具后，三次 Smoke 全部通过。失败日志保留在 smoke-fixture-failed.log。
- 尚未执行。多线程 Agent 在其他线程阻塞时退出、长时间资源泄漏压力测试、全局内核堆耗尽压力测试、SMP。
- 无法自动化验证。当前列出的编译与 QEMU 用例均已自动执行。以上未执行场景仍需专项实现和测试。

自动验收在上述容器的仓库根目录执行。

    python3 os/scripts/agent-phase1-verify.py

脚本顺序运行回归套件和三次 Smoke，输出与环境记录保存在 os/target/phase1-acceptance。单独运行 Smoke 可添加 --mode smoke。也可手动执行 make -C os run，然后在 QEMU Shell 输入 agent_smoke。

### E. 当前系统能力与验收边界

当前源码具备可运行的 Agent Process、独立地址空间和 R/W/U、禁止执行的 Context Region。已验证的单线程生命周期可用于继续第一阶段开发。

以下问题仍影响完整安全性验收。

1. rCore 主线程退出会回收其他线程资源，就绪队列和计时器等等待队列缺少统一取消。遗留 TCB 可能再次被唤醒。该问题需要统一退出和阻塞取消语义，属于架构级工作。
2. OSInode::read_all 会先将整个文件读入 Vec。极大 ELF 文件可在格式校验前耗尽内核堆。物理页预检也没有覆盖 PID、TCB 和其他内核堆对象分配失败。当前返回 -12 的映射预检不能证明全局 OOM 安全。
3. 普通进程 exec 仍沿用原 from_elf 的信任式加载。其他原 rCore 系统调用也仍使用未经完整权限校验的用户指针 helper。Agent 新增 syscall 的边界检查已验证，全内核的系统调用安全仍需单独收敛。
4. AgentLoopState 当前用于预留元数据，初始化为 Ready，尚未连接调度状态。Context Path、Tool Runtime、Agent IPC 和 Agent Loop 尚未实现。

完整内存安全与所有进程生命周期的工程验收仍受以上问题限制。本次保持现有架构，对这些问题作出报告。

### F. 下一阶段建议

先收敛进程退出取消和分配失败处理，再实现 Context Path 的记录格式、版本、容量及追加接口。随后实现 Agent IPC 的消息、所有权和取消语义，接入 Tool Runtime 的调用与结果传输，最后实现 Agent Loop 的状态机、重试和终止路径。

### 文件清单

远程第一批提交相对 main 新增或修改了 os/src/agent.rs、os/src/main.rs、os/src/mm/memory_set.rs、os/src/mm/mod.rs、os/src/mm/page_table.rs、os/src/syscall/agent.rs、os/src/syscall/mod.rs、os/src/task/mod.rs、os/src/task/process.rs、user/src/agent.rs、user/src/bin/agent_smoke.rs、user/src/bin/agent_worker.rs、user/src/lib.rs、user/src/syscall.rs。

本地修复另外涉及 easy-fs-fuse/src/main.rs、os/Makefile、os/src/config.rs、os/src/mm/frame_allocator.rs、os/src/syscall/process.rs、user/Makefile、user/src/bin/user_shell.rs、user/src/bin/usertests.rs。新增 docs/AGENT_OS_PHASE1.md 和 os/scripts/agent-phase1-verify.py。
