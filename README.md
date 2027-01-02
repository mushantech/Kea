<p align="center"><img src="src/ui/kea.svg" width="144" alt="Kea, a blue parakeet"></p>

# Kea

English · [简体中文](README.zh-CN.md)

Kea is a local, general-purpose agent built in Rust. Ask a question, open a folder, or give it a project that takes several sessions. It can run Bash, use Git, install or write tools, operate a browser and change its own chat interface.

**The agent can edit its working context and the Rust policy that runs before each model call.** It starts with a [small runnable harness](src/agent/harness/builtin.rs). It can test a change, activate it for the next request and reuse or improve the optimizer itself. The original conversation and previous policy revisions remain available.

[Desktop setup](docs/desktop.md) · [How learning works](docs/learning.md) · [Model checks](docs/model-quality.md) · [Workspace API](src/ui/API.md)

## Get started

**Desktop** supports Apple silicon, Intel Macs and 64-bit Windows. Open a trusted installer or [build one from source](docs/desktop.md#build-and-verify). On first launch, select the CC Switch channels you want to import, sign in with ChatGPT or Claude Platform, or add a custom API. Use the gear next to a channel to inspect its limits and pricing. Choose **Start chatting**.

**Terminal and browser** on macOS and Linux require Rust 1.92 or later, Cargo, Git and a C/C++ toolchain. macOS uses Xcode Command Line Tools and the system sandbox. Linux uses an ordinary user account, systemd user services, bubblewrap and user namespaces. The public web proxy on Linux requires Node.js.

```sh
git clone https://github.com/mushantech/Kea.git
cd Kea
./install.sh
export PATH="$HOME/.local/bin:$PATH"
kea doctor
kea web
```

The first interactive launch asks for a protocol, endpoint and key. Kea fetches `/models` and offers a searchable list. It asks for an ID only if listing fails. Run `kea init` to change providers.

- `kea` opens the terminal chat. Use `/web` to open the same conversation in the browser. Both views share the stream and stop button.
- `kea web` opens the default browser and listens on `127.0.0.1`. Use `--no-open` to print the URL or `--port 8091` to choose a port. Keep the service running until you finish.
- Choose a project with the folder button or use `kea web -w .`. A chat without a project gets a private directory. Linux folder selection uses Zenity or KDialog.
- `./install.sh --with-browser` prepares Node.js, npm and browser tools. It requires Node.js and npm on the build machine. Linux also needs `/usr/lib/chromium/chromium-headless-shell`. Use `--bundle-rust` for a dedicated toolchain copy.

## Work on a project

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

Files in a selected project change in place. Reopen a named project session with the same folder. A fork can chat while its parent is responding. Bash and browser tools sharing a project run one at a time. Stop a waiting turn to cancel it. Switching chats leaves running tasks active.

The sidebar holds projects, active chats and **Archived**. **Settings** is at the bottom. The row below the composer holds the project picker, context meter, model, reasoning effort, work mode and permissions. In the terminal, use `/` or Ctrl+P to open the menu. Use `/model`, `/effort`, `/work`, `/permissions` or `/resume`. Enter sends, Ctrl+J inserts a newline, Ctrl+O expands tools and Esc stops. In the browser use Shift+Enter for a newline.

During a reply, **Enter** or **Steer** sends a correction into the running task. It appears in the thread right away. The agent receives it on the next main model call, after any current tool batch. **Queue** saves a separate request for later. Reloading pauses the queue and restores drafts. Use the header refresh button or the **Interface updated** banner to load an edited UI. Click the folder icon beside a project file to reveal it in Finder or File Explorer.

**Standard** finishes when the model answers. **Persistent** asks a separate tool-free call to check the goal against the proposed answer, retained context and action receipts. A sufficient answer ends the task. Continuing requires a concrete missing result tied to the user's words. Repeated attempts without progress pause for review. **Resume work** reopens an interrupted or blocked task. Review and continuation use model credits. Reasoning effort is an independent model setting.

Kea retries a transient model connection failure up to five times. It retries the model step and keeps previously completed tool calls intact. Partial tool arguments never run. Inspect any external side effects before resuming a task after a crash. [Recovery details](docs/desktop.md#recovery) cover drafts, reconnects and restarts.

## Choose permissions

| Mode | Access | When to use it |
| --- | --- | --- |
| Sandbox | Selected project, personal UI and tool directories, public HTTP and HTTPS through a proxy | Ordinary projects on macOS or Linux |
| Offline tools | Same local scope with tool networking disabled | Local files and tests. The model connection stays active |
| Approve for me | Rust handles routine checks and clear denials locally. Uncertain actions can use a lighter model on your channel | Trusted work where you want an extra check |
| Full access | Local Bash as your OS user, direct networking and desktop control | Trusted projects that need your local environment |

Approve for me and Full access ask for confirmation when you enter the mode. Subsequent messages in that chat use the selected mode until you change it or exit. Approved commands run as your OS user. Model reviews can make mistakes. Local actions can read personal files and credentials available to your OS account. Project files, learned policies and model responses cannot grant permissions. macOS desktop input and capture depend on Accessibility and Screen Recording permissions. Linux uses X11, xdotool and ImageMagick.

On desktop, try **Settings → Computer use → Run check** without a model. Ask Kea to work in a temporary background browser or a specific native app. Chat shows the steps and local execution time. See [computer use and OS permissions](docs/desktop.md#computer-use).

On Windows the installer includes Git Bash for the two local modes. The initial mode is chat only unless an isolated environment is available. Offline Bash and Rust policy evaluation require the [optional WSL2 setup](docs/desktop.md#local-tools).

Your provider receives the request, selected working context, tool outputs and any requested screenshots. Use a local provider with Offline tools for offline work. Keep credentials out of prompts.

## Connect a model

| Provider | Protocol | Authentication |
| --- | --- | --- |
| `chat` | Chat Completions | Bearer |
| `responses` | Streaming Responses with `store: false` | Bearer |
| `messages` | Messages | x-api-key |
| `messages-bearer` | Messages gateway | Bearer |

Use an HTTPS base URL or full endpoint. Kea adds `/v1` when the path is empty. Loopback providers can use HTTP and `--no-key`. Use `--model` to supply an ID explicitly in a script. Without an interactive terminal, Kea keeps the current model when listed and otherwise selects the first result.

```sh
kea init --provider chat --base-url "$MODEL_BASE_URL" --key-env MODEL_API_KEY
kea init --provider chat --base-url http://127.0.0.1:8080/v1 --no-key
```

The desktop app uses OS-protected storage. In the CLI, `--key-env` stores an environment variable name. A key entered interactively or via `--key-stdin` is stored in the current user's private `config.json` as plain text. New installations use `~/.local/share/kea` on macOS and Linux. Older installations can retain their existing data directory. Set `KEA_HOME` to an absolute path for a separate profile.

### Limits and estimates

Kea prefers the channel's values for each model. When a remote listing lacks metadata, Kea can anonymously fetch the [models.dev directory](https://github.com/anomalyco/models.dev). It sends the same public request for every channel, without the selected model ID, API address or credentials. A 24-hour cache and a small built-in reference cover offline use. Loopback connections and explicit manual lookups use local reference data only.

A private alias or an unknown price can still be imported. Only missing limits are editable in channel settings. Messages requires an output limit. Unknown optional values can stay blank. The CLI accepts `--context-window` and `--max-output`. Each model keeps its own limits. A context window and an output ceiling are separate values.

The reply details separate local checks, model permission reviews and Persistent goal checks. Local checks consume no review tokens. Open the context meter for the active rates and estimated cost of completed replies on this branch. Kea prices each reported call separately, including cache usage, long-input tiers, reviews and delegated calls. Unknown rates or missing usage leave the estimate unavailable. Subscription use appears as an API equivalent. Interrupted streams, diagnostics and external services can cost extra. Your provider's bill is authoritative.

## Manage context and history

- **Original record** keeps submissions, replies, tool events, superseded branches and receipts. Archiving hides a conversation. It remains recoverable.
- **Working context** shows the latest main model input during inference, including system instructions, messages and available tool names. Images use placeholders. At rest it shows the exchanges and notes carried into the next request. Select **Edit context** to remove, reorder or annotate items. An automatic summary may retain some information from older turns.
- **Edit message** creates a replacement path after a successful reply. Failure preserves the current path. A fork takes the selected prefix and its saved context. Project forks share files and private forks get fresh directories. Neither operation undoes file changes.
- **Project files** in Markdown open directly from chat. Relative images render inline and CSV files can be downloaded. The read bridge serves ordinary files under the current project. It rejects hidden paths, parent traversal and links. Use authorized tools for writes.

The agent can use `sessions` to create, inspect, fork, rename, archive and restore local chats. It can edit `$KEA_CONTEXT` with Bash during a request. The host keeps complete tool exchanges together and handles overflow by summarizing older material. Original history stays separate.

## Build tools and change the interface

The agent chooses what to install or build. `install_tool` accepts a Bash script and a `project` or `global` scope. Commands persist between sessions. Sandbox and local-user tools have separate roots.

| Location | Purpose |
| --- | --- |
| `$KEA_PROJECT_TOOLS/bin` | Project commands, first in the lookup order |
| `$KEA_GLOBAL_TOOLS/bin` | Shared commands in this profile |
| `$KEA_TOOLS` | Selected installation root for this call, including npm and Cargo |
| `$KEA_SCRATCH` | Temporary build files for this task |
| `$KEA_UI` | Personal HTML, CSS, JavaScript, SVG and Git history |
| `$KEA_CONTEXT` | Editable working context |
| `$KEA_HARNESS` | Rust policy checkout, examples and runtime contract |

For a trusted Bash call, `model: true` enables `kea-model` for the duration of the command. A program sends a prompt on stdin and reads text on stdout. Each call uses the selected model without inheriting history, tools or credentials. The program can define its own roles, handoffs and verification. Avoid enabling this for untrusted installers.

Ordinary Bash calls time out after 120 seconds. Installations and calls with the model pipe get 900 seconds. Each output stream returns up to 32 KiB to the model. Write larger results to files.

Run `kea ui` to find your personal workspace. The agent can change the full chat page, including the header and sidebar, and commit edits to its own UI repository. Reload to apply them. Try `kea web --builtin` to recover or compare with the bundled page. See the [workspace API](src/ui/API.md), [blue parakeet](src/ui/kea.svg) and [coral macaw](src/ui/kea-coral.svg).

## Improve the harness

The [English instructions](src/agent/prompt.md) define the small execution loop. The [initial Rust policy](src/agent/harness/builtin.rs) runs before every main call. A tested replacement can select and reorder working items, hide tools, adjust overflow handling, carry a temporary cue between steps and pause a continuation. It cannot grant access, read provider credentials or replace the evaluator.

```sh
kea harness history
kea harness export ./policy
# Edit the exported Rust sources and cases.json
kea harness test ./policy
kea harness evolve ./policy --message 'Track progress across working context edits'
kea harness restore initial
```

The host checks fresh training and holdout gains, prior regressions and replay. It can reuse an accepted optimizer on new examples or compare a self-modifying optimizer against a frozen control. Revisions take effect on the next request. Results on self-authored cases are limited evidence. Verify the change on new tasks, collect user feedback and restore an earlier revision if it performs worse. See the [evaluation protocol](docs/learning.md) and [agent contract](src/agent/harness/README.md).

## Upgrade or roll back

Finish running tasks and save drafts first. For a source installation use `git pull --ff-only` and rerun the installer. Restart the service. Reloading a tab keeps the old process. Kea upgrades recognized stock UI files together and preserves customized files. Use `--builtin` if an older custom workspace needs manual migration.

To roll back, stop the service, reinstall the trusted previous build and select a compatible UI revision. Restore a compatible harness revision before opening the profile in an older build. Keep a private backup of the profile. The original records and user projects are independent of the installer.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked
python3 -B -m unittest discover -s tests -p 'test_*.py' -v
```

The integration suite uses temporary profiles and a loopback provider. The browser suite requires Playwright and Chromium. After `./install.sh --with-browser`, set `RUNTIME` to the installed runtime directory.

```sh
RUNTIME="$HOME/.local/share/kea/runtime"
NODE_PATH="$RUNTIME/web/node_modules" PLAYWRIGHT_BROWSERS_PATH="$RUNTIME/browsers" node tests/web.cjs
```

Use `KEA_CHROMIUM` for a system browser and `KEA_TEST_BIN` for a specific executable. The library entry point is [src/lib.rs](src/lib.rs). See [desktop verification](docs/desktop.md#build-and-verify) for installer tests and [model diagnostics](docs/model-quality.md) for offline scoring tests.
