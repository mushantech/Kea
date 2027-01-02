# Kea 桌面版

## 安装与首次连接

| 系统 | 安装文件 | 安装方式 |
| --- | --- | --- |
| Apple 芯片 Mac | `Kea-0.5.0-mac-arm64.dmg` | 打开磁盘映像，拖到 Applications 后运行 |
| Intel Mac | `Kea-0.5.0-mac-x64.dmg` | 使用 Intel 安装包，拖到 Applications 后运行 |
| Windows x64 | `Kea-0.5.0-windows-x64.exe` | 运行安装程序，它会为当前用户安装 Kea 并创建快捷方式 |

安装包自带桌面程序、本地 Rust 服务、Anthropic CLI 和离线模型指纹库。Windows 包含 Git Bash。macOS 包含预编译的桌面控制程序，Git 需要系统命令行工具。若预览版没有开发者签名或 Apple 公证，系统可能显示未知发布者或阻止打开。仅使用可信渠道提供的安装包，核对发布的 SHA-256 摘要。无需关闭系统安全功能。

1. 首次打开，Kea 在本机查找 CC Switch 的 SQLite 或旧版配置。扫描不会发送任何模型请求。核对目标域名，勾选要用的渠道后点击 **Import selected**。Kea 复制选中项，源配置保持原样。凭据更新后在对应的渠道设置中重新导入。
2. 也可以点 **Sign in with ChatGPT**、**Sign in with Claude** 或 **Custom API**。自定义接口支持 Chat Completions、Responses、Messages 及 Bearer 认证的 Messages 网关。使用 HTTPS，回环地址允许 HTTP 和空密钥。
3. Kea 根据协议读取模型列表。点击渠道右侧的齿轮切换默认模型，或直接用输入框下方的模型菜单切换。若列表获取失败，先检查地址和认证并重试。仅在没有列表时手动输入模型 ID。Messages 服务未提供最大输出长度时按供应商文档补充，别把它和上下文窗口混用。
4. 点击 **Start chatting**。会话和项目在左侧，**Archived** 在聊天列表下面。左下角 **Settings** 或 ⌘+, / Ctrl+, 可以继续管理渠道、模型检测和学习设置。

## 账号和隐私

