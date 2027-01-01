# Learning as a small, reversible method

A new profile already has a harness. The base is a short instruction, a model and tool loop, working memory, an isolated executor and a version store. The optional learned program starts empty. New behavior needs a concrete use, feedback and a way to measure whether the change helped.

## One request

1. Acquire the session and project locks. Persist the request before the first inference. An interruption leaves an inspectable record. Reopening a session never resubmits an old operation.
2. Load the active method revision. Compile and run it offline on the current request. Include any matching advice as untrusted context. A failed method leaves the base agent available.
3. Stream the answer or collect an entire tool batch. Check all identifiers, names and arguments before executing the first action. Only public output is kept. Preserve truncated drafts as inert data and continue from observed results.
4. Give Bash a working transcript in `$KEA_CONTEXT`. Keeping an item unchanged retains its role and paired calls. Changed content is an untrusted note. The user goal and base instructions stay outside the editable file. Editing it cannot erase terminal history.
5. Record the public result and updated working memory. The next request loads the current method, which may have changed in another conversation.

## Tools written during work

Project and profile tool directories persist between requests. The model chooses scope, language and workflow. A trusted Bash call can opt into `kea-model`, a temporary text interface to the configured provider. A program supplies its own prompt and receives only the completed text. It gets no implicit transcript or tool dispatch. The parent session reports each invocation and accounts for usage when reported. Additional calls use provider credits. A program can implement delegation or a conversation protocol in its own code.

## A feedback experiment

User feedback in chat is evidence of a problem. Prefer solving that instance immediately. When the problem recurs, describe the smallest change that might transfer. Use invented training inputs, distinct transfer cases and unrelated examples with an empty expected result. Avoid task, project and account identifiers.

The host compiles safe standard-library Rust inside an offline sandbox. For a direct proposal, it compares the active program and candidate against both groups. A gain requires more correct outputs in each group, preserved previous matches and a successful independent replay. Cases rotated out of the active set receive a final regression check. The host computes every score.

An optional `improve.rs` receives only the candidate sources and the current training misses. The host runs two rounds with the original optimizer frozen, then two with a successor allowed. Both arms must agree on their first step. A changed optimizer must actually run, yield an accepted change and beat the frozen arm on both groups. Replay both experiments and the selected program. Discard untested successors. The host will never infer recursive progress from an unsupported claim.

## Activation and limits

The winning source, examples, reason and measurements are committed to a private bare Git repository using a matching base revision. Two concurrent writers cannot silently overwrite each other. Restoring an old revision or `initial` appends another commit. Rejected trials do not alter the head.

The model proposing a method can see its own examples. Transfer inputs are withheld from the optimizer during execution, but these are author-designed tests. Improvement in that experiment is narrower than demonstrated generalization. Inspect future project outcomes and the user's subsequent feedback. Restore a prior revision when those observations contradict the evaluation.

The adaptive program produces advice and can generate Rust successors. The host owns credentials, sandbox policy, protocol parsing, scoring and Git writes. Automatic self-replacement of this host, an unbounded autonomous background learner and permanent subagent services are outside this implementation.
