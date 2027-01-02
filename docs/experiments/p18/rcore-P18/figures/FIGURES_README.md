# P18 结果图（13 张，nature-figure / Python 后端）

本目录为 P18 多基线实验与历史机制补充结果图。所有数值均从 `output/rcore-P18` 归档表读取，未引入模拟或手工编造的数值。统一成图规范：双栏宽 **183 mm**、Arial、矢量 PDF + 可编辑 SVG（`svg.fonttype=none` / `pdf.fonttype=42`）+ 600 dpi PNG/TIFF；图内英文标签，中文图注见下。Fig5–Fig12 为历史 P11/P15 证据图；Fig13 为 E10（Ours + Host-Linux B0 + 用户态 B1）综合图。

## 图件与图注

### P18 Fig1 `P18_Fig1_dispatch_execution_effects`（183 × 88 mm）
- 数据：`../E06/summary.csv`、`../E06/samples.csv`；派生表 `source_data/F1_paired_effects.csv`、`source_data/F1_paired_block_deltas.csv`。
- 面板 a：Guest 本地执行相对宿主基线的整图耗时配对差（`b2 − host`、`b2 − pack`）；面板 b：剩余机制对比（`pack − host`、`k − b2`、`inline − b2`）。
- 符号：背景小点为逐 block 配对差原始值（每对比×图 n = 30，确定性纵向抖动，alpha 透明）；大号标记 + 横线为配对差中位数及配对块 bootstrap 95% 区间（10,000 次，seed 20270102）；虚线为 0；负值表示减号左侧模式更快。面板 a 右侧数值列给出各对比中位数（ms）。
- 建议图注：**P18 Fig1｜把任务图执行留在 Guest 本地显著降低编排耗时，内核辅助等待未显示额外收益。** a，五类静态图上 `b2`（Guest 用户态本地推进）相对 `host`（宿主逐批往返）和 `pack`（宿主一次下发计划）的整图耗时配对差（ms）；b，`pack − host`、`k − b2`（内核集合等待减用户态等待）与 `inline − b2`（Guest 本地计划校验）的配对差。背景小点为逐 block 配对差（n = 30 个独立配对 block/对比/图）；大标记为中位数，横线为配对块 bootstrap 95% 区间（10,000 次，seed 20270102，未做多重比较校正）；虚线为 0，负值表示前者更快（b2 / inline）。

### P18 Fig2 `P18_Fig2_absolute_elapsed_by_mode`（183 × 84 mm）
- 数据：`../E06/samples.csv`；派生表 `source_data/F2_median_elapsed_by_mode.csv`。
- 编码：y 轴为五类图；x 轴为整图耗时中位数（ms）；六种模式分别以不同颜色/形状标记（serial、host、pack、b2、k、inline）；每个点为 30 个 block 的中位数（无误差线，区间见 `E06/summary.csv`）。
- 建议图注：**P18 Fig2｜不同执行模式下的整图耗时中位数。** 六种模式在五类静态图上的整图耗时中位数（每点 30 个独立 block）：`serial`（B0 逐个派发）、`host`（B1 宿主逐批往返）、`pack`（B2 宿主一次计划）、`b2`（B3 Guest 本地推进）、`k`（Ours 内核集合等待）、`inline`（Guest 本地计划校验）。host/pack 位于高耗时区，serial/b2/k/inline 聚集在低耗时区；配对差与 95% 区间见图 1 与 `E06/summary.csv`。

