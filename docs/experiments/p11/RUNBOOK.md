# P11 复现与验收

在 rCore 仓库根目录使用开发容器的 POSIX shell。默认工作树为 /home/lzx/rCore-Tutorial-v3。保持桌面 Guest 与其转发端口独立。先按 [预注册方案第 2 节](README.md) 复跑旧基线。下列命令使用同一个新批次根目录。正式启动前先看试跑审计是否通过。

~~~sh
set -eu
D=docs/experiments/p11
R=$(mktemp -d "$PWD/os/target/p11.XXXXXXXX")
echo "$R"
python3 "$D/plan.py" pilot | cmp - "$D/pilot.csv"
python3 "$D/plan.py" formal | cmp - "$D/formal.csv"
rustc --edition=2021 --test "$D/test_stats.rs" -o "$R/stats-test"
"$R/stats-test"
python3 "$D/run.py" pilot "$R/pilot"
python3 -B "$D/test_audit.py" "$R/pilot/E1/pilot-E1-b00-fair/attempt-1"
python3 "$D/audit.py" "$R/pilot" "$R/check-pilot"
python3 "$D/run.py" formal "$R/formal" >"$R/formal.log" 2>&1 &
formal_pid=$!
python3 "$D/run.py" soak "$R/soak" >"$R/soak.log" 2>&1 &
soak_pid=$!
wait "$formal_pid"
wait "$soak_pid"
python3 "$D/audit.py" "$R/soak" "$R/check-soak"
~~~

### 排程与恢复

- 受测工作区的 13 种构建配置串行生成，重复使用经散列校验的只读内核和基础盘。每行复制新盘，使用独立单 hart QEMU，关闭端口转发。保持默认 Guest 时钟。整个测量期避免额外编译或改变 CPU 设置。
- 每块内部严格按清单顺序执行。块间使用不同逻辑 CPU 并行，每块所有 QEMU 继承同一 CPU 亲和性。试跑使用 2、4，正式使用 2、4、…、20，浸泡使用 28。若可用 CPU 少于 21 个，建议改用原串行入口 `os/scripts/agent-p11.py --plan <清单> --out <目录> --resume`，另记并发条件。串行批次需自行在 batch.json 记录 mode 与 plan_sha256 后使用审计器。
- 断点恢复时再次执行同一条 run.py 命令。已通过且源码、内核和掩码相符的行跳过。新的尝试有独立编号，旧失败样本保留。源码改变后使用新目录。整个批次的日志由调用者重定向，重试时用新的日志文件。保留原始串口和审计索引。若进程被人为打断且未写完 manifest，隔离该批次并从新目录重新开始。
- 运行边界为常规启动 360 秒、E4 至少 1800 秒、浸泡 2100 秒。每个成功启动保留串口、CSV、manifest 和 checks，临时磁盘按原驱动规则释放，失败保留磁盘。Guest 输出结束标记并回到 shell 后驱动结束模拟器，不能用 QEMU 的 SIGTERM 代替 Guest 退出码。
- 浸泡在一个 Guest 内每轮完成 100 次订阅、写入、读回和关闭，再做 100 次上下文分支及回收，间隔 1 秒。外层另设超时。检查每轮结束时的等待边、订阅、计划、快照、心跳、页框和域水位。总时长以 Guest 毫秒为准。

### 只读重算

~~~sh
O="$R/recomputed"
python3 "$D/audit.py" "$R/formal" "$O"
python3 os/scripts/agent-p11-report.py --input "$R/formal" --plan "$D/formal.csv" --out "$O"
python3 -B "$D/contrast.py" "$R/formal" "$O"
~~~

重算输出目录中的 verified.csv 可逐项核对串口、磁盘和内核散列。audit.py 重新解析串口，对照 CSV 及启动清单，检查身份、掩码、样本行数、重复键、结束状态、时钟和各实验不变量。E2、E3、E5、E7 逐轮比对各配置的摘要。E4 的差量字段只在持续查询组有效，因此跨组核对相同种子、操作次序、目标变化与目标成员状态。E1 的迭代数随实际调度变化。

### 数据字典与读数边界

