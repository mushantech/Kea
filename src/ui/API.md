# Kea workspace API · 0.7.1

Edit the entire workspace in `$KEA_UI`, including the sidebar, header, chat, dialogs, composer and settings. Inspect the current files and Git changes first. Commit only the intended edits in this directory. Reload to apply them. Run `kea web --builtin` or open `/?builtin` on the local server to recover without replacing personal files.

Load `bridge.js` before your code. Use `window.kea` for live operations. The parent handles authentication, OS dialogs and persistence. Only load code you trust with this profile's conversations and project files. Render all model and tool output as untrusted data. Never embed an API key or a local transport token.

## Layout and settings

Use the browser tool with path `"$KEA_UI/index.html"` to preview the full layout. `kea.preview` is true when the page runs by itself. It uses a sample project and model. Check the actual alignment in the preview, then verify live operations in `kea web`. Preview mode has no live files, credentials or sessions.

- `index.html` and `workspace.css` define the header `#topbar`, sidebar `#side`, composer `#composer` and settings row `#toolbar`. The theme control `#theme-switch` sits immediately before `#showMemory`. The project chooser `#folder`, context ring `#meter` and model control `#model` are ordinary elements in the same document.
- `workspace.js` binds model, effort, work mode and access controls. `sidebar.js` manages projects, drafts and chats. `inspector.js` shows the two context views. `metrics.js`, `turns.js` and `workflow.js` manage the meter, turn actions and follow-ups. You can replace these modules or modify their markup directly.
- The editable dialogs are native `<dialog>` elements in `index.html` with shared styles in `editors.css`. `turns.js` owns `#turnEditor` and its independent revision draft. `workflow.js` stages working-context changes in `#memory` until the user saves. Both fork buttons open `#forkEditor` in `fork.js`. It keeps the child ID returned by `fork()` so retrying a failed `rename()` or `open()` does not create a second chat.
- Bind a user click to `await kea.ui.refresh()` to reload the current workspace. The host also shows a dismissible update notice after personal source changes. Rebuild the thread and restore the composer from the next snapshot.
- `kea.ui.subscribe(fn)` returns an unsubscribe function. The `workspace` event contains `session, items, drafts, preferences`. Drafts here are session IDs. The `inspect` and `search` events request a panel. Use `kea.ui.preference('theme', 'system')` with `system`, `light` or `dark` and `kea.ui.preference('sidebar', 'closed')` with `open` or `closed`. Render the acknowledged preference from the workspace event.
- `await kea.settings.models()` returns the channel's sanitized list of `{id, max_output, context_window?, display_name?, efforts?, max_output_source?, context_window_source?, pricing?}`. A missing or null value means unknown. Sources are `provider`, `catalog`, `bundled` and `manual`. Never substitute the output limit for the context window.
- The active settings and snapshots use `contextWindow`, `maxOutput`, `contextWindowSource`, `maxOutputSource`, `pricing` and optionally `subscription`. A desktop channel with `requiresOutput` needs an output value before selection. Open Settings for any model in that channel that lacks one. Discard metadata from the previous model when changing selection.
- `pricing` holds USD reference rates per million tokens. It contains `source, input, output`, optional `cache_read, cache_write, cache_write_1h` and optional `tiers`. Each tier has the same rate fields plus its exclusive input threshold `above`. A gateway may charge a different rate. Display subscription prices as API equivalents.
- Open the native channel and diagnostic window with `await kea.settings.open()`. Browser-only hosts return `{desktop: false}` for a local chat settings dialog. For desktop snapshots, `channel` is a label, `channelId` is a local identifier, `supportedEfforts` is optional, and `harnessGuarded` indicates paused method activation. Connections and credentials belong to the local host. Keep them out of personal UI files and messages.
- Use `kea.settings.setWork('standard' | 'persistent')` to change execution policy. Persistent checks a goal against recent evidence and may continue with additional calls. Effort is independent. Show the `review` purpose and the `approval` or `checkpoint` decision and reason. For the latest interrupted or failed Persistent entry, or one with `stats.outcome` of `blocked`, `paused` or `unverified`, call `kea.sessions.resume(entry.id, operation)`. Reuse the same operation ID when confirming delivery. A resume reuses the goal, never a permission grant.
- From a user action, call `kea.settings.selectModel(id)`, `kea.settings.setEffort(level)` or `kea.settings.setAccess(mode)`. Use `auto, low, medium, high, xhigh, max` for effort and `sandbox, offline, approve, full` for access. Wait for the `settings` event to update labels. The host confirms entry into Approve for me or Full access once per mode change. Local approvals use Rust rules. Ambiguous proposals can use a smaller reviewer on the same channel. The `approval` event includes `source` (`local` or `model`), `model`, `allowed` and `reason`. A `review` event with `purpose: 'permission'` reports the model and optional `fallback`. Goal checks use `purpose: 'completion'`. An isolatedShell value of none means the sandbox is chat only on this device. An isolatedShell value of wsl means offline WSL2. Finish or stop a running task before changing these settings.
- Call `await kea.projects.choose({carry: true})` on click to open the OS folder chooser. Cancellation returns null. Success returns the destination chat and then navigates. The carry flag can move an unsent draft to a newly created chat with an empty composer.