### P18 Fig3 `P18_Fig3_e12_five_arm_comparison`（183 × 88 mm）
- 数据：`../E12/summary.csv`、`../E12/samples.csv`；派生表 `source_data/F3_e12_summary_with_wilson.csv`、`source_data/F3_e12_attempts.csv`。
- 面板 a：任务成功率（%，Wilson 95% 区间），柱上标注 成功数/尝试数；面板 b：端到端耗时（ms）逐次尝试散点（每臂 n = 30）与大号中位数标记；面板 c：单位成功任务成本（x = 所有尝试总耗时/成功任务数；y = 所有尝试总 Token/成功任务数）。
- 建议图注：**P18 Fig3｜真实 DeepSeek Flash 下五种方案的准确率、耗时与成功任务成本。** a，任务成功率（成功数/30，括号外为 Wilson 95% 区间）；b，每次尝试的端到端耗时（每臂 30 次，6 种告警输入 ×5 个 block；点为单次尝试，大标记为中位数）；c，单位成功任务成本（总耗时或总 Token 除以成功数；失败尝试的耗时与 Token 保留在分子中）。`single`（B0）、`fixed`（B1 固定团队）、`python_dag`（B2 自研 Python DAG）、`langgraph`（B3 LangGraph 0.6.11）、`dynamic`（Ours 动态团队）。`single`/`python_dag`/`langgraph` 共用同一分类 Prompt/模型/一次调用预算；`fixed`/`dynamic` 使用 Guest 内核算子路径。计时从输入准备完成到报告回读，包含真实网络请求，不含 Guest 启动与建数。

### P18 Fig4 `P18_Fig4_bridge_rtt_sensitivity`（183 × 82 mm）
- 数据：`../E06/rtt_summary.csv`；派生表 `source_data/F4_rtt_paired_deltas.csv`。
- 编码：探索性 RTT 敏感性（10 个 block，仅 strict 图）；x 轴为注入的 Bridge 附加 RTT（0/1/5/10/20/50 ms，按类别等距排布）；a 为相对 0 ms 的 Guest 内部计时配对差；b 为相对 0 ms 的宿主墙钟配对差；三条线为 host / pack / inline；点为配对差中位数，误差线为 bootstrap 95% 区间。
- 建议图注：**P18 Fig4｜Bridge 附加 RTT 对三种执行位置的影响（探索性）。** 仅在 strict 图上、10 个 block 的敏感性实验（与 30 块核心批分开统计）。人工延迟在宿主每次向 Guest 写入命令或 `NEXT` 响应前注入 `rtt_ms`。a，Guest 时钟测得的整图耗时相对 0 ms 的配对差（ms）；b，宿主墙钟耗时相对 0 ms 的配对差（ms，含注入延迟与 3 ms/字节命令节流）。`host` 与 `pack` 随 RTT 增长，`inline` 基本不受影响；本图样本量仅 10 块，不能替代 30 块正式主批。

### P18 Fig5 `P18_Fig5_historical_E1_domain_scheduling`（183 × 88 mm）
- 数据：`../E01/summary.csv`；派生表 `source_data/F5_e1_b_sweep.csv`、`source_data/F5_e1_redistribution_b64.csv`。
- 面板 a：Jain 公平指数随域 B 任务组规模 B（1/4/8/16/32/64）的变化（Burn / Yield 两类负载，任务调度 vs 域公平调度，每点为 10 个配对 block 中位数）；面板 b：域 B CPU 份额（%），虚线为三类执行域均分参考线 33.3%；面板 c：B = 64 时各域 CPU 份额的配对变化（域公平 − 任务调度，百分点；Burn/Yield × Domain A / Domain B / Ordinary；误差线为 95% 配对块 bootstrap 区间）。
- 关键值（中位数）：Burn B64 Jain 0.350 → 0.998，B 域份额 97.6% → 34.0%，A 域 1.6% → 32.7%，Ordinary 0.6% → 33.4%；Yield B64 Jain 0.375 → 1.000，B 域份额 94.1% → 33.3%，A 域 1.5% → 33.3%，Ordinary 4.4% → 33.3%。
- 建议图注：**P18 Fig5｜域公平调度在三类执行域间恢复 CPU 份额公平（历史证据，P11，10 块）。** a，Burn 与 Yield 负载下 Jain 公平指数随 B 组规模的变化；任务调度（灰色空心标记/虚线）在 B 增大时向域 B 倾斜，域公平调度（蓝色标记/实线）在各规模下均 ≥ 0.996。b，域 B 的 CPU 份额；域公平调度将其压到约 1/3 均分线。c，B = 64 时各域份额的配对变化（百分点）。每配置 n = 10 个配对 block，误差线为配对块 bootstrap 95% 区间（10,000 次，seed 20270102）；历史 10 块仅作历史/回归证据，缺 B1 静态权重基线与 30 块新批，状态 PARTIAL。

