# AgentOS 运行和集成

使用现有 RISC-V 工具链和 QEMU 镜像构建脚本：

```sh
make -C os build
make -C os run-existing
```

在 shell 里运行 `agent_demo monitor`，预期看到 Monitor 发消息、写入巡检记录、追加摘要、收到心跳并回收 Domain。运行 `agent_demo knowledge`，预期看到 Explorer 通过类型、标签和内容前缀找到文件，Worker 读取并计数，Auditor 查询同 Domain 报告并回告 Coordinator。三个 worker 是同 Domain 的独立进程，角色由 Guest 策略分配。查询响应直接写入 Working Context；自动记录与显式摘要同时留在各自路径。两个场景均为确定性策略。

`make -C os run OSCODE=1 SERIAL_PORT=4321` 启动 TCP 串口模式。宿主先完成 AOB hello，再用 `agent.bind` 把当前 Session 绑定给 Bridge Agent。用 `tool.list` 获取描述符，用 `tool.call` 或对应方法提交 TLV。见 [运行合同](bridge/GUEST_BRIDGE_IMPLEMENTATION.md)。此前 AOB 基本方法、帧格式和幂等对账保留。未提供外部 OScode 仓库或模型凭据，未运行真实模型联调。

文件持久性需要使用同一镜像；`make run` 会重新打包，`make run-existing` 使用已有内核和镜像，普通/OSCODE 模式参数需与构建一致。保留初始镜像副本便于独立验收。
