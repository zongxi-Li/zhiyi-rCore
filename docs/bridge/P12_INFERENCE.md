# P12-1 / P12-2 · Guest 推理通道和单进程检索

在 OScode 聊天框输入 `/agent 查找 scheduler 相关文件`，点一次“允许一次”。观察工具事件里的进程号、上下文序号和文件版本。预期结果为 alpha、beta 两个文件，other 不匹配。文件名没有 scheduler，匹配依据来自 Guest 内的文件内容前缀。

## 启动演示

1. 按 [OScode 构建说明](../../host/oscode/README.md) 准备开发镜像、Python 依赖和网页 dist。使用本次源码构建 Host 和 Guest，旧便携包不含该通道。
2. 在仓库根目录执行 `docker build -t rcore-oscode-guest:p12 -f host/oscode/guest/Dockerfile .`。已有本次构建的 p12 镜像可跳过。
3. 按 README 设置 model.env。服务需支持非流式 Chat Completions 和按指令输出 JSON。在 host/oscode 目录执行以下命令。

```powershell
python host/main.py --guest-image rcore-oscode-guest:p12 --p12-demo --browser
```

启动参数 `--p12-demo` 会在本次新建的临时 Guest 中创建 alpha、beta 和 other，禁止与 --guest-port 合用。关闭工作台后样例随 Guest 回收。省略此参数可以检索当前 AgentFS 内已有的文件。检索不覆盖宿主机或整个 rCore 源码树。

## 独立验收

在 host/oscode 目录运行，均自动启动并回收独立的 QEMU Guest，无需构建网页。

```powershell
python scripts/verify_p12.py
python scripts/verify_p12.py --live
```

默认测试使用脚本模拟模型响应，通过聊天路由、审批、OpenAI SDK 和 AOB 执行检索。覆盖拒绝审批、翻页、精确文件名、空结果、非法动作、过期回复、并发占用、取消和重用。--live 会将样例任务和匹配元数据发给已配置的模型，检查最终命中。默认测试的耗时不能代表真实模型延迟。

## 协议和限制

- AOB 会话绑定后使用 inference.start、poll、reply、cancel，均携带 boot_id。start 接受单行 goal，最多 240 字节，返回 pid 和 instance。后续调用携带 instance，reply 还需匹配当前 step。修改状态的请求使用幂等键。
- Bridge 同时管理一个检索子进程。子进程和 Bridge 共用 Domain，通过 IPC 请求动作。独立 PID 和实例号可用于追踪，未提供独立的权限域。子进程调用 QUERY_FILE，Bridge 回收后返回退出码。
- poll 的 requested 状态带有 observation。第一轮是任务，后续是每页最多一条的文件元数据、游标和上下文序号。模型可选 keyword、name、next、finish。keyword 检索内容前 72 字节，name 精确匹配。最多 8 次决策，最后一次只能结束。跳过未读页时标明结果不完整。
- Host 保存模型密钥，检索通道只向模型提供任务、动作历史和查询元数据。动作集合不含写入或命令执行。审批等待 90 秒，单次模型调用 35 秒，Guest 等待回复 45 秒，审批后总时限 120 秒。
- 当前版本只验证单进程链路。模型在 Host 侧选择动作，Guest 执行查询。双进程分工与交叉验证留待后续实验。