### P18 Fig6 `P18_Fig6_historical_E2_copy_on_write`（183 × 88 mm）
- 数据：`../E02/summary.csv`；派生表 `source_data/F6_e2_copy_volume_summary.csv`（30 个配置完整表）、`source_data/F6_e2_example_P8_B4.csv`。
- 面板 a：P = 8、B = 4 时每分支写入帧数随修改页数 d（0/1/4/8）的变化；完全复制为 P(B+1) = 40 恒定，COW 为 P + B·d（8/12/24/40）；面板 b：全部 30 个配置的归一化复制量（COW / 完全复制，%）随修改比例 d/P 的变化，颜色为分支数 B（1/4/8），30 个点分别落在三条 B 曲线上；面板 c：全部 30 个配置的配对耗时差（COW − 完全复制，ms；x 轴）按修改比例 d/P 分组，误差线为 95% 配对块 bootstrap 区间。
- 关键值：COW / 完全复制写入帧数比为 (1 + B·d/P)/(B+1)，d = 0 时为 1/(B+1)（B=1/4/8 分别 50%/20%/11.1%），d = P 时回到 100%；耗时差仅 P16-B4-d16 的 95% 区间不跨 0（+6.09 ms [1.95, 14.94]），其余 29 个配置区间均跨 0（P8-B4-d8 为 +5.80 ms [−0.20, 8.98]）。
- 建议图注：**P18 Fig6｜写时复制减少稀疏修改的页帧复制量，整图耗时在多数配置下无可分辨变化（历史证据，P11，10 块）。** a，P = 8、B = 4 时完全复制（灰色虚线）与 COW（蓝色实线）写入帧数；b，30 个配置归一化到完全复制后的写入量，颜色表示分支数 B；c，配对耗时差（ms），按修改比例 d/P 分组。写入帧数反映复制工作量，不等同于峰值物理内存；每配置 n = 10 个配对 block，误差线为配对块 bootstrap 95% 区间（10,000 次，seed 20270102）；缺 B1 序列化+IPC 基线与 30 块新批，状态 PARTIAL。

### P18 Fig7 `P18_Fig7_historical_E3_message_waiting`（183 × 84 mm）
- 数据：`../E03/samples.csv`；派生表 `source_data/F7_e3_delay_paired.csv`、`source_data/F7_e3_wholegraph_paired.csv`。
- 面板 a：延迟链（节点 2 延迟 20 ms 的 8 节点单链）每图空轮询次数（n = 30 配对块；同一块两模式连线）；面板 b：同批单条消息送达延迟（µs）；面板 c：主批整图耗时配对差（阻塞等待 − 轮询让出，ms；Chain / Strict join，n = 30 配对块/结构），背景点为逐块配对差，方块与横线为中位数及 95% 区间。
- 关键值：空轮询 483.5 → 0.0（Δ −483.5 [−517.0, −454.0]）；送达延迟 362.7 → 733.9 µs（Δ +362.55 [351.05, 394.15]）；整图耗时 Chain −0.03 ms [−0.52, 1.24]（跨 0），Strict join +7.51 ms [7.07, 7.82]。
- 建议图注：**P18 Fig7｜阻塞等待以更高单条消息延迟换取零空轮询（历史证据，P15，30 块）。** a，延迟链每图空轮询次数；b，单条消息送达延迟（µs，含投递、调度与校验）；c，整图耗时的配对差（阻塞等待 − 轮询让出，ms）。a–c 横线为配对块 bootstrap 95% 区间（10,000 次，seed 20270102）；a、b 来自 delay 批，c 来自 main 批（均 n = 30）。历史 P15 批缺 B0 忙轮询、B2 定时退避基线、CPU 时间与消息间隔/发送者规模扫描，状态 PARTIAL。

