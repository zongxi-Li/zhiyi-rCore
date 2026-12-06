# AgentOS 运行和集成

使用现有 RISC-V 工具链和 QEMU 镜像构建脚本：

```sh
make -C os build
make -C os run-existing
```

在 shell 里运行 `agent_demo monitor`，预期看到 Monitor 发消息、写入巡检记录、追加摘要、收到心跳并回收 Domain。运行 `agent_demo knowledge`，预期看到 Explorer 通过类型、标签和内容前缀找到文件，Worker 读取并计数，Auditor 查询同 Domain 报告并回告 Coordinator。三个 worker 是同 Domain 的独立进程，角色由 Guest 策略分配。查询响应直接写入 Working Context；自动记录与显式摘要同时留在各自路径。两个场景均为确定性策略。

`make -C os run OSCODE=1 SERIAL_PORT=4321` 启动 TCP 串口模式。宿主先完成 AOB hello，再用 `agent.bind` 把当前 Session 绑定给 Bridge Agent。用 `tool.list` 获取描述符，用 `tool.call` 或对应方法提交 TLV。见 [运行合同](bridge/GUEST_BRIDGE_IMPLEMENTATION.md)。此前 AOB 基本方法、帧格式和幂等对账保留。未提供外部 OScode 仓库或模型凭据，未运行真实模型联调。

文件持久性需要使用同一镜像；`make run` 会重新打包，`make run-existing` 使用已有内核和镜像，普通/OSCODE 模式参数需与构建一致。保留初始镜像副本便于独立验收。


## OScode 文件授权演示

在 Guest 对话中发现 Agent 程序，选择 agent_file_worker 并创建 Worker。用 agent.subject 获取进程实例。建立演示文件时先创建空文件，再写入少量文本。用 file.set_attribute 将 kind 设为 report，并将 tags 设为 inspection,daily。kind 使用单个标记，tags 使用逗号分隔的最多四个标记并整体替换原有标签。标记使用 ASCII 字母、数字、点、下划线或连字符，每个最多 24 字节，标签合计最多 64 字节。再用 file.search 组合 kind=report、tag=inspection 和内容前缀关键词，取得命中的文件 ID。发放授权时提供文件 ID、PID、实例和毫秒租期。Guest 将 FILE_READ 授权安装到 Worker 的 CapabilitySpace。Worker 等待心跳发现授权、读取一次并退出。可按 Domain 查询退出状态。用 agent.worker_receipt 读取内核保存的凭证，核对 Worker PID、实例、文件 ID、授权句柄和读取字节数。凭证由内核在文件读取结果成功写回 Worker 后记录，Worker 退出后仍由 Domain 所有者查询。每一代保留最近一次成功的带 Capability 文件读取。以 domain_id、generation 和授权返回值核对，空凭证表示尚无已记录的读取。Bridge 的 context_sequence 可用 context.record 查询工具名和 errno。

已有 Guest 根目录文件通过 fs.list 和 fs.read 浏览。受保护的 Agent 文件由当前绑定 Agent 通过 file.search 查询。每次 Guest 启动只选定一个绑定的 AOB Session。同一 Session 的串口重连可以继续使用；更换宿主进程后应启动新的 Guest。

普通模式可运行以下验收入口。

```sh
python3 os/scripts/agent-phase1-verify.py --mode lease --repeats 3
python3 os/scripts/agent-phase1-verify.py --mode bench --repeats 3
```


## OScode 事件驱动巡检

通过 agent.programs 发现 agent_loop_monitor，并以 monitor 类型创建进程。使用 agent.create 返回的 domain_id 和 generation 查询 agent.loop_trace，event 分别传 file_changed 和 heartbeat。程序 fork 的等待进程属于同一 Domain；trace 同时返回创建主 PID、实际执行 PID、instance 和角色。右侧命令与执行显示等待时长、等待期间的调度计数、唤醒原因、查询命中和带 Agent PID/instance/Domain/generation/sequence/version/errno 的 Context Path 凭证。该 Context 是 Monitor 自己的路径，不是 Bridge 的 context.record 空间。使用 domain.info 按 Domain ID 核对退出状态，证据在 Domain 释放前可回读。
