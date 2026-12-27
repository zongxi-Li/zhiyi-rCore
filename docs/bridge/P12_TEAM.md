# P12 · 在 rCore 中按任务组装智能体

## P12-8 · 让文件告警触发临时团队

在宿主机启动提供单个模型的本地 OpenAI 兼容服务。示例以 8080 为模型端口。在仓库根目录构建 Guest，随后在 host/oscode 启动工作台。已有 patrol 镜像和新 dist 可跳过两条 build 命令。

```bash
docker build -t rcore-oscode-guest:patrol -f host/oscode/guest/Dockerfile .
cd host/oscode
npm run build
python host/main.py --team-demo 8080 --guest-image rcore-oscode-guest:patrol --browser
```

打开“协作”，点击“演示告警触发组队”，或直接发送这一句，审批一次。

> /team-watch-demo 演示 scheduler 告警巡检并保存报告

工作台会在临时 Guest 新建一个 probe-* 样本，宿主按下表写入等长记录。审批列明这些写入。协作面板可切换两支团队，分别打开报告。临时 Guest 停止后样本和报告随之消失。

| 样本版本 | 文件内容 | Guest 行为 |
| --- | --- | --- |
| v2、v3 | scheduler=ready | 记录基线，继续等待 |
| v4 | scheduler=alert | 第一次组队并保存 v4 报告 |
| v5 | scheduler=alert | 已处理该次告警，继续等待 |
| v6 | scheduler=ready | 恢复，允许下一次告警 |
| v7 | scheduler=alert | 第二次组队并保存 v7 报告，结束监听 |

**接入实际文件**时发送 `/team-watch alpha scheduler`。此命令不创建或更新样本。由其他程序或同一个已绑定的 Bridge 客户端更新 alpha。监听期间保持聊天流打开，可用“停止”取消。文件名限制 1–24 字节，字段 1–66 字节，均使用 ASCII 字母、数字、点、下划线或短横线。只解析完整的、最多 72 字节的索引记录，字段词以空白分隔。已处于告警的初始值不触发。未知值不会被当成恢复。

### 谁负责触发

- `patrol.start(boot_id, name, field)` 在 Bridge 所在 Domain 派生独立监听进程。先订阅目标文件再读取基线，通过内核 FILE_CHANGED 事件唤醒，心跳用于限定存活时间。向父进程的管道仅传递版本和状态。Guest 判断状态转换，Bridge 在处理 RPC 帧时消费通知。
- Host 通过 `patrol.poll(boot_id, patrol)` 获取状态。收到 triggered 后请求 `team.start(boot_id, result="report", patrol, version)`。Guest 校验订阅、文件 ID 和当前版本，消费一次告警。检索和复核的模型决策必须与原字段一致。宿主机负责推理，原始记录留在 Guest。检索、复核、汇总、写入沿用下文的四角色流程。复核发现版本过期会终止，已核验的报告记录对应版本。
- 每个 Guest 允许一个监听和一支并发团队。监听最长 120 秒，每次审批最多启动两支团队。首次团队完成后监听进程仍保留，直到到期、取消或第二轮完成。`patrol.cancel(boot_id, patrol)` 发出终止信号，需等 reaped 为真才确认回收。若串口断开，监听仍有期限，回收已退出的子进程需要恢复 Bridge 通信。
- 快速连续写入可能合并为最新版本，管道满时进程退出并使巡检失败。该演示用于观察状态变化，不保证逐条保存高频事件。模型调用、临时团队或通信失败会终止本次巡检。自动样本仅允许在工作台自行启动且启用演示模式的 Guest 中使用。

### 复现验收

在 host/oscode 运行 `python scripts/verify_patrol.py`。默认用模拟模型回复和真实 QEMU，可加 `--local-model-port 8080` 使用宿主本地模型。加 `--check-expiry` 可复现 120 秒到期测试。本机曾断开轮询 121.5 秒，恢复后先收到 expired，下一次轮询确认 reaped。同时保留 `verify_team.py`、`verify_p12.py`，两者都可加 `--image rcore-oscode-guest:patrol`。

2026-12-27 本机 Chrome 连接 Strata 和 QEMU。监听 PID 3 保持不变，团队 4、8 分别回收四个 Domain。打开 run-4.txt 和 run-8.txt，核对文件 ID 4 的 v4、v7，未混入 beta。编号只代表这次运行。可查看[第一轮](../../host/oscode/output/playwright/patrol-1.png)、[第二轮](../../host/oscode/output/playwright/patrol-2.png)和[报告回读](../../host/oscode/output/playwright/patrol-report.png)。之后增加了每次处理 RPC 帧时排空监听管道的逻辑，并在新镜像复跑三组 QEMU 回归。