### P18 Fig8 `P18_Fig8_E11_continuous_run_trend`（183 × 84 mm）
- 数据：`../E11/samples.csv`、`../E11/stress_samples.csv`、`../E11/raw/e11.jsonl`；派生表 `source_data/F8_e11_continuous_teams.csv`、`source_data/F8_e11_stress.csv`、`source_data/F8_e11_resources.csv`。
- 面板 a：3 次启动（boot）× 36 个连续团队，共 108 个顺序请求；x 为累计请求序号 1–108，y 为耗时（ms），颜色/形状表示任务类型（Find/Count/Verify），浅灰底纹区分三次启动；每次启动顶部标注 36 请求中位数（1144.6 / 1291.5 / 1287.0 ms）；面板 b：准入压力下 55 次额外请求按并发突发规模（2/4/8）的拒绝耗时（ms），点为逐次请求，横线为中位数（67.6 / 55.5 / 40.5 ms；总体中位 48.4 ms），全部返回 `TEAM_BUSY`。
- 关键值：108/108 团队完成、288/288 创建实例全部释放（Find 36、Count 108、Verify 144）；55/55 额外请求被拒；当前 Bridge 仅支持单活动团队，不将顺序 `TEAM_BUSY` 当作并发吞吐。
- 建议图注：**P18 Fig8｜连续运行 108 个团队无失败且按请求顺序未出现耗时上升，准入压力下全部额外请求被治理层拒绝（历史证据，P15）。** a，3 次启动 × 36 个连续团队的耗时；不同任务类型的基线耗时不同，三次启动中位数分别为 1144.6、1291.5、1287.0 ms；b，55 次额外准入请求在突发规模 2/4/8 下的拒绝耗时，全部返回 `TEAM_BUSY`。缺 B0 固定成员上限、B1 用户态资源管理基线与 300 轮连续稳定性测试，状态 PARTIAL。

### P18 Fig9 `P18_Fig9_historical_E5_dynamic_assembly`（183 × 84 mm）
- 数据：`../E05/summary.csv`、`../E05/raw/p1417.csv`；派生表 `source_data/F9_e5_paired_blocks.csv`。
- 面板 a/b：Healthy / Mixed 输入下 Fixed full team 与 Auto assembly 的逐块耗时（每输入 n = 6 配对 block；细线连接同一 block，空心灰圈 = fixed，蓝色方块 = auto；误差文字为配对差中位数与 95% 区间，ms）。面板 c：每次运行启动实例数（fixed 6；auto healthy 5、mixed 6）及 6/6 block 的核验决策（healthy 跳过核验、mixed 保留核验）。
- 关键值：Healthy 2510.2 → 2027.4 ms，Δ −527.7 [−595.2, −472.0]；启动实例 6 → 5；auto 6/6 跳过核验。Mixed 2529.8 → 2527.0 ms，Δ −36.5 [−75.0, +48.3]（跨 0）；启动实例 6 → 6；auto 6/6 保留核验。12/12 对报告哈希一致，所有已启动实例均已释放。
- 建议图注：**P18 Fig9｜按需核验与动态组装在健康输入上少启动一个实例并降低耗时，混合输入下保留核验（历史证据，P15，6 对）。** a/b，健康与混合输入下 fixed 与 auto 的逐块耗时（ms；n = 6 配对 block/输入）；c，每次运行启动实例数及核验决策。误差文字为配对块 bootstrap 95% 区间（10,000 次，seed 20270102）。计时从 Patrol 启动到完成，排除镜像启动与输入准备；缺 B1 静态规则组队基线与 L1–L5 五级任务覆盖，无 Token/准确率指标，状态 PARTIAL。

