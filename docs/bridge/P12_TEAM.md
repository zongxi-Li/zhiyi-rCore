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

## P14-14 至 P14-17 组合任务

`team.registry` 中的 `triage.mission_v1=true` 表示支持组合任务。主机在审批范围内发送 `triage,count,save` 或 `triage,count,verify,save`。后者要求强制核验。旧的单独 `triage` 仍然只读。Guest 检查完整依赖和已安装程序，拒绝省略汇总、混入自选实现或改变授权范围的计划。

1. 检索和复核产生本批记录。分诊程序只接收关联编号和分类标记，模式 4 为按需，5 为强制。分诊通过 `ASSIST` 请求独立计数，等待团队管理进程对同一请求的 `RESOLUTION`。按需且队列为空时跳过核验。强制模式和队列非空时均需取得授权，否则停止。协商范围仅限独立计数。
2. 管理进程按预算追加核验节点，保留已完成的工作。5 个实例可完成无需核验的路径，6 个可完成双路核验，默认 7 个允许汇总因指定异常退出时由 `ext_tally` 接替一次。失败实例也占用预算。独立计数由 `team_counter` 完成。写入进程不重试。
3. Guest 复算分类、优先级和统计结果，拒绝核验不一致时写入。报告以文件编号标记 `investigate` 和 `check-source`。主机核对启动标识、回执、释放状态及报告正文。
4. `delegation` 含 `request`、`sender`（分诊实例号）和 `decision`（accepted、skipped、denied）。仅组合任务使用紧凑成员数组，依次为 role、program、registered、pid、instance、domain_id、generation、requested、released、exit_code。关联节点使用实例号，PID 可被重用。

构建入口为 `host/oscode/scripts/build-p14.sh`。标准镜像为 `rcore-oscode-guest:p1417`。仅在隔离测试中使用 -fault、-disagree、-minimal、-readonly、-mismatch 变体。在宿主仓库设置 `ZHIYI_P1417_QEMU_TEST=1` 后执行 `python -m pytest apps/agent/tests/test_chat_guest_team.py -k "mission or delegation"`。对照实验与人工验收见宿主仓库 `docs/开发记录/rCore-P14-17-验收.md`。

## P14-13 只读分诊契约

在 `user/team-providers.txt` 中登记 `triage_v1 ext_triage`。每份清单允许最多一个分诊程序、八个 flags_v1 程序，程序名不得跨契约重复。未登记时仍可构建。Bridge 仅在程序和前置程序均可用时，在 `team.registry` v2 顶层返回可选的 `triage_v1` 程序名。原 agents 和 extensions.flags_v1 保留，宿主将该字段解析为独立的 triage 能力。新增其他类型仍要实现各自的协议、权限及结果校验。

用 `team.admit` 传入 `needs=triage`、`budget=3`、`prefer=0`，启动时带 `expected=standard`。依赖为 find → check → triage。检索和复核完成且域已释放后，DAG 放行分诊程序。该程序使用 Coordinator 类型、一个域、四个上下文页，不申请文件能力。禁止混合 save、verify、graph、adaptive 或条件写入。

DECISION 载荷为字节 3、8 字节原关联编号和至多 4 个分类标记。PRIORITIES 回执带同一编号和零基索引序列。必须完整列出所有 ! 再列出所有 ?，各组保持原顺序，排除 +。Guest 在正常退出后检查回执，完成时返回 `files` 与 `queue`，宿主再次检查后才展示。空队列合法。分诊不是持续监听，不覆盖下一批候选。

运行 `host/oscode/scripts/build-p14.sh` 并按输出构建 p1417 系列镜像。minimal 在磁盘上省略全部 ext_ 程序，readonly 仅移除写入程序。同时设置 `ZHIYI_P1413_QEMU_TEST=1` 和 `ZHIYI_P1417_QEMU_TEST=1` 后执行 `pytest apps/agent/tests/test_chat_guest_team.py -k triage`。

## P14-12 汇总扩展注册与发现