| 文件或字段 | 单位与含义 |
|---|---|
| samples.csv | run_id 标识独立启动，block 为配对块，round 和 op_id 是同一次启动内的重复，warmup=1 不入统计。NA 表示不适用 |
| elapsed_ticks、write_ticks、read_ticks | Guest 原始计时器，毫秒等于 tick 差乘 1000 除以该行 hz。输出串口在计时段外。E1 使用三个组的 CPU 账户，不把 dispatch 次数视作时间 |
| frames_written、frames_final | 写后、回收后的唯一 Path 数据帧，每帧 4096 字节。fork_copy_bytes 另含其他映射 |
| full_queries、pred_evals、deliveries | 完整查询次数、谓词计算次数、成功读取差量的次数。hits 是当前匹配计数，不等于包含删除的全部投递 |
| target_candidates、wake_ticks | 目标写访问的候选 PCB 数、目标写返回后等待全部命中者确认的时长。observer_index 为排序后顺位，不用于识别进程 |
| wait_reply_events | 当前内核未独立递增此槽位，按未测处理。精确回复用 valid_reports、wait_created 和 edges_final 校验 |
| history_ok、tool_id_collisions | 父路径证据和私有标记校验结果，以及工具请求 ID 低字节与分支标记重合的次数 |
| block_medians.csv、pair_points.csv | 每档每次启动的中位数、块内差值。grid 为额外探索汇总，先对同一启动各档的中位数再取中位数，逐档数据保留 |
| contrasts.csv、charts/*pairs.csv | 差值为实验减对照，降幅以对照为分母。配对中位差不一定等于两个中位数之差。95% 区间按块重采样 10000 次，固定种子 20261226。E4 的 elapsed、write、read 和 E5 配对表中以 _ticks 结尾的时间列已换算为毫秒 |
| tail_by_boot.csv、slow_path.csv | 每个目录/读者档 500 次测量的最近秩 P95、最大值，以及每次启动 8000 次单读者更新中超过 100 ms 的次数和最慢一次的分段计时。观察者同批数据不做独立启动推断 |


### 补充复测

正式测量完成后执行。E4 在独立目录复制受测源码，在三个保留统计槽中加入计时。E7 从构建缓存读取与正式批次完全相同的内核和初始盘，每次新建工作盘。两个复测均单独存档，不能当作新增独立块。重新采集使用新的输出目录。

~~~sh
CARGO_NET_OFFLINE=true taskset -c 2 python3 "$D/trace_e4.py" "$R/trace" 0
python3 -B "$D/trace_summary.py" "$R/trace" "$R/formal" "$O"
taskset -c 2 python3 -B "$D/serial_e7.py" "$R/formal" "$R/serial" "$O"
python3 -B "$D/compare_e7.py" "$O"
~~~

E4 用块 0 的原始种子重放两组。store_ms 包含 store_row，index_ms 包含写回后的内存行替换与倒排表更新，publish_ms 包含 live::change。other_write_ms 是用户写调用减去三者，包含其他内核路径、调度及计时开销。host_gap_ms 是宿主收到本条和上一条样本行末换行符的单调时间差，含串口传输，无法单凭这个差值判定宿主暂停。trace_slow.csv 收录超过 100 ms 或该档中位数十倍的操作。正式批次 E4_slow_ops.csv 的 file_id 根据 E4Gen 和批内顺序还原，诊断批次直接输出文件 ID。

E7 串行复测沿用原清单每块内 0 和 7 的相对顺序。对已完成的串行目录重复执行只重算。workflow_rounds.csv 包含正式批次非预热轮的工作量和业务摘要，审计器按种子、轮次和分支任务号独立重算。fanout_updates.csv 记录每次多读者更新的命中及投递数，reply_checks.csv 记录指定回复反例。


### 本次批次位置

本机原始根目录是仓库下的 `os/target/p11-r1`。基线在 quick、regression、v2、v1，试跑用 p2，正式用 formal，同版本浸泡用 soak2，插桩诊断用 trace2，附加串行巡检用 serial。精简版本见 [52841a889272](results/52841a889272/REPORT.md)。evidence_index.csv 的相对路径以 formal 为根。原始目录保留宿主信息和完整串口，未打包进报告。清理 target 前请先另存需要的证据。

正式版本以 batch.json 和 batch-sources.sha256 为准。报告生成脚本也在旧驱动的指纹范围内，测量完成后修正了离线报表。重新运行会获得新的批次指纹。已完成的原始批次仍可只读重算，不要用新指纹续写旧批次。正式批次与诊断批次分别核对各自的源码索引。

诊断构建将独立源码树放在 /tmp，位置见 build-tree.txt。避免在仓库的 os 目录下嵌套构建，否则 Cargo 会重复应用链接脚本。执行前需已完成试跑及正式构建，便于离线使用相同依赖。