### P18 Fig10 `P18_Fig10_historical_E7_natural_language_team`（183 × 88 mm）
- 数据：`../E07/summary.csv`、`../E07/samples.csv`、`../E07/raw/rcore-plan/{alerts,checklist,search}.jsonl`；派生表 `source_data/F10_e7_round_summary.csv`、`F10_e7_rounds_by_goal.csv`、`F10_e7_rcore_plan_summary.csv`、`F10_e7_rcore_plan_pairs.csv`、`F10_e7_readonly_search.csv`。
- 面板 a：6 类自然语言目标（每类 10 次）在 Round 1 direct 与 Round 2 pooled 下的成功次数（38/60 vs 59/60）；面板 b：成功尝试的耗时分布（38 vs 59 次；中位数 10,801 vs 533 ms；Round 1 的 21 次超时不计入该面板中位数）；面板 c：rcore-plan 模型规划 vs 本地规划的配对耗时差（模型 − 本地，ms；Alerts n = 30 对、Checklist n = 15 对），标注 y 轴为两类任务的平均 Token（Alerts 709→173、Checklist 910→168），虚线为 0；正值表示模型规划更慢。
- 关键值：E7 两轮尝试 60+60，成功 38+59，超时 21+0；成功请求中位耗时 10,801.2 vs 533.3 ms。rcore-plan：Alerts 30/30，模型 4515.4 vs 本地 3473.3 ms（配对差中位 +1014.7 ms，Token 709.5→173，调用 3→2）；Checklist 15/15，3686.7 vs 2839.6 ms（+791.6 ms，Token 909.7→167.7，调用 3→2）；只读档案检索 15/15、源文件未改动，仅验证检索，不计入加速对比。
- 建议图注：**P18 Fig10｜自然语言规划两轮成功率差异明显，rcore-plan 中本地确定性规划减少模型调用与 Token（历史证据，P15）。** a，6 类目标的成功次数（每类 10 次）；b，成功尝试耗时（点为单次尝试，横线/大标记为中位数；Round 1 有 21 次超时、Round 2 无超时）；c，Alerts（30 对）与 Checklist（15 对）中模型规划减本地规划的配对耗时差，虚线为 0。两轮 E7 的服务时段、超时/重试设置不同，不能把差异单独归因于连接复用；缺 B0 关键词规则与新增 NL 改写测试集；状态 PARTIAL。

### P18 Fig11 `P18_Fig11_historical_E8_negotiation_delegation`（183 × 84 mm）
- 数据：`../E08/summary.csv`、`../E08/raw/e8.csv`；派生表 `source_data/F11_e8_paired_blocks.csv`。
- 面板 a/b：Healthy / Mixed 输入下 Fixed flow 与 Runtime delegation 的逐块耗时（n = 6 配对 block/输入；空心灰圈 = fixed，蓝色方块 = auto；误差文字为配对差中位数与 95% 区间，ms）。面板 c：每次运行启动实例数（fixed 6；auto healthy 5、mixed 6）及 6/6 block 的核验决策（healthy 跳过、mixed 保留）。
- 关键值：Healthy 3080.7 → 2418.1 ms，Δ −463.2 [−869.3, −355.6]；启动实例 6 → 5；auto 6/6 跳过核验。Mixed 3265.7 → 3235.0 ms，Δ +81.4 [−213.3, +311.6]（跨 0）；启动实例 6 → 6；auto 6/6 保留核验。12/12 对报告哈希一致，全部已启动实例释放。
- 建议图注：**P18 Fig11｜Guest 运行时自主委派在健康输入上减少实例与耗时，混合输入下保留核验（历史证据，P15，6 对）。** a/b，健康与混合输入下 fixed flow 与 runtime delegation 的逐块耗时（ms；每输入 n = 6 配对 block）；c，启动实例数与核验决策。误差文字为配对块 bootstrap 95% 区间（10,000 次，seed 20270102）。计时排除镜像启动与输入准备；缺 B1 宿主集中判断是否委派基线，状态 PARTIAL。

### P18 Fig12 `P18_Fig12_historical_E9_fault_recovery`（183 × 84 mm）
- 数据：`../E09/samples.csv`、`../E09/summary.csv`、`../E09/raw/faults.jsonl`；派生表 `source_data/F12_e9_recovery_pairs.csv`、`F12_e9_faults.csv`、`F12_e9_faults_summary.csv`。
- 面板 a：6 个配对 block 的恢复总耗时（Full restart vs Local fallback；空心灰圈/蓝方块，细线连接同 block；标注配对差中位数与 95% 区间）。面板 b：5 类故障注入条件下 20 次尝试的响应耗时（ms；点为逐次尝试，竖线/纵轴标签数值为中位数）。面板 c：各故障类别释放实例/成员数（20 次尝试全部符合预期）。
- 关键值：恢复总耗时 restart 10293.2 → local 5961.8 ms，Δ −4211.7 [−4926.7, −3800.5]（restart 含 Docker 启停与环境准备，且两组预算不等）。故障治理：5 类 × 20 次 = 100/100 符合预期；响应中位数 budget 1144、−readonly 47、−minimal 44、−fault 1733、−disagree 2162 ms；释放实例依次 60/60、0/0、0/0、80/80、100/100，合计 240/240。
- 建议图注：**P18 Fig12｜局域回退恢复更快，五类故障注入均按预期安全停止并释放成员（历史证据，P15）。** a，6 个配对 block 的恢复总耗时（ms；restart 包含 Docker 停启与环境准备，且两组预算不等，不能单独归因于恢复机制）；b，五类故障条件的响应耗时（每类 20 次；纵轴标签为中位数 ms）；c，释放实例/成员数；五类均 20/20 符合预期，合计 240/240 成员释放。缺 B1 宿主/用户态失败节点重试基线与排除容器启动成本的执行阶段等价计时，状态 PARTIAL。