1. 在 `user/src/bin/` 新建 `ext_<id>.rs`，参考 `ext_tally.rs` 使用 `team_worker::serve` 和 Coordinator 类型。ID 以小写字母开头，后续允许小写字母、数字和下划线，总长 1 至 12。
2. 在 `user/team-providers.txt` 登记一行 `flags_v1 ext_<id>`。构建脚本检查契约、重名、源码和最多 8 项的限制。修改受信清单后重新构建 Bridge 和用户盘。新增同契约程序无需修改宿主、前端或 Bridge 调度逻辑。
3. 运行 `bash host/oscode/scripts/build-p14.sh` 并执行输出的镜像构建命令。普通镜像 `p1412` 含 ext_tally，`p1412-minimal` 仅从磁盘清单移除该程序。设置宿主 `ZHIYI_P1412_QEMU_TEST=1` 后运行 `pytest apps/agent/tests/test_chat_guest_team.py -k extension`。

`team.registry` v2 在 agents 之外返回 `extensions.flags_v1` 程序名数组。每次查询按受信清单检查实际安装的 RISC-V ELF。该检查不验证签名。扩展共享汇总角色、上下文页和权限上限。宿主在准入和启动时传入 `provider=tally` 等短标识，Guest 校验已安装状态和汇总节点，准入回执返回完整程序名。启动后仍按实例检查程序名和类型。未传 provider 时按原协议执行。

`flags_v1` 接收 DECISION，载荷为标记字节 2、8 字节关联编号和最多 4 字节分类标记（!、+、?）。返回 TOTALS，载荷为原编号和按上述顺序排列的三个单字节计数。写入需通过原有数量、关联编号、回收和双路一致性检查。扩展不获得文件标识或快照。依赖图和准入继续以基础 count 能力为单位。

## P14-11 有界二次决策

`team.start` 传入 `adaptive=2` 时，`replan.round` 从 1 开始。`team.replan` 除原有的 boot_id、team、message_id、choice 外必须带当前 round。未暂停、轮次不符、重复回复或超时均拒绝。旧单轮协议 `adaptive=1` 保持原字段。

第一轮选择 count，且预算扣除必要写入后仍能核验时，Guest 等待汇总回执、正常退出和域释放。校验告警计数后重新采样空闲域，进入第二个 checkpoint。第二轮 count 复用汇总，verify 通过已安装的计数程序和输入契约扩展 DAG，保留已批准依赖并增加写入屏障。计数只消费原复核标记。首轮 verify、预算不足或故障接替不会开启第二轮。检查点共享原截止时间和实例上限。

镜像为 `p1411` 及对应的四种测试变体。宿主测试开关为 `ZHIYI_P1411_QEMU_TEST=1`，运行 `test_chat_guest_team.py -k two_rounds`。

## P14-10 按依赖图调度汇总、核验和写入

宿主机按注册顺序编码节点，Guest 按依赖关系选择可运行节点。以 `needs=verify,save` 为例，节点依次为检索、分类、汇总、独立计数和写入。图 `0,1,8,2,4` 要求先独立计数再汇总，写入通过汇总间接等待计数。图 `0,1,8,4,12` 让汇总和计数互相等待，准入时返回 `TEAM_GRAPH`。为兼容原协议，`team.graph` 的 `serial_edge` 表示两路间存在串行依赖，宿主机从校验后的图读取方向。

检索与分类仍配对启动，通过 IPC 传递结果。后续阶段由 `Dag::ready` 根据已完成节点、运行中节点和空闲名额选择任务。汇总和计数各自处理分类结果，串行只约束启动顺序。双路结果一致且写入依赖满足后才能启动报告程序。显式依赖图和自适应重规划分开使用。

本阶段使用 `p1410` 镜像和 `-fault`、`-disagree`、`-readonly`、`-mismatch` 四种测试变体。可用提示词“演示：按依赖图统计 atlas 项目任务清单，先独立计数再汇总，交叉核验并保存报告”，检查计划、实例顺序、报告回读和域释放记录。

## P14-9 独立用户态程序与注册

`team.registry` v2 为每个角色返回 program。Bridge 从受信的 AgentSpec 映射中选择程序，检查根文件系统中的 ELF 头及 RISC-V 架构，组装和启动时再次检查。模型没有指定可执行文件的参数。该检查不验证文件签名。运行时可发现已安装且符合内置能力契约的程序，不提供上传接口。

每个程序只链接自己的处理函数。公共入口位于 `user/src/team_worker.rs`。新角色需在 `user/src/bin/` 提供程序，用 `serve(env!("CARGO_BIN_NAME"), AgentType::Worker, handle)` 或对应类型调用公共入口，处理函数接收所有者 Peer、决策载荷和截止时间。还需登记 AgentSpec、数据依赖、输出处理和宿主验证契约。程序不从模型参数取得路径、权限掩码或进程标识。