Append an action to `#headerActions` from a deferred script. The helper returns a normal button that you can move, restyle or remove.

```js
kea.ui.addHeaderButton({
  id: 'reviewHistory',
  label: 'History',
  onClick: () => kea.sessions.inspect('original')
})
```

## Project files

Use a plain relative path with the API, including literal spaces. In Markdown use `![Chart](reports/weekly%20chart.svg)` or `[Results](reports/totals.csv)`. The built-in renderer also recognizes common filenames inside inline code spans. Fenced code and tool logs remain text.

| Method | Result |
| --- | --- |
| `await kea.files.read(path)` | A browser `File` scoped to the current conversation's bound project or private working directory. Use `file.text()`, `file.arrayBuffer()` or `URL.createObjectURL(file)`. |
| `await kea.files.open(path)` | On click, opens a new viewer tab. Images, audio and video use media elements. Text is rendered literally. Binary files can be downloaded. |
| `await kea.files.reveal(path)` | On click, asks Finder or File Explorer to select a current project file. `{requested: true}` means the native request was dispatched. Linux uses the file manager service. |
| `await kea.files.download(path)` | On click, starts a download of the original bytes with the original basename. |

Open and download return `{name, size, type}` when the browser receives the file. The user may still cancel a download. Keep errors visible with a retry action for missing or unfinished files. Do not execute project markup or attach it as HTML. Revoke temporary object URLs when finished. Paths cannot choose another root, traverse parents, follow links, or open hidden files. Use the authorized project tools for writes.

## Conversations

All calls below return promises unless marked synchronous. An omitted session means the displayed chat. Always use IDs returned by the host. Keep an operation ID across retries and generate a new one when the input changes.

```js
const s = window.kea.sessions
const {items} = await s.list()
const chat = await s.read()
const original = await s.history()
const working = await s.context()
```

