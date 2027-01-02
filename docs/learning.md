# How Kea changes its own behavior

English · [简体中文](learning.zh-CN.md) · [Home](../README.md)

A fresh profile starts with a [running Rust policy](../src/agent/harness/builtin.rs), a [short system prompt](../src/agent/prompt.md), model adapters, tools, a context editor, an evaluator and a Git history. The policy has source code on day one. A user starts with no personal revisions.

## What runs on every step

1. The host fixes the selected policy revision for the duration of a user request. The initial implementation calls `decide` directly. A learned implementation is compiled and run offline in a separate process.
2. Before each main model call the policy receives the goal and a frame. It can select or reorder retained exchanges, summaries and complete tool rounds, hide tools for that call, adjust overflow handling and add a note or temporary cue. The host applies the decision to the actual request.
3. Kea streams output, validates complete tool calls and records their results. A hidden tool cannot be dispatched even if a model requests it by name. The user chooses the permission mode. The guest policy cannot grant local privileges.
4. In Persistent mode, a separate model request checks the goal against recent evidence. If it recommends continuing, the policy can pause the loop. The host still handles cancellation, permission decisions and stalled runs.
5. Kea saves the original record and retained working memory separately. An activated revision takes effect on the next request. A failing guest falls back to the built-in policy.

The host owns credentials, isolation, model transport, case scoring, revision history and recovery. These are outside the editable Rust policy. The agent can build additional tools and multi-role programs with Bash and `kea-model`. A new profile does not need a prewritten agent hierarchy.

## Three ways to manage context

| Intended lifetime | Interface | Example |
| --- | --- | --- |
| The current working set | Write `$KEA_CONTEXT` from Bash | Remove a stale tool exchange, retain two decisions and add a note |
| One running request | Return `Plan.cue`, then read `Frame.previous` | Remember a position after an old result disappears. Replace the cue each step |
| Future requests | Edit `$KEA_HARNESS/main.rs` and run the evaluation | Automate a repeatable policy in response to a user's feedback |

The context file is JSON. Preserve item IDs and text to retain complete records, omit items to drop them or insert `{"text":"a working note"}`. Writing `{"restore":true}` undoes a recent edit when an undo point exists. A working note can persist. A temporary cue appears in the live model input after the latest observations and clears on completion. An empty cue clears the previous one.

In **Context**, compare **Original record** with **Working context**. During inference the latter projects the most recent encoded input, with placeholders for images. After completion it shows what will be inherited. The two views answer different questions. A tool may have run and changed a file even though its output is absent from the next request.

Steering appends a new user instruction to the current goal at the next main call. A working-set edit cannot remove or reorder those instructions. Persistent mode accepts a continuation only for a named gap in the user's own request. The policy sees whether the gap or answer repeated and how often progress stalled. A new tool observation or user correction resets that check.

The Persistent reviewer sees a bounded excerpt of retained memory and recent action receipts. If the agent removes a tool round, the checkpoint drops its proposal and result. The receipt can keep the ordinal, tool, status and a reference to an explicit action already in the current user goal. This helps detect omitted work while respecting the context edit. An interruption with an unknown action outcome still requires investigation.

Before announcing an action or result in Persistent mode, Kea saves the event in the original record and updates a separate checkpoint. Explicit resume restores the retained selection, complete recent tool pairs and, for the same Rust revision, the interrupted policy's step and cue. Partial observations are untrusted reminders. Removed output stays out of the model input. A later manual edit replaces the interrupted memory selection. Kea recomputes permissions and available tools.

## From feedback to a revision

Use feedback from the chat or evidence of repeated failures. Resolve the immediate problem first. Change the policy only when the proposed behavior will be useful again. Use synthetic examples without private identifiers or transcript data.

The agent can inspect `$KEA_HARNESS/README.md` and edit the checkout. To inspect or develop a revision independently, run

```sh
kea harness history
kea harness export ./policy
# Modify main.rs and add training and holdout examples to cases.json.
kea harness test ./policy
kea harness evolve ./policy --message 'Preserve action progress when observations expire'
kea harness history
```

`test` never activates a revision. Both `test` and `evolve` return an unsuccessful status when the change is ineligible. Check the report before continuing. The [runtime contract](../src/agent/harness/README.md) gives example frames, the decision format and recovery commands. Standard-library Rust modules are allowed. Guest builds use Rust 2021 and forbid unsafe code.

### Reading the evidence

Each score pair lists **training matches first and holdout matches second**. The host requires a strict improvement on each split and preservation of previously correct cases. Runtime changes must gain correct runtime decisions on both splits. Advice-only cases from older versions cannot establish an execution gain. The host recompiles and replays the selected version. It also checks retiring cases before the active suite rotates.

| Changed files | Report kind | Experiment |
| --- | --- | --- |
| Policy modules with no new optimizer | `direct` | Compare the proposed policy with the active policy. Retain an unchanged optimizer |
| New examples with a previously accepted optimizer and unchanged Rust sources | `reuse` | Apply the saved optimizer to training misses and replay the resulting policy gain. Discard untested optimizer edits |
| New or edited `improve.rs` | `recursive` | Compare two generations of the frozen optimizer with two generations allowed to change the optimizer itself |

The recursive experiment starts from identical source and training data. The optimizer receives training misses only. The first proposal must agree across arms. The successor has to run, contribute a retained improvement, beat the frozen control on both splits and reproduce the outcome. An unexecuted final self-edit cannot win. [Evaluation code](../src/agent/harness/trial.rs) and [regression tests](../src/agent/harness/tests.rs) define the contract.

### Verify on a new task

A model that writes its own cases knows their intended answers. A high score can miss a multi-step failure. Use fresh data after activation and check the actual requests, independent results and original records. For example, a cleanup policy can pass static tests but lose its position after a failed command disappears.

1. In a disposable project, create several harmless commands with unique random outputs, a mix of successes and expected failures and a known order. Keep the expected results outside the project.
2. Ask the agent to run them in order in separate steps. Inspect the working input after a removal. Verify each command against its receipt, including expected failures. Check for missing and duplicate actions.
3. Restart the service and vary the commands, their number and the failure positions. Verify that progress cleared, the policy remained active and unrelated requests still behave normally.
4. If the revision hurts real work, restore the previous Git revision. Keep the failed run as evidence when proposing a correction.

A passed experiment demonstrates a specific measured gain. It cannot establish general intelligence, ongoing autonomous self-improvement or reliability across unrelated tasks. In particular, a reviewer can still make mistakes. Use outcome checks and user feedback.

## Recovery and migration

```sh
kea harness history
kea harness restore initial
# Or supply a full earlier revision from history.
```

A restore appends to history. It takes effect on subsequent requests and leaves project files and the original conversation intact. Older advice-only revisions keep their original dispatch. Their checkout includes a runtime adapter when space permits. Preserve older examples when migrating. If you need to revert to an older application, select a compatible revision or restore the initial one before downgrading.

A usable offline compiler and platform sandbox are required to evaluate or run personal Rust code. See [local tool requirements](desktop.md#local-tools). [Model checks](model-quality.md) can pause new activations independently of these tests.