启动后公共入口检查自身类型，取得所有者端点并发送 REQUEST。载荷依次为 8 字节小端返回句柄、1 字节 AgentType 和程序名的原始字节。Bridge 按实例匹配来源，核对程序名和类型后才设置返回句柄并发送任务。成员回执 program 表示期望程序，registered 表示该实例已完成握手。汇总和独立计数共用 Coordinator 类型，但只接受各自的数据包。

运行 `host/oscode/scripts/build-p14.sh` 后执行打印的五条构建命令。p149 为常规模式，fault 与 disagree 验证故障处理。readonly 直接从磁盘清单中移除 team_writer。mismatch 将 team_counter 的镜像内容改为 team_summary，在同类型握手时必须拒绝并回收。历史章节中的标签对应当时版本。

## P14-8 项目清单分类

`team.checklist` 是有副作用且需绑定的启动方法。复用带预算的 `team.start` 参数，要求计划包含汇总，min_alerts 必须为 0，禁止 adaptive。准入和图校验沿用 team.admit 和 team.graph。旧 Guest 缺少接口时，宿主在写入演示样本前拒绝。该方法激活同一组进程的另一套分类规则，无需增加文件授权。

检索向分类角色传递 ID 和版本。Bridge 在审核角色的 IPC 决策包中，于检索身份之后、关键词之前插入一个 NUL 标记，外部传入的关键词不允许包含该标记。完整 UTF-8 快照按行识别 Markdown 勾选项。未勾选优先，全部已勾选其次，无有效项或截断时未知。沿用三态计数协议和双路一致性检查。

团队回执携带 `profile=checklist`，文件状态和 summary 使用 pending、done、unknown。为保持检查点兼容，revision.alerts 在该模式下表示仍有待办的文件数。报告头为 rCore checklist，project 为检索词。分类统计以文件为单位，报告不包含任务正文。p148、p148-fault、p148-disagree、p148-readonly 由 build-p14.sh 构建。

## P14-7 能力依赖图

`team.graph` 接受 `team.admit` 的参数和一个 `graph` 字符串，要求 `prefer=0`。返回普通准入回执及校验过的 `graph`、`serial_edge`。宿主机比对回执，再以相同的需求、预算、依赖图及预期准入模式调用 `team.start`。包含汇总时必须带 `min_alerts`（无条件时为 0），不能同时使用 adaptive。预览不会预留域，启动时重新验证。

每个十进制数对应展开需求后注册表顺序中的一个节点，以逗号分隔。第 j 位为 1 表示直接依赖从 0 开始的第 j 个节点。索引按本次实际计划计算，省略 verify 时 save 可能是第 4 个节点。从 P14-10 起允许引用后面的节点。解析器拒绝越界、自依赖和环，计算传递闭包并检查每项注册输入都可达。双路核验时报告还必须依赖独立计数。失败返回 TEAM_GRAPH。

| needs | graph | 行为 |
| --- | --- | --- |
| verify,save | `0,1,2,2,12` | count 和 verify 均依赖 check，写入等待两路 |
| verify,save | `0,1,2,4,8` | verify 等待 count，写入通过 verify 传递依赖 count |
| verify,save | `0,1,2,2,4` | 拒绝，写入没有等待 verify |

图表达执行前置条件，并不授予直接 IPC 或文件权限。实际进程仍由现有团队状态机创建。检索到复核使用 IPC，串行的独立计数仍从原复核标记计算。执行方式由图及运行时域数共同决定。旧请求省略 graph 保留原有路径。构建脚本现在生成 p147 及其三种测试变体。

## P14-6 能力注册与发现

`team.registry` 是只读查询，仅接受 `boot_id`，无需占用独占绑定。它从用于实际组装的 `REGISTRY` 生成版本 1 的 `agents` 数组，不包含 PID、文件、句柄或授权令牌。每个条目公布能力、角色、数据输入、输出类型、模型动作、文件权限以及创建成本。输入使用上游 capability 名称。独立计数消费复核标记，双路模式另需汇总作为比较对象。

| 能力 | 角色 | 输入 | 输出 | 文件访问 |
| --- | --- | --- | --- | --- |
| find | search | keyword | files | 索引查询 |
| check | audit | find、field | alerts | 受授权的快照 |
| count | summary | find、check | summary | 无 |
| verify | counter | check | counter | 无 |
| save | writer | find、check、count | report | 写入由 Bridge 新建的报告 |

