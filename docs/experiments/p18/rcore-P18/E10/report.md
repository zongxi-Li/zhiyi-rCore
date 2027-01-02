# E10 权限与隔离（PARTIAL）

复用既有 E10：10 次独立 QEMU 启动的串口日志（cap_smoke/context_smoke）；宿主 pytest `mission.xml`、`govern.xml` 原样副本保存在 `raw/`（mission 14 passed + 2 skipped，govern 27 passed；合计 41 passed、2 skipped、0 failed）。

| 启动 | cap_smoke 出现 | context_smoke 出现 |
|---|---|---|
| 0 | True | True |
| 1 | True | True |
| 2 | True | True |
| 3 | True | True |
| 4 | True | True |
| 5 | True | True |
| 6 | True | True |
| 7 | True | True |
| 8 | True | True |
| 9 | True | True |

## B0：Host-Linux Unix 进程/文件规则实测

在 WSL Ubuntu（Linux 6.6.87.2-microsoft-standard-WSL2，uid=1000 非 root）执行 10 个场景 ×10 次 = 100 次真实文件/进程操作；原始记录 `raw/b0_host_linux/trials.jsonl`，环境 `raw/b0_host_linux/environment.json`，脚本 `raw/b0_host_linux/run_b0.py`。汇总 `b0_summary.csv`。

| 场景 | 试次 | 符合预期 | 观察 |
|---|---:|---:|---|
| read_own_allowed | 10 | 10 | 0644 自有文件可读 |
| read_mode000_denied | 10 | 10 | mode 0000 拒绝读（EACCES） |
| write_readonly_denied | 10 | 10 | mode 0444 拒绝写，内容不变 |
| exec_nonexec_denied | 10 | 10 | mode 0644 拒绝 exec |
| dir_traversal_denied | 10 | 10 | 目录 mode 0000 拒绝穿越 |
| path_escape_denied | 10 | 0 | `workspace/../outside.txt` 被 Unix 解析并成功读取（负向） |
| symlink_escape_denied | 10 | 0 | 工作区内 symlink 指向外部文件并成功读取（负向） |
| hardlink_alias_denied | 10 | 0 | 工作区内 hardlink 读取外部 inode（负向） |
| process_memory_isolation | 10 | 10 | fork 子进程修改不影响父进程地址空间 |
| revocation_chmod_denied | 10 | 10 | chmod 0000 后读取被拒 |

- 小计：**70/100** 符合 P18 工作区约束安全预期（7/10 场景全部通过；3 个路径别名/逃逸场景 0/10）。
- 不支持/未实现：capability delegation、capability epoch fencing、same-VA distinct payloads（Unix DAC 无对应语义；见 `permission_baseline_scenarios.csv` 的 `supported=False` 行）。
- 延迟：整体中位 0.0329 ms，P95 0.8715 ms（仅表示本机 DAC/文件操作开销，与 rCore/QEMU 不可直接比较）。

## B1：用户态工具权限检查实测

基于现有 `app.tools.permissions.ChatPermissionService` / `SessionPermissionStore` / Approval 生命周期（Windows Python 3.14，`raw/b1_userspace/run_b1.py`），执行 12 个场景 ×10 次 = 120 次真实权限检查与文件读写；原始记录 `raw/b1_userspace/trials.jsonl`，汇总 `b1_summary.csv`。

| 场景 | 试次 | 符合预期 | 观察 |
|---|---:|---:|---|
| allowed_read | 10 | 10 | fs.read 允许并成功读取 |
| path_escape_denied | 10 | 10 | 词法 `../` 在 executor 前被拒（PERMISSION_SCOPE_INVALID） |
| absolute_path_denied | 10 | 10 | 盘符/绝对路径在 executor 前被拒 |
| hardlink_alias_denied | 10 | 0 | 工作区内 hardlink 通过词法路径检查并读到外部文件（负向） |
| write_allow_once | 10 | 10 | 单次审批后写入成功 |
| write_denied | 10 | 10 | 审批拒绝，无文件写入 |
| approval_expired | 10 | 10 | TTL 到期拒绝（APPROVAL_EXPIRED），无写入 |
| wrong_session | 10 | 10 | 错误会话解析审批被拒（APPROVAL_SESSION_MISMATCH） |
| approval_replay | 10 | 10 | 已用审批重放被拒（APPROVAL_REPLAYED） |
| session_scope_exact | 10 | 10 | session grant 仅匹配精确路径，其他路径仍需审批 |
| revocation_after_close | 10 | 10 | close_session 清除 grant 后写请求重新需要审批 |
| cancel_pending | 10 | 10 | cancel_session 取消待决审批（APPROVAL_CANCELLED），无写入 |

- 小计：**110/120** 符合预期（11/12 场景全部通过；`hardlink_alias_denied` 0/10）。
- 不支持/未实现：kernel_memory_isolation、capability_delegation、capability_epoch_fencing、parent_exit_resource_cleanup（用户态策略不能提供内核隔离/能力语义）。
- 延迟：整体中位 0.7144 ms，P95 47.0956 ms（P95 受 approval_expired 的 40 ms TTL 等待影响；审批场景与文件操作延迟不宜直接横向比较）。

## 分析表与边界

- `b0_summary.csv`、`b1_summary.csv`：按场景汇总（allow/deny/isolated/error、matched_rate、median/P95 latency、错误码、说明）。
- `permission_baseline_scenarios.csv`：B0/B1 合并场景表，含 `supported=False` 的不支持场景行（trials=0）。
- `permission_baseline_comparison.csv`：B0/B1 与既有 Ours 归档证据的臂级汇总；Ours 行为 10 boots×2 smoke 全 PASS（20/20 布尔）+ 宿主 pytest 41/43 passed、2 skipped、0 failed（混合了不同测试粒度，不能当作统一效应量）。
- 脚本：`ops/scripts/qa/benchmark/p18_e10_b0.py`、`p18_e10_b1.py`、`p18_e10_analyze.py`（副本在 `raw/`）。

**结论与限制**：B0 证明传统 Unix DAC 能阻断 mode/owner/readonly/exec/目录权限并支持进程地址隔离，但不能阻断路径逃逸与 symlink/hardlink 别名，也没有 capability 委托/撤销/epoch。B1 证明用户态审批与词法路径检查能覆盖多数工具权限生命周期场景，但同样被 hardlink 别名绕过，且不能提供内核级内存隔离。E10 仍为 **PARTIAL**：两组基线是功能性/策略层实测，不能替代内核等价对照；有限用例通过不代表通用安全证明。
