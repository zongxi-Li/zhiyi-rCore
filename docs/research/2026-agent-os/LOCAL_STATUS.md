# 本次本地验证记录

日期：2026-12-24。普通与 OSCODE 模式必须分开验证。以下只列已收到实际工具结果的事实，不能以启动命令推断通过。

| 项目 | 已核实结果 | 证据 |
|---|---|---|
| Docker Desktop | 已启动；Server 29.6.2 | 本机 Docker version |
| 开发镜像 | 构建成功，`zhiyi-rcore-local-dev:2026` | `sources/local-build-dev.log`；digest `sha256:bca31937f38922c8c6b66829168cdeaaed19529a0980dc9db683dbef305e242d` |
| Rust / QEMU | 1.100.1 / 7.2.22 | 验证容器内版本查询 |
| Node | 便携 24.24.0，ZIP 已校验官方 SHA-256 | `sources/node-SHASUMS256.txt`、`tooling-results.json` |
| Python Host | 本机 Python 3.14.10 建立隔离 `.venv`，锁文件哈希安装成功 | `sources/local-python-venv.log`、`sources/local-python-lock.log` |
| npm | 333 packages 安装成功；使用 `--ignore-scripts` | `sources/local-npm-ci.log`；Electron 二进制未安装 |
| Web 构建 | `vue-tsc --noEmit` 与 Vite 均通过，35 modules | `sources/local-web-build.log` |
| RV64 内核 | Release 编译成功，日志报 2 warnings | `os/target/local-basic/suite.log` |
| 六类 QEMU 回归 | **六个模式均超时，未通过**；日志停留在构建/下载阶段，不能认定 Guest 语义失败，也不能认定通过 | `os/target/local-basic/result.json`；可提交摘要 `local-regression-result.json` |
| OSCODE Bridge 镜像 | 本次未完成验证 | 必须按 LOCAL_RUN.md 单独构建/握手 |
| Web 实际服务、Electron、模型 | 本次未完成端到端验证 | Web 构建通过不能代替实际 Guest 联调 |
| 历史巡检数据重算 | 224 轮、56 组、6496 份报告；完整性检查通过 | `archived-inspection-summary.json/.csv`；不是本次 Guest 实验 |
| kbench | 完整 171394091 字节，SHA 与上游 LFS 一致 | `sources/kbench.parquet`、`sources/kbench-full-results.json` |

过程中工具运行时曾多次失联/重启；验证容器 `elastic_chebyshev` 曾临时暂停读取诊断，随后恢复，runner 已完成并生成总结果，容器按 --rm 退出回收。暂停会消耗 runner 的墙钟超时预算；此轮包含首次依赖下载、冷构建和人为诊断影响。suite 尾部停在用户态依赖下载并有 TLS EOF，loop 尾部停在内核构建入口。尚无本次 QEMU 启动后的成功证据。

下一步先在 Linux 文件系统或 Docker 工作卷内完成 `make -C os build`，确认内核和用户态/磁盘全部产出，再运行 Guest。把构建阶段和运行阶段分别计时、分别设超时；保留当前失败结果，不覆盖成通过。不应简单延长超时就宣称修复。

为降低 Windows bind mount 的首次编译 I/O 开销，正式多轮实验建议把源码放到 WSL 的 Linux 文件系统或专用 Docker 工作卷，再导出日志/CSV。这个建议尚未用两组实测证明加速，不能作为性能结论。

详细路线见 [LOCAL_RUN.md](LOCAL_RUN.md)，执行入口见 `scripts/local.ps1`。未取得模型配置时不调用付费模型；内核正确性及确定性实验不需要模型 API。