每次创建占用一个域，请求 4 个上下文页。累计实例上限与注册项数量分离。声明的权限描述角色的文件操作范围，不授予任何新权限。Host 需校验启动标识和各项契约，不能把目录中的未知字符串直接当作模型指令或可执行程序。

运行 `host/oscode/scripts/build-p14.sh`，按输出构建 p146、p146-fault、p146-disagree、p146-readonly。最后一种通过 team-readonly-test 排除 WRITER，`team.start` 请求 save 返回 TEAM_UNAVAILABLE。该镜像用于对照测试，不代表全局文件系统只读。能力表是构建时注册的，进程运行期间不接受注册 RPC。

## P14-5 由宿主模型选择后续统计能力

只有用户允许自主重规划时，Host 才在带预算及 `min_alerts` 的 `team.start` 中传 `adaptive=1`。准入仍按初始能力集合进行。初始集合须包含汇总或依赖汇总的报告，不能指定 `verify`。固定交叉核验继续使用 P14-4，不能通过重规划省略。

| 阶段 | Guest 回执或操作 |
| --- | --- |
| 复核进程退出 | 释放检索和复核域，冻结复核标记，按已批准门槛保留或移除写入 |
| `revision.phase=checkpoint` | 返回 `replan`，包含 `choice=pending`、`matches`、`unknown`、`can_verify` 和此时空闲域数量 `free` |
| 宿主模型选择 | Host 用 `team.replan` 提交 `boot_id`、`team`、`message_id` 和 `choice`。只接受 `count` 或 `verify` |
| 确认后 | `replan.choice` 记录接受的能力。Bridge 重采样空闲域，`revision` 记录实际执行方式。统计分歧或必需角色失败时不得启动写入 |

`can_verify` 的计算需在已创建实例之外预留汇总、独立计数和仍需执行的写入角色。没有额外名额时 Host 直接提交 `count`，不进行模型调用。此时强行选择 `verify` 会返回 TEAM_BUDGET。选择双路后关闭汇总故障接替，不能以接替代替核验。单路沿用原故障接替规则。

`team.replan` 与 `team.resume` 不能混用。每个检查点只能成功确认一次，拒绝额外字段、过期或错误的身份、错误 IPC 消息编号和未开放的能力。没有新的任意程序入口。模型异常时 Host 执行 `team.cancel` 并等待回收。检查点不会延长团队期限。

使用 `host/oscode/scripts/build-p14.sh` 输出的 p145、p145-fault、p145-disagree 三个镜像测试。桌面仓库的 `test_replan_rpc_budget_and_one_shot_binding` 直接验证 Guest 拒绝越权与重放，正常确认后检查实际成员、核验和报告。

## P14-4 复核后的执行调整

调用方可在带预算的 `team.start` 中附加整数 `min_alerts`，前提是计划包含汇总。省略此字段时保留自动推进的旧行为。传 0 表示只启用复核检查点和空闲域重采样。传 1 到 4 要求计划包含写入角色，门槛只用于本批最多 4 份匹配文件。准入时按完整计划检查预算，不能预先假定会省下一次写入。

1. 检索和复核均成功退出并释放域后，`team.poll` 保持 running，返回 `revision.phase=checkpoint`。Guest 根据复核标记固定 `alerts`、`min_alerts` 和 `skip_writer`。未达到门槛时移除写入角色。单路汇总可在总预算允许时使用空出的名额完成一次故障接替。此时 `free=0` 是占位值。
2. Host 校验并回传 `team.resume`，仅传 `boot_id`、`team` 和本次检索到复核的 IPC `message_id`。该调用有副作用。过期、重复、错配或取消后的确认会被拒绝，Host 无法指定计数、可用资源或后续成员。
3. Bridge 重新读取域表并返回 `revision.free`。没有空闲域时进入 waiting，后续推进时重新采样，`waited` 保留等待事实。单路为 single。双路在一个空闲域时为 serial，先保留汇总结果并释放该域，再创建独立计数。两个及以上空闲域为 parallel。模式确定后不再切换，空闲数为决策时快照。沿用团队原有期限，不因等待或确认延长。
4. 双路必须各自成功退出且三项统计一致，最终告警数量还必须与复核检查点相同。分歧返回内核错误 -74。达到门槛也要等校验通过后才可写入，写入失败不重放。未达到门槛时返回 summary，不创建报告。