## 单次组队

使用源码版 OScode 和 `rcore-oscode-guest:team4`。推荐在聊天框输入一条指令，确认一次审批。

> /team-save 检查 scheduler 相关文件中的告警并保存报告

临时 Guest 中的样例包含 alpha、beta、other。预期检索命中 alpha 和 beta，复核得到一份正常、一份告警。工作台显示跨域消息 ID、汇总和报告文件名。通过文件面板打开本次生成的 run-*.txt，核对文件 ID、版本与状态。报告在本次 Guest 内，关掉临时 Guest 后不会保存在宿主机上。

| 提示词 | 目标 | 按需创建的角色 |
| --- | --- | --- |
| `/team 查找 scheduler 相关文件` | files | 检索 |
| `/team 检查 scheduler 相关文件中的告警` | alerts | 检索、复核 |
| `/team 检查 scheduler 相关文件并汇总告警数量` | summary | 检索、复核、汇总 |
| `/team-save 检查 scheduler 相关文件中的告警并保存报告` | report | 检索、复核、汇总、写入 |

前三条保持只读。表中只有 /team-save 的任务审批包含新建报告。聊天入口拒绝普通 /team 的模型输出请求写入。审批是 Host 侧策略，直接使用已绑定的 AOB 接口须信任调用者。

## 启动

按 [OScode 源码构建说明](../../host/oscode/README.md) 准备开发镜像、Python 环境和网页 dist。在仓库根目录执行下列命令。已有新镜像可跳过第一条，验收脚本无需构建网页。

```bash
docker build -t rcore-oscode-guest:team4 -f host/oscode/guest/Dockerfile .
cd host/oscode
python scripts/verify_team.py
python scripts/verify_p12.py --image rcore-oscode-guest:team4
```

### 直接使用宿主机上的本地模型

在 host/oscode 执行以下命令。示例端口 8080 应替换成本地推理服务的实际端口。服务需已启动，提供免密的 /v1/models 和 /v1/chat/completions，且只列出一个模型。

```powershell
python scripts/verify_team.py --local-model-port 8080
python host/main.py --team-demo 8080 --browser
```

该模式只连接 127.0.0.1，不读取 model.env 或现有模型密钥，不经过环境代理。当 /v1/models 返回的 owned_by 为 strata 时，演示模式仅对短 JSON 决策请求设置 enable_thinking=false 和 temperature=0，不修改普通聊天设置。工作台自动创建 team4 Guest 并填入临时样例文件。点击“巡检示例”只填充消息，用户仍需发送和审批。也可传入 `--guest-image rcore-oscode-guest:team-fault` 检查汇总恢复。

“协作”页显示 Host 模型、Guest 工具返回的 PID、实例、Domain、消息编号、重试、退出和回收状态。消息下方的团队按钮可以回看旧任务。按实例区分同一 PID 的多次使用。角色下方为设计的能力范围，未逐项枚举内核当前持有的句柄。只有报告写入完成且连接相同 Guest 时才允许跳转到文件预览。串口或流中断后，未确认的状态会标记为跟踪中断。

Host 仅在开始和轮询结果发生变化时通过 SSE 推送 team 快照，短任务可能跨过中间状态。这些快照不包含源文件正文或候选列表。团队的工具事件数不代表底层系统调用总次数。

### 使用已有配置

实际推理在宿主机配置 model.env 或 OSCODE_MODEL、OSCODE_API_BASE、OSCODE_API_KEY。Windows 默认配置文件为 %LOCALAPPDATA%\rCore OScode\model.env。本机模型可使用其回环 OpenAI 兼容端点。--live 会将样例任务发给配置的服务。

```powershell
python scripts/verify_team.py --live
python host/main.py --guest-image rcore-oscode-guest:team4 --p12-demo --browser
```

--p12-demo 仅允许在新建的临时 Guest 内预置数据。已有便携包、local、p12 和 team 镜像不包含全部新功能。

## 运行路径

