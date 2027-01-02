# Kea Desktop

English · [简体中文](desktop.zh-CN.md) · [Home](../README.md)

## Install

| Computer | Package | Installation |
| --- | --- | --- |
| Apple silicon Mac | `Kea-0.7.1-mac-arm64.dmg` | Open the disk image, drag Kea to Applications and launch the installed copy |
| Intel Mac | `Kea-0.7.1-mac-x64.dmg` | Use the Intel disk image and drag Kea to Applications |
| Windows x64 | `Kea-0.7.1-windows-x64.exe` | Run the per-user installer and open the Kea shortcut |

These are the [build outputs](#build-and-verify). A source checkout does not contain binaries. The app includes a Rust service, Anthropic CLI and offline fingerprint reference assets. The Windows installer includes Git Bash. The Mac build includes the input helper.

Use a trusted package and check its SHA-256 digest. A preview build may have an ad hoc macOS signature or no Windows publisher signature. Gatekeeper and SmartScreen can warn about it. Keep OS protections enabled.

## First launch

1. Check the destination host for each detected CC Switch channel. Select the channels you want, then choose **Import selected**. Detection reads the local SQLite database or legacy configuration without model requests. Import copies only selected channels. Reimport after credentials change.
2. Alternatively, use **Continue with ChatGPT**, **Sign in with Claude** or **Custom API**. Custom APIs accept Chat Completions, Responses and Messages, including gateways with Bearer authentication. Remote endpoints require HTTPS. Loopback endpoints allow HTTP and an empty key.
3. Select a channel and open its gear to inspect the detected models. A single model can be used immediately. If listing fails, check the URL and credentials, retry or enter a model ID.
4. Choose **Start chatting**. Open a folder in the composer, start a chat in the sidebar or restore an archived conversation. Open **Settings** at the bottom left, with ⌘+, on macOS or Ctrl+, on Windows.

### Model details

The channel supplies the primary limits and rates. Missing fields can be filled by exact model name using an anonymous download of the [models.dev catalog](https://models.dev) during remote discovery. Requests to this directory contain no provider URL, channel identifier, model ID, credentials or messages. The last good catalog is cached locally. Refreshing a remote list can update a cache older than a day. The built-in reference also works offline.

Only missing limits appear as inputs. A model that lacks pricing can be selected without a price. Private aliases are supported. A Messages channel needs an output token limit before sending. Other protocols allow unknown limits to remain empty. Manual values are specific to the selected channel and model. A newly reported value takes priority.

The context ring opens the latest window, estimated usage, active rates and cost of completed replies on this branch. At idle, usage is an approximation of retained text. During generation a provider can report a more precise count. Usage, cache pricing, subscription terms, tier thresholds and routing affect actual charges. Stored estimates retain their original rates when you switch models. Model checks are separate from conversation estimates.

## Accounts and privacy

- [ChatGPT sign-in](https://developers.openai.com/siwc/token-sharing-open-source/) opens the system browser. The client uses a local callback, state, PKCE, signed token verification and a host-specific client registration. Account eligibility and approval to share plan usage are required. Choose **Manage ChatGPT usage** to inspect plan usage. A sign-in alone may still require consent.
- Claude sign-in uses the [Anthropic CLI](https://github.com/anthropics/anthropic-cli) and a Claude Platform API workspace. This consumes workspace API credits. A Claude chat subscription alone does not provide those credits. Kea does not import Claude Code sessions.
- The system credential service protects the desktop channel file `channels.v1`. The desktop host supplies the active connection to the service over a private pipe. Personal UI code and tool environments do not receive a key from this pipe. A program you allow to run as your OS user has that user's access.
- Use **Disconnect** to remove local account tokens. Kea can retain ChatGPT client registration and an account identifier for reconnecting. **Forget** removes the local identity too. If revocation fails, check the provider's connected apps. Before switching, make sure the new channel is allowed to receive this conversation's working context.
- Desktop channels and terminal `kea init` credentials are configured separately. By default, conversations, projects, personal UI and learned policies share the local Kea profile. Keep private backups. Avoid sharing a profile between people.

## Local tools

| Mode | Behavior |
| --- | --- |
| Sandbox | Project, UI and tool directories. Public web requests run through a scoped proxy where supported |
| Offline tools | Local tool isolation with no general network. The configured model remains reachable |
| Approve for me | Rust checks the proposed action locally. Ambiguous actions get a tool-free model review on the active channel |
| Full access | Local commands, network and desktop operations run with the current OS user's access |

Choose permissions below the composer. Confirm when entering either local mode. Sending a message, a correction or an explicitly queued follow-up does not prompt again. Leaving the mode, restarting or forking does not carry over that grant. Enable local access only for trusted work.

**Approve for me** can run literal commands such as `pwd`, `ls -la` and `cat report.txt | head -n 5` without a model review. It uses system utilities for these commands and refuses clear risks such as file removal, forced resets and direct credential reads. It checks the entire batch. Unknown programs, redirection, writes and most desktop input require review. Model reviews can misjudge an action. Use isolation for untrusted code.

Kea considers chat models on the current channel. It compares estimated costs for the proposed review and uses size hints to resolve ties or missing prices. It skips known price increases and models flagged as risky. The reviewer sees the current request, project path, exact proposal and up to four short retained user messages to resolve references. For input in a background browser, the reviewer also receives the site's origin and short labels for the proposed targets. Kea rechecks the page and targets before dispatch. The reviewer gets no tools, page body, screenshots or existing field values. The proposal itself can include text to type. When a light model is unavailable or temporarily rate limited, Kea temporarily skips that model and tries the next eligible reviewer once. This may be the selected model. A denial, invalid verdict, authorization failure or hard quota error cannot authorize a retry with another model. The selected chat model stays unchanged.

Hover over reply details for local checks, permission reviews and goal checks. The context meter also totals these checks on the visible branch. A local check spends zero review tokens. Review counts include unavailable attempts. Token counts are shown when reported. The estimated total already includes completed reviews at their own rates.

**macOS** uses the system sandbox by default. Git needs the command line tools. For Rust policy evaluation install Rust and Xcode Command Line Tools. The app can find rustup under `~/.cargo/bin` even when launched from Finder. Isolated Bash can use the Python framework supplied by Apple's developer tools if available. Desktop control may require Accessibility and Screen Recording permission.

**Windows** starts in chat-only mode without an isolated environment. Choose either local mode to run the bundled Git Bash. A trusted WSL2 distribution is optional for offline Bash and required for isolated Rust policy evaluation. Set `KEA_WSL_DISTRO` to the installed distribution name before launching Kea. Use a non-root default user, disable Windows interop and install GNU tools, Git, a Linux Rust toolchain and bubblewrap with `--disable-userns`. User namespaces must be available. An unavailable sandbox stops the action. The model pipe is available to local Git Bash and is currently unavailable inside the WSL sandbox.

## Computer use

Open **Settings → Computer use → Run check**. Kea opens a hidden sample page, fills a field, chooses an option and confirms exactly one submission. The check captures only that page. It works before you connect a model. The two timings separate startup from the three actions and capture.

In chat, select **Approve for me** or **Full access** and describe the target and outcome. For example, ask Kea to open a local test page in its background browser, complete the fields and report the reference shown after submission. In **Approve for me**, the reviewer sees a whole proposed batch before any of its steps run.

- **Background browser** runs inside the desktop app. Each task gets a temporary browser session without your personal cookies or Kea's settings bridge. Kea can use visible labels and controls, including open web components and single-choice menus. For a canvas it can request a screenshot and use coordinates. The browser closes when the task ends or is cancelled. It blocks popups, downloads, native file dialogs and access to the local Kea service. Use a native window for an existing signed-in session.
- **Desktop apps** on macOS and Windows support window discovery, window-relative screenshots, accessible controls and keyboard or pointer input. Ask for a specific app or window. Native keyboard and pointer actions may bring it to the foreground and move your pointer. Avoid using the same window during input. Some apps do not expose accessible controls or permit capture. A failed single-window capture never falls back to the full screen.
- **Permissions** on macOS belong to the launching app. Enable Accessibility for input and Screen Recording for captures in System Settings, then reopen Kea and choose **Recheck**. For the CLI grant access to the terminal. On Windows keep the desktop unlocked. Higher-privilege windows can reject input.

The `computer` tool accepts up to 24 steps per batch. It can return visible controls or one final screenshot with the result. Use `browse` with an HTTP(S) URL in `value`, then `window: "web"` to operate the same page during the task. For a native app, use `windows` with the app name in `value`, then `observe` with a returned window token. Use `press` and `fill` with the observed element identifiers. Coordinates match the screenshot dimensions. Verify the effect after navigation or interruption before trying again.

The chat shows local elapsed time and completed actions. This excludes model latency and approval. A dispatched action alone cannot confirm that a site accepted a change. Text observations can enter the conversation. Requested screenshots go to the selected model and are omitted from the saved conversation. Keep sensitive content outside the target and avoid full-screen captures.

## During a reply

- Press **Enter** or click **Steer** to add a message to the running turn. The host saves the message before acknowledging it. It appears immediately and reaches the agent on its next call. If the service exits in between, the correction remains in the interrupted transcript and is included when you resume. An in-flight action can still finish. Use **Stop** to interrupt it.
- Choose **Queue** for a separate request. Restored queues start paused. A fork shares the selected project and can chat independently. Concurrent Bash and browser operations in the same project wait their turn. A waiting operation can be cancelled.
- Use the folder button beside a file to select it in Finder or File Explorer. Use the header refresh button, **⌘R** or **Ctrl+R** to load a personal UI change. The **Interface updated** banner also offers **Refresh** or **Later**. A refresh reconnects to the same task. Reopen the app to load a new native build.

## Work and learning

**Standard** ends at the model's answer. **Persistent** asks a separate call to review progress. The reviewer sees the current goal, candidate answer, a short excerpt of retained working memory and recent action receipts. A removed tool observation leaves status and an optional reference to a literal command in the current goal. Its parameters and result are excluded. A sufficient answer ends the task. A continuation must identify an exact, unmet part of the request. Repeating the same gap or answer without new evidence pauses work. A real dependency can require user input. Inspect the last result before choosing **Resume work**.

Kea sizes its rolling checkpoint by data volume. It shortens older verbose results before dropping old receipts. The action count can outlast the detailed evidence. A crash between starting a command and receiving the result can leave an unknown outcome. Check the files before resuming. Kea cannot guarantee exactly-once delivery for arbitrary external effects. Quit the application to stop all active conversations.

**Settings → Model checks** runs optional diagnostics. **Learning** controls whether an evaluation may activate a new Rust revision. The default pauses adoption after a low reasoning score or an accepted fingerprint mismatch. The stricter setting requires a passing reasoning check at this effort. Switching the guard off leaves the host's replay and regression gates in place. See [model diagnostics](model-quality.md) and [the Rust policy](learning.md).

## Recovery

- A transient network failure, a busy service or a temporary rate limit triggers up to five retries of the interrupted model step, with roughly 1, 2, 4, 8 and 16 seconds of backoff plus jitter. The app respects a provider's retry delay. A wait over five minutes stops the attempt. Authentication problems, exhausted quota and invalid requests require intervention.
- Stop a countdown, or use **Retry now** if the provider has allowed an immediate retry. Expand the interrupted response to see partial text. Incomplete tool calls are discarded. A provider may have billed the interrupted stream.
- Chat streams send heartbeats every 15 seconds. After 45 seconds without data the client reconnects and restores a snapshot. An uncertain submission uses its original operation ID to confirm delivery. Changing chats or settings stops automatic resubmission.
- Desktop remembers the latest chat, appearance, drafts, edits and queued messages using OS-protected storage. If protected storage is unavailable, copy any important unsent draft before quitting. Browser-only drafts live in the current tab.
- The desktop host attempts to recover an unexpected service exit up to three times in a minute. The queue resumes in a paused state, local privileges reset, and the user can inspect the last result before choosing **Resume work**.

## Build and verify

Use Node.js 24, npm, Rust stable and the platform build tools. macOS needs Xcode Command Line Tools. Windows needs Visual Studio C++ tools and the Windows SDK. From the repository root run

```sh
cargo build --release --locked
cd desktop
npm ci --ignore-scripts --no-audit --no-fund
npm test
npm run dist
```

Packaging runs a locked Cargo build and copies the executable reported by Cargo for that invocation. Use a native host for release validation. Cross-packaging from a Mac also requires the target toolchain and linker. For example, `npm run dist -- darwin-x64` uses `x86_64-apple-darwin` on Apple silicon. The Windows cross target is `x86_64-pc-windows-gnullvm`. A failed cross-build stops packaging even if an older executable is still in the staging directory.

Packages and checksums appear under `.cache/desktop/dist/`. The build verifies pinned Electron, Anthropic CLI, PortableGit and ModelTrace assets. Production signing uses `KEA_MAC_IDENTITY` and the builder's Apple notarization credentials, or Windows signing variables such as `WIN_CSC_LINK`. Keep certificates and credentials outside the repository.

On macOS, `npm run verify` mounts and checks the disk image, copies the app to a temporary location, tests launch against a loopback provider, interrupts a stream, exercises Bash, approvals, model settings and checks, then relaunches with the same disposable profile. Windows silent install and uninstall run only on a disposable hosted runner. See [desktop.yml](../.github/workflows/desktop.yml).

To roll back, quit Kea and reinstall a trusted previous build. Keep your profile and any customized UI files. Uninstalling on Windows leaves personal data in place.