- ChatGPT 使用 [Sign in with ChatGPT 的开放源代码客户端流程](https://developers.openai.com/siwc/token-sharing-open-source/)，由系统浏览器授权使用套餐共享额度。Kea 使用本机回调、随机状态、PKCE、签名令牌校验和独立的主机 ID。账号需要符合供应商的共享条件。额度和记录可以从 **Manage ChatGPT usage** 查看。
- Claude 使用 [Claude Platform 官方命令行工具](https://github.com/anthropics/anthropic-cli) 完成浏览器授权，消耗 Claude Platform 工作区的 API 额度。Claude 订阅和 API 工作区的计费方式不同。Kea 不导入 Claude Code 会话或第三方登录令牌。
- 登录后，系统凭据存储保护的 `channels.v1` 保存渠道及模型检测报告。临时登录目录用完即清理。应用只通过私有输入管道将当前渠道交给本地服务，不会把令牌注入个人 UI、工具提示词或项目。桌面版的渠道设置与 `kea init` 创建的终端配置独立。默认情况下会话、项目、个人 UI 和方法库与本机 Kea 共用。
- 通过渠道齿轮 **Disconnect** 断开账号。切换正在使用的渠道时，先确认新渠道可以接收该对话的工作上下文。删除当前渠道前应先主动切换到替代渠道。若撤销授权时无法访问供应商，Kea 会提示到供应商侧复核。
- 宿主权限是独立选择。批准本地执行后，脚本拥有当前系统用户的访问能力，能够接触该用户可读的数据。请只为可信任务和渠道打开。凭据加密不能隔离已获授权、以同一系统用户运行的程序。窗口关闭后退出应用才会停止所有会话。

## 执行、学习与恢复

**Standard** 在模型给出最终回答后结束。**Persistent** 独立于推理强度。它让选定模型用一次独立、无工具的调用，对照目标检查回答和最近的工具结果。还有可做的步骤时继续，遇到阻塞、无法验证或连续没有新证据时停止。终止后可用最后一条记录上的 **Resume work** 恢复。工具启动和结束都写入进度，重启后先核对结果再继续。进度只保留最近 12 个动作的摘要。它无法为任意外部副作用保证“恰好执行一次”。退出应用后不会在后台继续消耗模型额度。

**Approve for me** 逐个审查工具参数，保留决定和简短原因。解析失败时拒绝执行。批准的动作以当前用户身份访问本机文件、网络和桌面。审查使用同一模型独立请求，可能误判。**Full access** 直接运行本地工具。两种模式均在聊天界面选择，开启时由宿主确认，退出后重置。

macOS 可用默认沙箱。Windows 未设置隔离环境时默认 **Chat only**，可在输入框下方打开上述任一本地模式，直接运行内置 Git Bash。可选的离线隔离执行和 Rust 方法评估需要可信 WSL2 发行版，设置 `KEA_WSL_DISTRO` 为已安装的发行版名称，默认用户为普通用户，关闭 Windows 互操作，安装带 `--disable-userns` 的 bubblewrap、GNU 工具、Git 和 Linux Rust 编译工具链。禁止用户命名空间或缺少必要条件时停止隔离执行。WSL 模式不提供 `kea-model` 模型管道。Windows 本地 Git Bash 可用模型管道。macOS 的离线 Rust 评测需要可用的 Rust 工具链和 Xcode 命令行工具。

**Settings → Model checks** 由用户按需运行，费用取决于渠道。指纹和推理测试使用独立英文提示词。完整测试最多分别调用 3 次和 6 次。诊断不重试。对照测试可复用同一个种子。**Learning** 的默认规则会在当前渠道、模型和推理档位出现低分或可信的指纹冲突时暂停新方法激活。严格模式要求先通过推理测试。关闭该保护后依然保留方法重放与回归测试。详见[指标、样本和局限](model-quality.md)。

**重连** 只重发中断的那一步模型请求，最多自动重试 5 次。等待间隔约 1、2、4、8、16 秒并带少量随机延迟。有服务端 `Retry-After` 时遵守等待时间，超过五分钟会停止并提示稍后操作。鉴权错误、配额耗尽或无效请求需用户处理。倒计时可停止，无强制等待时可点 **Retry now**。中断前的回答可展开查看，未收全的工具调用不会执行。浏览器重连以服务端快照为准，已提交的请求按唯一 ID 去重。上游仍可能对已经接收的请求计费。

**草稿与会话** 桌面版会用本机系统密钥加密保存最近打开的会话、外观偏好、未发送的输入、编辑草稿和排队消息。浏览器版的草稿保留在当前标签页。本地服务异常退出时，桌面版会尝试恢复连接，一分钟内最多三次。重新连接后，排队消息处于暂停状态，高权限需要重新选择。若工作中断，先检查工具的实际结果，再决定是否继续。加密存储不可用时会提示仅在内存保留草稿，退出前请先复制未发送的内容。

## 从源码打包与验证

准备 Node.js 24、npm、Rust stable 以及系统构建工具。macOS 需要 Xcode 命令行工具。Windows 使用 Visual Studio C++ 工具链和 Windows SDK。仓库根目录执行以下命令。

```sh
cargo build --release --locked
cd desktop
npm ci --ignore-scripts --no-audit --no-fund
npm test
npm run dist
```

产物和校验和在 `.cache/desktop/dist/`。构建时按固定版本校验 Electron、Anthropic CLI、PortableGit 和 ModelTrace。macOS 默认使用本机临时签名。配置签名时通过构建机提供 `KEA_MAC_IDENTITY` 和 electron-builder 使用的 Apple 公证凭据。Windows 使用 `WIN_CSC_LINK` 等签名环境变量。证书与私钥不入库。

macOS 运行 `npm run verify` 验证磁盘映像、签名及资源，然后复制到临时目录，使用隔离的本地模拟渠道检查启动、断连恢复、Bash、授权、模型检测、持久化和退出。Windows 的静默安装与卸载检查只在一次性的 GitHub 托管机器上执行，避免影响开发者已安装的应用。工作流见 [desktop.yml](../.github/workflows/desktop.yml)。

升级时会保留账号、聊天和已改动过的界面。若需回退，退出应用后重新安装受信任的上一版本。新版独有的渠道和方法设置仍保留在本机。卸载 Windows 应用不会删除个人资料。切勿用删除资料目录的办法排除登录问题。
