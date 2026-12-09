# rCore OScode

可独立运行的 OScode 工作台。浏览器与 Electron 共用 Vue 前端，终端、文件与内核工具通过本地宿主服务和 AOB RPC v1 直达 QEMU 内的 rCore Guest。

## Windows 便携包

打开 Docker Desktop，解压便携包。在同一文件夹双击以下任一入口。

- **rCore OScode.exe** 打开 Electron 窗口。支持原生最小化、最大化、关闭和标题栏拖动。标题栏的箭头可在浏览器打开当前工作台，并连接到同一个 Guest。
- **Open OScode Web.cmd** 在默认浏览器打开工作台。启动窗口负责管理服务，按 Ctrl+C 退出并回收 Guest。

便携包带有网页、宿主程序和 Guest 镜像。首次启动会把镜像导入 Docker，后续启动复用镜像。每次独立启动都创建新的 Guest 实例。Guest 文件与当前对话随本次工作台生命周期结束，导出的预览文本可以存到本机。终端在 rCore 中执行，Host 使用单个 AOB Session 复用串口。由 Electron 打开的浏览器标签与桌面共享同一个 Guest 终端，终端输入输出供一个窗口使用。

## 模型配置

终端、文件浏览和变更监听可以直接使用。要启用聊天、审批工具调用和模型巡检报告，把 `model.env.example` 复制到 `%LOCALAPPDATA%\rCore OScode\model.env`，填写下列字段后重新启动。

| 变量 | 用途 |
| --- | --- |
| `OSCODE_MODEL` | 供应商提供的模型 ID |
| `OSCODE_API_BASE` | 支持流式 Chat Completions 与工具调用的 OpenAI 兼容地址 |
| `OSCODE_API_KEY` | 供应商密钥。本机回环模型可以留空 |

宿主进程读取密钥。对话可通过 Guest 工具读取你具备权限的文件，模型巡检会向配置的供应商发送目标文件内容。写入、创建进程和执行命令需要在对话里逐次审批。文件面板的“启动巡检”会启动针对该文件的监视。配置模型后，该操作也会授权本轮巡检写回报告。

## 源码构建

在 rCore 仓库根目录构建 Guest。先按根目录的 Dockerfile 准备 `rcore-dev:latest`，或通过 `--build-arg RCORE_BUILD_IMAGE=...` 使用已经装有 Rust、cargo-binutils 和 RISC-V QEMU 的本机开发镜像。

~~~bash
docker build -t rcore-oscode-guest:local -f host/oscode/guest/Dockerfile .
docker image save rcore-oscode-guest:local -o host/oscode/guest/rcore-oscode-guest.tar
~~~

Windows Electron 构建在本地磁盘上的 `host/oscode` 副本中完成。使用 Node.js 24、Python 3.14 和 Docker Desktop。

~~~powershell
npm ci
uv venv --python 3.14
uv pip install --require-hashes -r requirements.lock
npm run build
npm run web
# 或启动 Electron 开发版
npm run desktop
~~~

生成 Windows x64 便携包目录：

~~~powershell
uv pip install 'pyinstaller==6.22.3'
.\scripts\build-host.ps1
npm run pack
~~~

输出位于 `release/win-unpacked`。完整复制目录即可交付。需要 NSIS 安装包时可执行 `npm run dist`。

若已有一个可用的、尚未绑定的 OSCODE Guest，可用 `npm run web -- --guest-port 4322` 连接本机映射的串口，Electron 对应设置 `OSCODE_GUEST_PORT=4322`。在该模式下，Guest 由外部启动器管理。与既有知弈联调环境同时使用时，请分别使用各自的 Guest。

## 来源

rCore 内核、Guest 用户态和 QEMU 构建见本仓库。OScode 复用了知弈 AgentOS `f54576ad` 的 AOB 客户端、内核工具、执行轨迹、Guest 文件与终端组件。迁入代码的木兰宽松许可证第 2 版见 `THIRD-PARTY-KINLIN-LICENSE`，rCore 许可见 `LICENSE`。