### P18 Fig13 `P18_Fig13_historical_E10_permission_isolation`（183 × 150 mm）
- 数据：`../E10/raw/e10/{0..9}/serial.log`、`../E10/raw/mission.xml`、`../E10/raw/govern.xml`、`../E10/b0_summary.csv`、`../E10/b1_summary.csv`、`../E10/permission_baseline_scenarios.csv`；派生表 `source_data/F13_e10_boot_checks.csv`、`F13_e10_boot_summary.csv`、`F13_e10_host_tests.csv`、`F13_e10_host_cases.csv`、`F13_e10_baseline_scenarios.csv`。
- 面板 a：Ours 10 次独立 QEMU 启动 × 10 项从串口日志解析的 smoke 检查（前 3 项 capability、后 7 项 context），实心方块=PASS，100/100。面板 b：Ours 宿主 pytest 结果（mission.xml 14 passed + 2 skipped；govern.xml 27 passed；合计 41 passed、2 skipped、0 failed；蓝=PASS，灰=skipped）。面板 c：B0 Host-Linux Unix DAC（WSL Ubuntu uid=1000）10 场景×10 次=100 试次，按场景显示符合 P18 工作区约束预期的比例；蓝=符合，红=负向/不符，右侧标注 `matched/trials`。面板 d：B1 用户态工具权限（`ChatPermissionService`）12 场景×10 次=120 试次，同样编码。
- 关键值：Ours 10/10 QEMU 启动通过两个 smoke 套件；宿主 pytest 43 个用例中 41 passed、2 skipped、0 failed。B0 合计 **70/100**：Read own、Mode 0000 read denied、Read-only write denied、Non-exec exec denied、Dir traversal denied、Fork memory isolation、chmod revocation 均 10/10；Path escape (../)、Symlink escape、Hardlink alias 均 0/10。B1 合计 **110/120**：除 Hardlink alias 0/10（词法路径检查被绕过）外，其余 11 个场景均 10/10。
- 不支持：B0 缺 capability delegation、capability epoch fencing、same-VA distinct payloads；B1 缺 kernel memory isolation、capability delegation、capability epoch fencing、parent-exit resource cleanup（`permission_baseline_scenarios.csv` 中 `supported=False`）。
- 建议图注：**P18 Fig13｜E10 权限与隔离：Ours 10 次 QEMU 启动与宿主 pytest 归档通过，Host-Linux B0 与用户态 B1 实测揭示路径别名逃逸边界（Ours 历史证据 + B0/B1 新实测）。** a，Ours 10×10 串口断言 PASS 矩阵；b，Ours 宿主 pytest 通过/跳过数；c，B0 Host-Linux 10 场景×10 次；d，B1 用户态 12 场景×10 次；条形为符合 P18 工作区约束预期比例，红色为负向/不符。B0/B1 延迟不可与 QEMU 直接比较；两组均无 capability 委托/epoch 等价语义，B1 无内核内存隔离；有限用例通过不代表通用安全；状态 PARTIAL。

## 文件清单