1. Host 在审批后调用模型确定目标类型，持有密钥、角色提示词和模型客户端。模型只接收角色指令和本次任务。文件内容、候选文件名、授权句柄与历史会话不附加到模型请求。
2. `team.start(boot_id, result)` 在 Guest 中遍历固定注册表。按输入类型回溯、去重、检测环与角色预算，完成校验后再创建独立 AgentDomain。复核依赖候选文件，汇总依赖候选与复核结果，写入依赖上述三项。注册表支持多输入，运行时仅实现表格中的四种输出，无法下发任意代码或任意工作流。
3. 检索和复核先并发请求模型决策。Host 通过 `team.poll(boot_id, team)` 获取请求，按 `team.reply(boot_id, team, instance, step, action, value)` 路由独立回复。每个模型角色只接受一次决策。team 取本次检索进程的 instance。变更请求使用 AOB 幂等键。
4. Bridge 拥有目录，代查 AgentFS 并逐文件授予复核进程 FILE_READ。复核进程为检索进程授予 IPC_SEND。检索进程直接向复核进程发送文件 ID 和版本。RECEIVE_FROM 在调用者收件箱中按 PID、实例和标签取件，进程通过消息事件阻塞并用心跳检查时限。复核进程读取快照，检查版本与字段。管理器核对双方上报的内核消息 ID。
5. 两个上游退出并释放 Domain 后，按需启动汇总进程。其输入是 Bridge 内存中的消息 ID、文件 ID、版本和复核标记。它不访问源文件或模型。汇总进程在期限内以 -11、-4 或 -2 退出，且任务未取消时，至多重建一次。新实例沿用同一份检查点，复用 PID 不影响身份校验。检查点不跨 Guest 重启。
6. 仅对 report 目标，汇总完成后管理器创建写入进程和独占新文件 run-<十六进制团队号>.txt。写入进程只获得新文件的 FILE_WRITE。Bridge 检查写入字节数、版本和实际回读内容，同名文件冲突直接失败。写入不会自动重试。创建和写入是两次操作，中途取消或断开可能留下空文件或未确认的报告。
7. `team.cancel(boot_id, team)` 或失败触发清理。进程退出清理相关授权，Bridge 在处理串口帧时收割子进程、释放 Domain。Host 断线时尝试取消，串口完全停止后可能要恢复通信才能收割已退出的进程。

## 验收和边界

默认脚本使用模拟模型与真实 QEMU。检查不同团队规模、乱序、回执、错误回复、审批拒绝、只读越权请求、取消、复用、空结果、截断、报告回读及同名文件保护。故障镜像仅用于验收，首次汇总主动返回 -11。预期四角色任务中有五个独立实例记录，仅一个写入进程和一份报告。

仓库根目录执行前两条命令测试依赖图。在 rCore 开发环境执行第三条，随后在 Docker 所在环境构建独立故障镜像并验收。

```bash
rustc --edition 2024 --test user/src/bridge/team_plan.rs -o /tmp/check_team_plan
/tmp/check_team_plan
bash host/oscode/scripts/build-team-fault.sh
docker build --pull=false -t rcore-oscode-guest:team-fault os/target/team-fault/image
python host/oscode/scripts/verify_team.py --image rcore-oscode-guest:team-fault --expect-retry
```

每个 Guest 同时一支团队。任务最多 240 字节。关键词及字段要在任务中出现，支持 1–72 个 ASCII 字母、数字、点、下划线或短横线。匹配文件内容的前 72 字节，最多检查四个候选。更多命中会标记部分结果。复核识别空白分隔的精确字段值，如 scheduler=alert 和 scheduler=ready。文件超过 128 字节或字段无法识别时计为无法判定。单次模型调用限 35 秒，审批 90 秒，确定目标后 Host 团队阶段 48 秒，Guest 50 秒，授权租约 60 秒。

## 2026-12-27 本机验收

Windows 宿主机运行 Strata 和 qwen4-35b-a3b-ud-iq3_xxs，QEMU 运行 team4。直接调用聊天路由的真实模型回归完成 files、alerts、summary、report 四种任务。Chrome 中通过示例按钮填入任务、发送、审批、查看协作并打开报告，文件面板读到 alpha v2 ready、beta v2 alert。故障镜像在浏览器中显示汇总实例 5 退出，实例 6 接手，回收 5 个 Domain，生成一份报告。模型服务本次只处理一个推理序列，多个角色可以并发发出请求，服务端排队执行。

以上为固定样例的功能验收，未测量模型在任意提示词下的准确率。浏览器覆盖 Web 工作台，未单独验收 Electron 安装包。