| Method | Result or effect |
| --- | --- |
| `list()` | `{initial, items}`. Each row has `id, title, workspace, archived, active, updated` and optional `fork` with `session, at, partialContext`. |
| `read(session?)` | Active branch snapshot. `history` holds submitted turns and `active` is a request ID or null. |
| `history(session?)` | `history` contains the complete original journal, including superseded replies, public events, failures and context change receipts. `path` holds active branch IDs in order. |
| `create({parent, operation} = {})` | Returns `{id}`. A private chat has a new folder. Passing a parent session ID reuses its project folder with empty history. |
| `open(id)` | Selects the chat after returning its ID. This replaces the frame. Save drafts before navigating. |
| `rename(id, title)` | Change the label. |
| `archive(id)`, `restore(id)` | Reversible removal and restoration. An archived chat retains the journal and memory. Restore before reading or opening it. |
| `fork({at, session, operation})` | Returns `{id, fork}`. Copies the saved prefix through the selected turn with its working context. No model call is made. A project fork shares files and can accept messages while the parent is running. A `projectWait` event means a tool is waiting for the shared folder. Stop cancels that wait. A private fork starts with a separate directory. Full access is never copied. |
| `edit({at, head, text, operation})` | Revises a user request in the current chat and regenerates from its parent. Use the last visible turn ID when editing began as `head`. A changed head is a conflict. A new snapshot replaces the rendered branch. The old suffix stays in `history()`. Failed or cancelled generations leave the earlier branch and memory intact. |
| `operationId()` | Synchronous helper returning a fresh 32-digit hex ID. `operation` is optional on creation, fork, edit and context changes. |
| `draftEdit({at, head, text, operation})` | Saves a separate revision draft for this chat. Pass null to clear. The current snapshot includes `editDraft`. |

```js
// From a button handler, using a saved turn's ID.
const child = await s.fork({at: turn.id})
await s.open(child.id)
```

For edits, capture `head` and `at` when opening the editor. Call `s.edit({at, head, text, operation})` directly from the user's submit action. An `accepted` receipt confirms admission only. Wait for `completed` or `error`. Preserve drafts on rejection. Never append correction instructions or flatten a fork into a text prompt.

## Working context

- `context(session?)` returns `mode, messages, items, sources`. An exchange contains `request, answer` and, when known, `source` (the original turn ID). A note has `text`. `sources` follows item order and may contain null. Compare with `history().path` to mark superseded turns, retained exchanges and omitted turns. A summary can still contain information from omitted exchanges. `unlinked` marks uncertain legacy sources.
- During inference, `mode` is `inference`. `messages` is the actual last encoded provider input. Native Messages uses a separate `system` field. `turn` is the call number. Images have placeholders. Tools are identified by name. Headers, credentials, private reasoning and hidden model state are outside this API. The request is held in memory until completion. Refresh on `turn`.
- Between jobs, `mode` is `retained`. The host returns the exact saved memory and its normalized message prefix for the next request. The future goal, system instructions, learned advice and tools are constructed at request time. Use `version` when changing this selection.
- `checkpoint({at, session})` reads the saved context at a turn. If `partialContext` is true, the older journal lacks an exact checkpoint. Kea includes only verifiable retained exchanges from that prefix.
- `setContext({version, items, operation})` atomically selects the current idle chat's working memory after its first saved request. Use `{index: n}` to keep a current item, `{source: id}` to bring back the plain user/answer pair from this journal, or `{text: value}` for an untrusted note. Omit an item to drop it. An empty list clears the selection. Duplicate items, forged roles and stale versions are rejected. No transcript is removed. Re-read after a change. During a task the agent edits `$KEA_CONTEXT` with Bash.
- `inspect('working')` or `inspect('original')` opens the editable context viewer.

```js
// Keep all notes and exchanges except the selected one.
const prior = await s.context()
const items = prior.items.map((_, index) => ({index})).filter(x => x.index !== removeIndex)
await s.setContext({version: prior.version, items})
```

## Streaming and layout

