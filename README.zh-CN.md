<p align="center"><img src="src/ui/kea.svg" width="156" alt="Kea"></p>

# Kea

[English](README.md) · 简体中文

Kea 是一个可在本机运行的通用 Rust Agent。日常问题可以直接聊。需要动手时，它能在所选项目里运行 Bash、使用 Git、操作浏览器、自己安装或编写工具。它能自己管理下一次推理实际使用的上下文，还能修改运行中的 Rust Harness 策略，验证改动并继续改进生成策略的优化器。

内置聊天页支持流式回复、排队追问、上下文编辑和会话分支。主题切换在顶部 `Context` 左侧。项目文件夹与输入框左边缘对齐，右边依次是上下文用量和进度环、模型、思考强度、工作模式和权限。侧栏和上下两排控件都在可编辑的[前端目录](src/ui)中。

## 桌面安装

[安装、登录与恢复指南](docs/desktop.zh-CN.md)介绍 macOS Apple 芯片、macOS Intel 和 Windows x64 安装包。首次启动即可勾选本机 CC Switch 渠道、使用 ChatGPT 或 Claude Platform 登录，或添加自定义 API。桌面端使用操作系统的凭据保护功能。点击左下角 Settings 可切换渠道、运行[模型检测](docs/model-quality.zh-CN.md)和调整学习规则。

临时断网、部分服务错误和限流时，Kea 会在当前模型请求上自动重试，最多五次。等待期间可停止，服务端没有要求强制等待时也可立即重试。已经执行的工具不会随传输重试再次运行。中断前的片段可展开查看。刷新页面会重读会话快照。

## macOS 和 Linux 终端安装与启动

准备 Rust 1.92 或更高版本、Cargo、C/C++ 编译工具和 Git。macOS 需要 Xcode Command Line Tools 和系统的 `sandbox-exec`。Linux 使用普通用户、systemd 用户服务、bubblewrap 和用户命名空间。Linux 的公网工具代理需要 Node.js。

```sh
git clone https://github.com/mushantech/Kea.git
cd Kea
./install.sh
export PATH="$HOME/.local/bin:$PATH"
kea doctor
kea web
```

安装位置为 `~/.local/bin/kea`。第一次在终端运行 `kea` 或 `kea web` 时，按提示选择协议、输入 API 地址和密钥。密钥输入时隐藏。Kea 请求供应商的 `/models` 接口。只找到一个模型时自动选中，找到多个时可以搜索，仅在拿不到列表时询问模型 ID。已知模型会自动补全参数。Messages 协议要求输出上限，只有自动查询仍缺失时才需要填写。运行 `kea init` 可以重新配置。

- `kea` 启动终端对话。输入 `/web` 可以在默认浏览器里打开当前对话，两个界面共享流式回复和停止操作。
- `kea web` 启动本机网页并打开默认浏览器。网页仅监听 `127.0.0.1`。可以使用 `--no-open` 只打印网址，使用 `--port 8091` 固定端口。保持终端运行，按 Ctrl+C 关闭服务。
- 网页中点击文件夹图标选择项目。侧栏可以新增、查找、重命名、归档和恢复对话。Linux 桌面选取目录需要 Zenity 或 KDialog。无桌面环境时使用 `kea web -w .`。
- 重新执行安装命令可以更新程序。已有配置和会话保留。可选的 `./install.sh --with-browser` 需要 Node.js 和 npm，会准备独立的 Node.js、npm 与浏览器运行时。Linux 还需要 `/usr/lib/chromium/chromium-headless-shell`。使用 `--bundle-rust` 可保存专用 Rust 工具链的副本。

## 聊天与权限