使用 `host/oscode/scripts/build-p14.sh` 构建并执行其打印的镜像命令。当前常规镜像为 `rcore-oscode-guest:p147`。桌面仓库的 `test_resume_under_real_domain_pressure` 仅在一次性 QEMU 中占满剩余域并释放一个，覆盖等待、串行核验以及错误 IPC 编号和重复确认。故障镜像仅用于测试。

## P14-3 资源准入

在已经绑定的同一会话中发送 `team.admit`，参数为 `boot_id`、`needs`、`budget` 和 `prefer`。例如 `needs="count,verify,save"`、`budget=4`、`prefer=1` 允许在创建任何成员前省略可选的独立计数。把相同参数和 `expected`（准入回执里的 `mode`）交给 `team.start`。模式变化、域不足或预算不足都会阻止启动。预规划不会持有资源。未指定预算的旧 `team.plan` 和 `team.start` 仍支持原协议。

- `budget` 是累计创建的成员实例上限，1 到 5，含接替实例。需要保存报告时必须为写入角色保留一个名额。无名额时关闭汇总重试。
- `prefer` 仅在请求 verify 时可以为 1，允许省略独立计数，但必须保留汇总。默认严格核验时发送 0。
- `mode` 可能为 standard、cross、reduced、blocked_budget 或 blocked_domains。后两者不返回可执行角色，planned 为 0。任务执行期间出现统计分歧仍应终止。
- `capacity` 和 `free` 由 Bridge 使用只读 LAB_SAMPLE 扩展采集。输出长度 16 字节、权重为 0，返回两个 u64（域表上限、已占用数），沿用调用者、执行域和代次校验。原有两种输出长度不变。终止但未释放的域仍占用槽位。
- `peak` 是各阶段的并发上限。只检索需要一个域，其他组合至多两个。创建时内核再次执行真实的域上限检查。当前实现没有预留域，也不对后续内存或调度延迟作承诺。

在隔离镜像中创建 62 个短命进程并暂缓释放其域，观察空闲域从 63 降至 1。此时再次启动之前通过的计划应报 TEAM_CAPACITY。释放其中一个域后，预规划应恢复为 cross。此用例在桌面仓库 `apps/agent/tests/test_chat_guest_team.py`，不要在常驻磁盘上运行。

## P14-2 能力选型和双路统计

宿主机通过已绑定的 Bridge 会话调用 `team.plan`，传入当前 `boot_id` 和逗号分隔的 `needs`。例如 `count,verify,save` 解析为 `search, audit, summary, counter, writer`，此时 `fallback` 为 null。此调用不创建团队或写文件。独立探针应使用独立 Guest，避免占用桌面 Agent 的会话绑定。宿主机对照审批范围后，把同一组需求交给 `team.start`。Guest 重新解析需求，不接受模型指定的 PID、程序名或权限。原有 `result` 协议和巡检绑定继续可用，不可与 `needs` 混传。

| 能力 | 对应工作 |
| --- | --- |
| find | 按字段检索 |
| check | 复核快照，依赖检索 |
| count | 汇总带版本的复核结果 |
| verify | 汇总和独立计数共同核验，缺一路直接失败 |
| save | 汇总后新建报告；同时请求 verify 时须先通过双路核验 |

汇总和独立计数通过两个独立的 Coordinator 实例执行。派发时前者接收版本化记录，后者仅接收关联消息号和状态标记。两者使用同一批审计结果，验证范围限于统计过程。Bridge 检查消息关联、记录数及三类统计值，分类分歧返回 errno -74 且阻止写入。成功回执包含 `verified: true`。未要求 verify 的能力任务遇到汇总进程退出码 -11、-4 或 -2 时，可由 counter 接替一次，`retried` 指向失败实例。检索、复核和写入不会因汇总重试而重新执行。

在开发容器中执行 `host/oscode/scripts/build-p14.sh`。在宿主机仓库根目录执行脚本输出的 Docker 构建命令，在 `rcore-oscode-guest:live-v1` 的 QEMU 环境中使用同时构建的内核和磁盘。正常镜像为 `rcore-oscode-guest:p143`。故障测试专用的 `p143-fault` 使首次汇总退出，`p143-disagree` 把一条正常记录错误归入告警，保留总数。测试时使用新的独立工作盘，旧挂载卷会遮蔽镜像内更新的 /guest/fs.img。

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