- `window.kea.subscribe(handler)` returns an unsubscribe function. `snapshot` has `session, model, effort, work, access, workspace, history, active, draft, editDraft, queue`. Replace your displayed history on every snapshot, including a revision or reconnect. Entries have `id, request, status, events` and may have `answer, replaces, base, contextChanges`. Older entries may have only an answer. Never submit on reload.
- The `retry` event has `turn, reason, attempt, limit, retryAt, partial` and an optional single-use `ticket`. Display the remaining time using the UTC epoch milliseconds in `retryAt`. Archive partial text for this turn separately. Use `kea.retry(active, ticket)` only while that ticket is active. Respect server cooldowns with no ticket. Clear the countdown on `retrying`, `error` or `completed`. `kea.stop(id)` also cancels a countdown. Reconnect to the local event stream by replacing the view from a snapshot, without replaying tools.
- `settings` updates session metadata. `disconnected` preserves the draft. `sessionsChanged` signals that the list changed. `contextChanged` includes a committed selection receipt. Ignore unrecognized events.
- `completed.cost` and the saved `entry.stats.cost` refer to this reply, including tool-free reviewers and model pipe calls. Fields include `requests, reported, interrupted, source, equivalent, inputTokens, outputTokens, cacheReadTokens, cacheWriteTokens, usd`. `localChecks` counts Rust decisions. `permissionReviews` and `goalChecks` count logical model reviews, including unavailable attempts. `permissionTokens` and `goalTokens` are subsets of reported usage, or null if incomplete. Do not add them again. Input already includes cache tokens. `usd` is a historical estimate. Null or absent means unavailable. Interrupted streams are excluded and might still be billed. Label partial branch totals and avoid counting an ID twice after reconnect.
- `start` includes `id` and `request`. Clear only an acknowledged matching draft. Append `text` and public `summary` deltas. Match `tool` and `result` by `turn` and `index`. `draft` gives argument bytes without execution. `inference` is a nested text request. `context` reports `status, before, after` for a Bash edit or an active policy decision with `source: "harness"`. A `method` event with `temporaryCue` refers to a replaceable, request-scoped hint. Inspect the inference view for the actual input. `compact, truncated, method, usage` record runtime events. `completed` follows saving. `error` terminates an unsuccessful request. `rejected` preserves user input.
- A `tool` event with `name: "computer"` includes `action`, optional `target` (`web` or `window`) and optional `steps` with ordered action names. The matching `result` can contain `output.elapsedMs`, `output.completed`, `output.controls` and `output.error`. Elapsed time excludes model calls. A partial batch may report completed steps and an error. Verify the effect before retrying. Screenshots are omitted. These events do not grant desktop access.

- `window.kea.draft(text)` saves the composer. `window.kea.send(text)` returns the request ID. `window.kea.stop(id)` cancels the matching active task. Submit from a user action. The host confirms elevated access when the user chooses the mode. Open normal HTTP(S) links from a user action with `kea.ui.openExternal(url)`. Use `kea.files.open(path)` for project files.
- Send a correction from the composer using `const id = kea.steer(active, text, {operation})`. The optional operation ID identifies the correction. Reuse it only for the same text and target. Display the incoming `steer` as a user message. Clear its matching draft on acknowledgement. The host saves each accepted correction before acknowledgement so a service crash cannot silently drop it. Recover from the journal and let the user explicitly resume interrupted work. `pending: true` means it awaits the next model step. `steered` marks the same ID as delivered to the working set. Reconnect by matching IDs. Keep the draft on rejection. The original request and corrections remain separate in history.
- `kea.queue(items)` saves pending follow-ups for this chat. Browser drafts and follow-ups belong to the tab. The desktop app keeps an encrypted copy across restarts. Permissions and pending executions never transfer. Each item has `{id, text, pauseAfter?}`. Allocate the ID with `kea.sessions.operationId()`. Send once with `kea.send(text, {operation: id})`. Reconcile by ID after a snapshot, pause restored queues and keep the separate composer draft. Only resume when the user requests it. Within a live frame, queue the exact ID and text from a user action. A restored queue or change of settings needs a new user action.
- Place the toolbar in the layout directly. The legacy `kea.toolbar(slot)` call is optional and can be removed. `kea.search()` requests chat search. Use dialogs for menus, handle Escape and return focus to the initiating control.
- `kea.svg` supplies the welcome illustration, sidebar, tab and avatar. Copy `kea-coral.svg` over it for the warm variant. Both display a portrait at 48 CSS pixels or below.