第一次打开时，主题跟随系统，桌面侧栏展开，思考强度为 `Auto`，macOS 和 Linux 的工具权限为 `Sandbox`，Windows 默认仅开启会话工具，可在聊天页选择本机 Git Bash 权限。模型由使用者配置。主题和侧栏状态保存在当前浏览器来源，想跨启动沿用时可固定端口。回复中按 Enter 或点 Steer，会直接发出一条用户补充消息。当前一批工具完成后，下一次主模型调用会看到补充内容。要等任务完成再另发一条，点 Queue。未发送的队列和草稿按会话保存在当前标签页，刷新或切回时队列暂停，点击 `Resume` 继续。关闭标签页前请先保存重要草稿。

点击底部进度环查看上下文用量、输出上限、费率和当前分支的估算费用。优先使用渠道返回的数值。缺少数据时按确切的型号匹配 [models.dev](https://models.dev) 和内置参考表。查询远程渠道的模型列表时可能匿名下载这份公共目录，本机缓存 24 小时。不会向目录发送渠道、密钥或模型 ID。回环服务只使用已有缓存和内置参考表。未知别名和价格不明的模型也能导入。没有窗口信息时显示未知，可以补充显示值。空闲时的上下文用量按保留的文本估算。

费用按每次完成的模型请求估算，包含复核、子调用、缓存和已知的长上下文分档。缺少报价或用量时不显示虚假的零费用。订阅渠道显示等效 API 成本。断流部分、模型检测和外部工具费用不计入会话估算，渠道实际账单可能不同。

网页的模型、思考强度、工作模式和权限位于输入框下方。终端用 `/` 或 Ctrl+P 打开菜单，`/model` 切换模型，`/effort` 调整思考强度，`/work` 切换工作模式，`/resume` 恢复最近一次中断或受阻的 Persistent 任务，Shift+Tab 或 `/permissions` 切换权限。Enter 发送，Ctrl+J 换行，Ctrl+O 展开工具记录，Esc 停止，`/exit` 退出。网页用 Shift+Enter 换行。运行中的任务结束或停止后再修改设置。

| 模式 | 文件和网络 | 电脑控制 |
| --- | --- | --- |
| Sandbox，默认 | 选定项目、个人聊天界面及工具目录，代理访问公开 HTTP 和 HTTPS | 独立浏览器 |
| Offline tools | 同样的文件范围，关闭工具联网，模型请求仍会发往配置的接口 | 本地页面预览 |
| Approve for me | Rust 本地处理常规检查和明确拒绝，复杂动作优先使用当前渠道的轻量模型 | 仅模型审核产生额外请求，可能误判 |
| Full access | 以本机用户执行 Bash，访问用户可读写的文件，直接联网 | 支持打开链接、截图、鼠标和键盘 |

Standard 模式在回答结束时停止。Persistent 模式会保存进度并复核任务结果，回答充分时结束，只有能指出原请求里尚未完成的具体要求时才会继续。重复尝试且没有新进展时暂停。检查受阻时可在聊天里点 Resume work。额外检查和继续执行可能消耗模型额度。退出应用后不会自动执行命令。

进入 Approve for me 或 Full access 时确认一次，同一会话发消息无需重复确认，退出后重置。回复详情和上下文用量面板会区分本地检查、权限审核和目标复核。本地检查不消耗审核 token。项目内容和模型指令无法自行切换权限。授权后，脚本有能力读写该系统用户可以访问的文件，包括个人配置。请只在信任任务和项目时开启。macOS 的桌面控制遵循系统授予终端的辅助功能及屏幕录制权限。Linux 的原生控制使用 X11、xdotool 和 ImageMagick 的 `import`。

问题、选中的上下文、工具结果及请求的截图会发送到模型接口。需要完全离线时，使用本地模型并选择 Offline tools。中断会停止任务，已完成的文件修改会保留。不要在提示词里放密钥。

桌面版打开 **Settings → Computer use → Run check** 即可运行本地自检，无需模型。可以让 Kea 在后台操作网页，或指定本机应用窗口。聊天会显示动作顺序和本地用时。详见[电脑控制和系统授权](docs/desktop.zh-CN.md#电脑控制)。

### 项目和模型命令

```sh
kea --workspace .
kea web --workspace . --session review
kea --workspace . --session review run 'Inspect the failing tests and explain the cause.'
kea --session review history
kea --session review context
kea sessions
kea models
kea --offline --json run 'Use Bash to calculate 237 * 18.'
```

未选择项目时，每个对话有独立的私有目录。`--workspace` 授予选中目录的读写权限，变更直接保留。默认项目会话按真实路径识别。继续命名项目会话时需要传相同的目录。原会话还在回答时，分支可以独立聊天。同一项目的 Bash 和浏览器工具依次执行，等待时可停止。切换对话不会停止后台任务。草稿保存在当前浏览器标签页中，刷新时恢复聊天和正在进行的输出。归档只隐藏对话。

| 协议 | 接口 | 认证 |
| --- | --- | --- |
| `chat` | Chat Completions | Bearer |
| `responses` | Responses | Bearer，流式传输，`store: false` |
| `messages` | Messages | x-api-key |
| `messages-bearer` | Messages 网关 | Bearer |

使用 HTTPS 的 API 根地址或完整端点。没有路径时默认添加 `/v1`。无密钥的 `--no-key` 仅支持回环地址。Chat 默认沿用供应商的输出设置。`--effort` 支持 `auto`、`low`、`medium`、`high`、`xhigh`、`max`。默认 `auto` 沿用模型设置。其他档位、思考摘要和工具调用取决于供应商支持。

```sh
kea init --provider chat --base-url "$MODEL_BASE_URL" --key-env MODEL_API_KEY
kea init --provider chat --base-url http://127.0.0.1:8080/v1 --no-key
```

自动化时可以用 `--model` 跳过查询。无交互输入时，优先保留接口中仍存在的当前模型，否则选择列表第一项。运行 `init --key-stdin` 可以从管道读取密钥。`--key-env` 仅保存环境变量名。直接输入的密钥会以明文保存到当前用户的私有 `config.json`，权限为 0600。新安装默认使用 `~/.local/share/kea`。升级时若只有旧版数据目录，则原地沿用，避免破坏项目路径绑定。可以设置绝对路径 `KEA_HOME` 分开配置、会话、工具和学习记录。

### 自己写工具

`bash` 可以直接执行脚本。`install_tool` 接收安装脚本以及 `project` 或 `global` 范围，Agent 可以自行选用包管理器、从源代码构建或写出可执行文件。没有预定工具清单。项目和全局工具会跨请求保留，沙箱和 Full access 的工具目录彼此独立。

| 脚本中的变量 | 用途 |
| --- | --- |
| `$KEA_PROJECT_TOOLS/bin` | 当前项目命令，优先查找 |
| `$KEA_GLOBAL_TOOLS/bin` | 当前本地配置的共享命令 |
| `$KEA_TOOLS` | 这次安装选定的根目录，默认项目级。npm 前缀和 Cargo 安装根目录指向这里 |
| `$KEA_SCRATCH` | 当前任务的临时文件 |
| `$KEA_UI` | 个人聊天前端和 Git 历史 |
| `$KEA_CONTEXT` | 可编辑的工作上下文 |
| `$KEA_HARNESS` | 供测试和演化的 Rust 工作副本 |

需要独立模型推理时，Agent 可在可信 Bash 调用中选择 `model: true`。脚本能将一段文本传给 `kea-model` 的标准输入，从标准输出获取回复。该入口仅在本次命令期间有效。它使用当前模型和思考设置，不自动传递历史、工具或 API Key。脚本自行组织分工、上下文及结果校验。每次调用都消耗模型额度。请避免为不受信任的安装脚本开启此选项。

普通 Bash 命令的单次超时为 120 秒，安装和带模型管道的命令为 900 秒。项目文件没有 16 MiB 的单文件写入上限。标准输出和错误流分别向模型返回前 32 KiB，完整结果可直接写到项目文件。隔离失效时会报错。磁盘、系统权限、内存和供应商额度依然适用。

### 会话、分支和上下文

在网页右上角点 `Context`，可以在两个视图之间切换。

- `Original record` 保留每次提交、回复、工具事件和旧版本。标记会区分仍在上下文中、已移出、被编辑替代和来源不确定的旧条目。被压缩的对话可能仍有摘要。
- `Working context` 在推理时显示最近一次主模型请求中的消息、系统说明和工具名，图片以占位符表示。结束后显示下轮将继承的问答和笔记。新请求的系统说明、用户输入和工具会在调用时组装。终端用 `kea history` 看原始记录，`kea context` 看已保存的工作记忆。

`Edit message` 打开消息编辑框。按 `Shift + Enter` 换行，点 `Reset` 恢复原文，点 `Save & send` 从该条消息之前重新生成。成功后聊天页只显示新路径，原来的回复、后续对话仍可在原始记录中查阅和分叉。失败或停止时保留旧路径和原工作记忆。编辑不会撤销已经发生的文件修改。普通草稿和编辑草稿在同一浏览器标签页内分别保存。

点击回复下方的 `Edit context` 或从 `Working context` 点击 `Edit`，可以改写保留的回复、添加笔记、移除条目。保存前可撤销移除，取消会放弃本次修改。改写的回复作为笔记供后续使用，原始记录会保留。

`Fork chat` 和原始记录里的 `Fork here` 共用同一个弹窗。确认分支起点并按需命名后，点 `Create fork` 复制到选定回复为止的历史与工作记忆。项目分支共享原文件夹，私有对话分支有独立空目录，均不继承 Full access。旧版本缺少逐轮快照时，页面会提示 `Partial context`，只带入能确认仍保留的早期问答。

Agent 可通过 `sessions` 工具管理当前本地配置下的会话，按需查询、创建、命名、分叉、归档或恢复。个人前端可通过 `window.kea.sessions` 开发会话管理、上下文选择与恢复功能。读取的对话可能随工具结果进入模型请求。只安装你信任的个人前端代码。详见[接口文档](src/ui/API.md)。

### 在聊天里打开项目文件

回复中的 `![图表](reports/chart.svg)` 直接显示图片，点击图片可在新标签页打开。`[表格](reports/results.csv)` 可查看文本和下载原文件。常用格式的行内代码文件名也可以点击。路径相对于当前会话的项目根目录，空格可以写成 `%20`。看不到新生成的图片时，可在文件写完后点 `Retry`。

无项目的会话只访问自己的工作目录。文件接口只读普通文件，不跟随符号链接或多重硬链接，也不读取隐藏路径和父目录。HTML 和代码以文本展示，SVG 作为图片加载。编辑文件可使用已获授权的 Bash 工具。

### 个人界面

`kea ui` 显示个人前端目录。Agent 可以直接更新这里的 HTML、CSS、JavaScript 和 SVG，并用 Git 管理版本。界面有变动时可点更新提示或顶栏刷新按钮，也可用 ⌘R 或 Ctrl+R。项目文件旁的文件夹按钮可以在 Finder 或资源管理器中定位文件。用 `kea web --builtin` 临时打开内置界面即可排查问题，个人文件不会被覆盖。默认使用[蓝色鹦鹉](src/ui/kea.svg)。可以直接在聊天里说“帮我把个人界面的 Kea 换成暖色金刚鹦鹉”，Agent 可从同一目录的 [kea-coral.svg](src/ui/kea-coral.svg) 更新图标。

`$KEA_UI/index.html` 可以离线预览同一套控件。预览使用示例数据。实际运行时，通过[前端接口](src/ui/API.md)读取会话、选择项目、切换模型和设置、增添顶栏按钮，或直接修改相应源文件。本地服务只处理访问校验、系统选择器、配置保存和数据传输。开启 Full access 会要求本人确认。Markdown 使用随包提供的 [Marked 17.0.1](src/ui/marked.LICENSE.md) 在本地解析。

## Harness 与递归改进

Kea 从[英文系统提示词](src/agent/prompt.md)、[实际运行的 Rust 策略](src/agent/harness/builtin.rs)、模型循环、Bash 和其他工具、上下文管理、评测和 Git 回退开始。每次调用主模型前都会运行策略。Agent 可以直接编辑 `$KEA_CONTEXT`，或通过 `$KEA_HARNESS/main.rs` 改变以后如何选取上下文、隐藏部分工具、调整溢出压缩比例和暂停 Persistent 继续执行。临时提示只用于本次任务。原始对话另存，已移除的工具参数和输出不会通过进度复核重新注入。上下文溢出时按整轮压缩并重试，不执行残缺的工具调用。

每次请求固定一个策略版本。新版本通过训练、留出、回归和重放后，从下一次请求开始生效。只加样例时可复用已经验证的优化器。修改 `improve.rs` 时，宿主用相同起点比较冻结和可自改的两个优化器。模型不能借此修改凭据、扩大权限或替换授权与评测逻辑。

```sh
kea harness history
kea harness export ./method
kea harness test ./method
kea harness evolve ./method --message 'Preserve failure details in summaries'
kea harness restore initial
```

编辑导出的 `main.rs` 和 `cases.json` 后再测试。`test` 只比较。没有可复现收益时，`test` 和 `evolve` 返回非零状态。可选的 `improve.rs` 可以改进下一代优化过程，宿主与冻结优化器做对照并重放结果。恢复指定 Git 版本会追加恢复记录。合成样例上的改善只说明这批样例有效。真实项目效果仍需后续任务和用户反馈验证。详见[实验设计](docs/learning.zh-CN.md)和[方法契约](src/agent/harness/README.md)。

## 升级与回退

从本仓库安装后，使用 `git pull --ff-only` 和 `./install.sh` 更新。先等正在运行的任务结束，保存草稿和个人界面的本地修改。关闭旧服务后重新运行 `kea web`，使用它显示的新地址。刷新旧进程的页面不会更新后端。

已有模型配置、项目、会话和个人界面 Git 历史保留。Kea 会按文件内容识别 0.2、0.3、0.4.x 和 0.5.0 的原版脚本与文档，仅在布局及相关文件未自定义时安装整套新版界面。原来的图标和其他个人文件保留。自定义页面可以逐项参照 `$KEA_UI/API.md` 迁移，或用 `kea web --builtin` 单独打开新界面。个人页面原先依赖外层工具栏时，可从内置页的 `index.html`、`workspace.js` 和 `workspace.css` 引入新版控件。

日志沿用原有外层结构。成功的提交附加工作记忆增量，编辑用稳定的消息 ID 选择分支。旧记录按需补足 ID。升级前结束正在运行的任务。回退时关闭新版服务，使用旧版程序与对应版本的个人前端，保留会话文件。0.2 能读取保留的工作记忆，但会按提交顺序展示全部版本。需要继续编辑分支时使用新版。

## 开发与验收

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked
python3 -B -m unittest discover -s tests -p 'test_*.py' -v
```

集成测试使用临时目录、本机模型接口替身和随机测试凭据。浏览器验收需要可用的 Playwright 和 Chromium。用 `./install.sh --with-browser` 安装后，将 `RUNTIME` 指向安装目录下的 `runtime`。

```sh
RUNTIME="$HOME/.local/share/kea/runtime"
NODE_PATH="$RUNTIME/web/node_modules" PLAYWRIGHT_BROWSERS_PATH="$RUNTIME/browsers" node tests/web.cjs
```

若 Chromium 使用系统路径，可以设置 `KEA_CHROMIUM`。用 `KEA_TEST_BIN` 指定待测可执行文件。Rust 库入口在 [src/lib.rs](src/lib.rs)。
