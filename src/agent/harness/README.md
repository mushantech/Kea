# Your evolving method

Start small. When feedback reveals a reusable problem, reproduce it with invented examples. Solve the user's task first. Change a method only when the evidence warrants it. Never store conversations, credentials, private identifiers or copied project data here.

The base harness already runs the model, tools, working context and improvement loop. This profile starts with no learned additions. Edit Rust source here using Bash. Use the standard library, edition 2021, safe Rust, root-level modules and main.rs. The host compiles in isolation. Each new request runs a fresh offline process with just the request on stdin. A short stdout suggestion reaches the model as untrusted data. Write reusable instructions in English. Keep user-facing strings in the intended language. Make each suggestion self-contained so a new conversation can use it without seeing the examples. Explain what a bare value means or how to use it. Print nothing when irrelevant. There is no shell interpolation, automatic tool execution or change to authorization. Tools you write here can also be compiled and used explicitly from Bash. Store temporary binaries in $KEA_SCRATCH.

## Test a change

Use cases.json for short synthetic examples. Each entry has input and expected strings. Mark separate transfer examples with holdout true. Append new cases using distinct single lines, no tabs. Keep up to 64 active examples. If the file grows beyond 64, the host rotates earlier examples out first. You can prune the set yourself. Previously matched examples that leave this version must still pass once before retirement. Keep representative regression examples active. Never relabel an active input or change its split. Cover likely variations, boundaries and unrelated inputs. Check your assumptions about formats against the user's words. An empty expected string means no suggestion.

```json
[
  {"input":"invented example","expected":"the reusable suggestion"},
  {"input":"different invented example","expected":"the reusable suggestion","holdout":true},
  {"input":"unrelated example","expected":""}
]
```

Use the harness tool with action evolve with a short message describing the failure and improvement. The host compares the active and proposed programs, independently measures exact trimmed outputs and replays a winner. Evidence arrays are [training matches, holdout matches]. Both groups must improve without losing a prior match. These are your examples. Verify transfer on new work before making broader claims. After activation the next request uses the new revision. Use actions history and restore with a full revision or initial. Only activated changes persist.

## Optional recursive improvement

Add a standalone improve.rs only to experiment with the improvement procedure itself. It runs in a fresh offline directory with current Rust sources, its own source and feedback.tsv containing training misses as input TAB expected lines. Edit main.rs and optionally improve.rs in place. The host runs two generations with the initial optimizer frozen and two where its successor is executed. Both start identically and retain training gains. A recursive win requires a changed optimizer to produce a retained improvement and beat the frozen control on training and holdout examples. Holdout inputs and labels are never sent to the optimizer. The host replays both arms before promotion. It keeps the optimizer that produced the improvement and discards any untested successor. Keep source generation deterministic. Removing improve.rs returns to direct proposals, which cannot establish recursive improvement.