| 类别 | 文件 |
|---|---|
| 绘图源码 | `plot_p18_figures.py`（13 张图 + 对齐/字号/碰撞 QA） |
| 成图 | `P18_Fig1_dispatch_execution_effects.*`、`P18_Fig2_absolute_elapsed_by_mode.*`、`P18_Fig3_e12_five_arm_comparison.*`、`P18_Fig4_bridge_rtt_sensitivity.*`、`P18_Fig5_historical_E1_domain_scheduling.*`、`P18_Fig6_historical_E2_copy_on_write.*`、`P18_Fig7_historical_E3_message_waiting.*`、`P18_Fig8_E11_continuous_run_trend.*`、`P18_Fig9_historical_E5_dynamic_assembly.*`、`P18_Fig10_historical_E7_natural_language_team.*`、`P18_Fig11_historical_E8_negotiation_delegation.*`、`P18_Fig12_historical_E9_fault_recovery.*`、`P18_Fig13_historical_E10_permission_isolation.*`（`.pdf` / `.svg` / `.png` / `.tiff`） |
| 版式质检 | `*.alignment.json`、`*.alignment.svg`（QA 专用） |
| 文字/碰撞质检 | `*.text-audit.json`、`*.collision-audit.json`、`*.collision-audit.pdf`（QA 专用） |
| 源数据 | `source_data/F1_*.csv` … `F13_*.csv`（共 29 个派生表，覆盖 F1–F13） |
| PPT 导出 | `export_p18_ppt.py`、`ppt/P18_figures_slides_13slides.pptx`（13 页 16:9，当前完整版）、`ppt/P18_figures_slides.pptx`（原 8 页文件，WPS 占用时未覆盖）、`ppt/slides/*_slide.png`（13 张 4000 × 2250）、`ppt/ppt_manifest.json` |

## PPT 用图

- 13 张 P18 图（Fig1–Fig13）各生成一张 **16:9 / 4000 × 2250 px** 白底幻灯片 PNG（`ppt/slides/P18_Fig*_slide.png`），便于直接插入或全屏播放；原 600 dpi 图位于本目录 `P18_Fig*.png`。
- **当前完整版 PPT 为 `ppt/P18_figures_slides_13slides.pptx`（13 页，每页 1 张图，备注栏含中文图注与边界说明）**。生成时原 `P18_figures_slides.pptx` 仍被 WPS 占用无法覆盖，脚本自动写入 `_13slides` 并在 `ppt/ppt_manifest.json` 记录 `deck` 字段；关闭占用后重跑导出脚本会写回 `P18_figures_slides.pptx`。
- 幻灯片图片仅重新排版，不重绘科学图形，源图哈希记录在 `ppt/ppt_manifest.json`。复现：

```powershell
python output\rcore-P18\figures\export_p18_ppt.py
```

## 质检结果

| 检查 | 结果 |
|---|---|
| `validate_figure.py` 源码预检 | 22 PASS / 0 WARN / 0 FAIL |
| 面板对齐门（strict，1.5 pt） | Fig1/Fig3–Fig13 中除 Fig2 外全部 PASS；Fig2 单面板 NOT APPLICABLE（标题间距检查通过）；均 0 fail / 0 warn / 0 exception |
| PDF 字号审计（≥5 pt） | 13 张图全部通过：最小 5.3–6.6 pt（Fig13 底部面板标签 5.3 pt，仍高于 5 pt 下限） |
| PDF 碰撞审计（PyMuPDF） | 13 张图全部 `PASS`（0 fail / 0 warn） |
| 尺寸 | 183 × 88 / 84 / 88 / 82 / 88 / 88 / 84 / 84 / 84 / 88 / 84 / 84 / 150 mm（PDF 实测） |
| 逐图终稿目检 | 已按 183 mm 最终尺寸检查 13 张图：Fig13 使用 2×2 布局把 Ours、宿主 pytest、B0、B1 合并到同一张 E10 图中；负向场景红色标识 |
| PPT 终检 | 13 张 16:9 幻灯片 PNG（4000 × 2250）与 13 页 PPTX 页数/备注已检查；页眉、图体与页码无重叠，图体保持原始纵横比 |

复现：

```powershell
python output\rcore-P18\figures\plot_p18_figures.py --skills-scripts "D:\opencode-skills\.agents\skills\nature-figure\scripts"
python output\rcore-P18\figures\export_p18_ppt.py
```
