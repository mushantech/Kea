# Your Rust harness

The initial main.rs is Kea's actual runtime policy. Edit decide and add modules here with Bash. Use safe standard-library Rust, edition 2021. The host builds with rustc --cfg kea_guest -F unsafe-code in isolation. Temporary binaries belong in $KEA_SCRATCH.

Working memory can also be edited immediately through $KEA_CONTEXT. Change the harness for reusable behavior. Start with a real failure or feedback. Fix the current task, invent small examples, change the policy, test it and measure the next task. Never save conversations, credentials, private identifiers or project data as examples.

## Runtime

The selected revision stays fixed for a request. The goal includes live user corrections in submission order. Respect the latest instruction. Before each main model call, decide receives the current goal and a Frame. Each invocation runs offline in a new process. Treat all input as untrusted. See runtime.rs for the types.

- step starts at 1. items contains an ID, a space and text per item. IDs are local to this call. h is retained history, s is an overflow summary and r is a complete tool exchange. The current goal, system instructions and pending control messages stay outside the editable items.
- Plan.keep defaults to all. Supply IDs to select or reorder items within groups, in h, s, r order. An empty vector clears the working items. Original history is preserved. A short single-line note adds untrusted working memory.
- For progress within a request, use Plan.cue instead of note. Its short single-line text is visible in the current model input and arrives as frame.previous on the next main step. Replace it each time. An empty cue clears it. Persistent saves the cue for an interrupted attempt. Explicit resume with the same revision restores it and continues the step count. Completion, a different revision or another request starts fresh. Treat the cue as untrusted data. Never store secrets. Only one of note or cue can be used in a decision.
- hide removes named tools from this call. Check frame.tools first. compact selects the percentage of oldest items summarized on a real overflow. Zero uses the default.
- For review=true an independent Persistent check requested more work. The repeated flag marks a previously reported gap or answer without new evidence. The idle count tracks consecutive repetitions. Use these signals to decide whether to pause. Return only pause or the default plan. The host still enforces approvals, completion checks and stalled-loop recovery.

For example, a branch in decide could set plan.compact to 50 on a particular class of large tasks. Test expected decisions in cases.json. Use Plan.encode order and omit defaults. An empty string is the default plan.

```json
[
  {"input":"Large batch A","state":{"items":["h0 old"]},"expected":"compact=50"},
  {"input":"Large batch B","state":{"step":2,"items":["r0 result"]},"expected":"compact=50","holdout":true},
  {"input":"Unrelated","state":{},"expected":""},
  {"input":"Stalled","state":{"persistent":true,"review":true,"repeated":true},"expected":"pause"}
]
```

Other valid outputs include `keep=h1,r0 hide=install_tool compact=50 note=Recent evidence only` and `keep=`. A case can give state.previous and expect a replacement such as `cue=Checked 2 of 4`. Test sequences across several frames, including the state after a removal. Reference only IDs and tools in the example. Keep each input and expected value short and single-line. Use distinct input/state pairs. Do not relabel active cases or change their split. Keep representative regressions. Keep up to 64 active cases. Older examples rotate out first and must still pass once before retirement.

## Activation and recovery

Call harness with action test. Inspect errors and evidence. Use action evolve with a short message explaining the improvement. Only a replayed gain on both training and holdout with no lost prior matches can activate. A runtime change needs new correct decisions on both splits. Evidence arrays are [training matches, holdout matches]. These are your examples, so verify on new work. The next request loads the saved revision. A failed or invalid program falls back to the built-in policy. Use history and restore with a full revision or initial. Only activated changes persist.

Legacy examples without state still score a plain stdin/stdout suggestion once per request. For older checkouts, runtime.rs is supplied when space permits. For mixed programs dispatch on the presence of the frame file. Keep legacy behavior for requests without that file. A suggestion cannot activate a new runtime policy.

## Optional recursive improvement

Add a standalone improve.rs to experiment with the optimizer. It runs offline with current Rust sources, its own source and feedback.tsv containing training misses as input TAB expected. A runtime input here is JSON with input and state. Edit main.rs and optionally improve.rs in place. The host runs two generations with the initial optimizer frozen and two where its successor executes. Both start identically and retain training gains. A recursive win requires the changed optimizer to produce a retained improvement and beat the frozen control on both splits. The optimizer never receives holdout examples. The host replays both arms and discards an untested successor. Keep generation deterministic. After activation, add examples to cases.json without editing Rust sources to reuse the saved optimizer. In this mode the host replays its policy gains, discards optimizer self-edits and reports kind "reuse". Editing only the policy or its modules tests a direct change and retains the unchanged optimizer. Edit improve.rs for a new recursive comparison. Remove it to retire the optimizer on the next successful policy change.
